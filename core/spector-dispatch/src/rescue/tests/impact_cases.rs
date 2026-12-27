//! Reconciliation tests using the real 08.2 evaluator and Trip transitions.
use super::*;
use crate::rescue::impact::*;
use spector_trip::{Action, CancellationReason, Command, JournalEntry, ReleaseReason};

const FINAL: i64 = NOW + 2_000_000;

#[derive(Clone)]
struct Run {
    study: Study,
    roster: Vec<Enrollment>,
    observations: Vec<Observation>,
    records: Vec<Record>,
}

fn advance(rows: &mut Vec<JournalEntry>, at: i64, transition: Action, car: Option<Assignment>) {
    let t = &rows.last().unwrap().result;
    let cmd = Command {
        command_id: id(t.request.id.as_u128() * 1000 + t.revision as u128),
        expected_revision: t.revision,
        transition,
    };
    let result = t.transition(&cmd, at, car).unwrap();
    rows.push(JournalEntry {
        revision: result.revision,
        occurred_at_ms: at,
        command: Some(cmd),
        result,
    });
}

fn assign(rows: &mut Vec<JournalEntry>, at: i64, car: Assignment) {
    advance(
        rows,
        at,
        Action::Assign {
            session_id: car.session_id,
            expected_session_revision: car.session_revision,
            max_pickup_distance_m: 3000.,
        },
        Some(car),
    );
    advance(rows, at + 1000, Action::Accept, None);
}

fn evidence(n: u128, snap: u128, time: i64, scope: &ScopeKey) -> Observation {
    let mut s = batch(vec![row(n, Some(420), &[(1, 120)])]);
    s.stamp.snapshot_id = id(snap);
    s.rows[0].stamp = s.stamp;
    for car in &mut s.supply {
        car.stamp = s.stamp;
    }
    Observation::capture(scope, &s, time).unwrap()
}

fn ride(n: u128, scope: &ScopeKey, replace: bool, finish: bool) -> Record {
    let t = row(n, Some(420), &[]).trip;
    let mut journal = vec![JournalEntry {
        revision: 1,
        occurred_at_ms: t.created_at_ms,
        command: None,
        result: Trip::new(t.request.clone(), t.created_at_ms).unwrap(),
    }];
    assign(&mut journal, t.updated_at_ms - 1000, t.assignment.unwrap());
    if replace {
        advance(
            &mut journal,
            NOW + 5000,
            Action::Release {
                reason: ReleaseReason::OperatorReassign,
            },
            None,
        );
        assign(&mut journal, NOW + 6000, assignment(1));
    }
    if finish {
        let arrival = NOW + 100_000 + n as i64 * 1000;
        advance(&mut journal, arrival, Action::Arrive, None);
        advance(&mut journal, arrival + 3000, Action::Start, None);
        advance(&mut journal, arrival + 30_000, Action::Complete, None);
    } else {
        advance(
            &mut journal,
            NOW + 20_000,
            Action::Cancel {
                reason: CancellationReason::RiderCancelled,
            },
            None,
        );
    }
    let last = journal.last().unwrap();
    let settlement = Some(Settlement {
        study_id: scope.study_id,
        tenant: scope.tenant,
        mode: scope.mode,
        trip_id: t.request.id,
        receipt_id: id(9000 + n),
        final_revision: last.revision,
        posted_at_ms: last.occurred_at_ms + 1,
        margin_before_cost_halalas: if finish { 500 } else { 0 },
        rescue_cost_halalas: if replace { 75 } else { 0 },
        driver_net_halalas: if finish { 1000 } else { -50 },
        empty_m: if replace { 600 } else { 400 },
    });
    Record {
        scope: scope.clone(),
        trip_id: t.request.id,
        journal,
        settlement,
    }
}

impl Run {
    // A complete, deliberately small fixture. No causal interpretation.
    fn new() -> Self {
        let scope = ScopeKey {
            study_id: id(908),
            tenant: stamp().tenant,
            mode: RuntimeMode::Sandbox,
            region: "riyadh".into(),
            graph: stamp().graph,
        };
        let mut run = Self {
            study: Study {
                scope: scope.clone(),
                design: Design::Controlled,
                opens_at_ms: NOW - 240_000,
                closes_at_ms: NOW + 10_000,
                follow_up_ms: 1_000_000,
                expected_orders: 10,
                min_per_arm: 5,
            },
            roster: vec![],
            observations: vec![],
            records: vec![],
        };
        for n in 1..=10 {
            let assisted = n > 5;
            let r = ride(n, &scope, assisted, !matches!(n, 4 | 5 | 10));
            run.roster.push(Enrollment {
                scope: scope.clone(),
                trip_id: r.trip_id,
                arm: if assisted {
                    Arm::Assisted
                } else {
                    Arm::Standard
                },
                role: Role::Accepted,
                block_id: id(800 + n),
                at_ms: NOW - 130_000,
                revision: 3,
            });
            run.records.push(r);
            run.observations.push(evidence(n, 3000 + n, NOW, &scope));
        }
        run
    }
    fn result(&self) -> Result<Report, DispatchError> {
        report(
            &self.study,
            &self.roster,
            &self.observations,
            &self.records,
            FINAL,
        )
    }
    fn get(&self) -> Report {
        self.result().unwrap()
    }
}

#[test]
fn accepted_offers_do_not_count_as_completed_and_costs_include_cancellations() {
    let r = Run::new().get();
    let a = &r.assisted.all;
    assert_eq!(
        (a.enrolled, a.matched_acceptances, a.completed_after_match),
        (5, 5, 4)
    );
    assert_eq!((a.cancelled, a.rider_cancelled), (1, 1));
    assert_eq!(a.first_projected_gain_s, 1200);
    let c = r.comparison.unwrap();
    assert_eq!(c.completion_delta_bp.as_f64(), 2000.);
    assert_eq!(c.rider_cancellation_delta_bp.as_f64(), -2000.);
    assert_eq!(c.net_per_order_halalas.unwrap().as_f64(), 25.);
    assert_eq!(c.driver_net_per_order_halalas.unwrap().as_f64(), 210.);
    assert_eq!(c.empty_m_per_order.unwrap().as_f64(), 200.);
    assert_eq!(a.money.unwrap().net_halalas, 1625);
    assert_eq!(a.first_arrival.unwrap().samples, 4);
    assert_eq!(a.first_arrival.unwrap().p95_ms, 289_000);
    assert_eq!(a.ride_start.unwrap().p95_ms, 292_000);
    assert_eq!(r.waiting_comparison, Err(Withheld::MissingArm));
}

#[test]
fn baseline_uses_all_enrolled_orders_even_with_no_signal_and_unequal_sizes() {
    let mut r = Run::new();
    let mut e = r.roster[0].clone();
    let extra = ride(11, &e.scope, false, false);
    e.trip_id = extra.trip_id;
    r.roster.push(e);
    r.records.push(extra);
    r.study.expected_orders += 1;
    let report = r.get();
    assert_eq!(report.standard.all.enrolled, 6);
    assert_eq!(report.standard.all.screened, 5);
    assert_eq!(
        report.comparison.unwrap().completion_delta_bp.as_f64(),
        3000.
    );
}

#[test]
fn input_order_exact_replays_and_refreshes_cannot_inflate_results() {
    let mut r = Run::new();
    let baseline = r.get();
    r.records.extend(r.records.clone());
    r.roster.extend(r.roster.clone());
    r.observations.extend(r.observations.clone());
    r.observations
        .push(evidence(6, 6000, NOW + 500, &r.study.scope));
    r.observations.reverse();
    r.roster.reverse();
    r.records.reverse();
    assert_eq!(r.get(), baseline);
}

#[test]
fn conflicting_replays_and_unregistered_orders_are_errors() {
    for i in 0..8 {
        let mut r = Run::new();
        match i {
            0 => {
                let mut e = r.roster[0].clone();
                e.arm = Arm::Assisted;
                e.block_id = id(52);
                r.roster.push(e);
            }
            1 => {
                let mut p = r.records[0].clone();
                p.settlement.as_mut().unwrap().margin_before_cost_halalas += 1;
                r.records.push(p);
            }
            2 => r.observations.push(evidence(2, 3001, NOW, &r.study.scope)),
            3 => {
                r.roster.pop();
            }
            4 => r.records.push(ride(11, &r.study.scope, false, true)),
            5 => r.roster[0].block_id = r.roster[9].block_id,
            6 => r.roster[0].at_ms = NOW + 1,
            _ => r.roster[0].role = Role::Waiting,
        }
        assert!(r.result().is_err(), "case {i}");
    }
}

#[test]
fn no_revenue_claim_with_one_missing_statement_even_on_a_cancelled_trip() {
    let mut r = Run::new();
    r.records[9].settlement = None;
    let result = r.get();
    assert_eq!(result.assisted.all.statements, 4);
    assert!(result.assisted.all.money.is_none());
    let c = result.comparison.unwrap();
    assert_eq!(c.completion_delta_bp.as_f64(), 2000.);
    assert!(c.net_per_order_halalas.is_none() && c.cost_per_order_halalas.is_none());
}

#[test]
fn invalid_statement_provenance_cannot_be_hidden_in_an_average() {
    for i in 0..7 {
        let mut r = Run::new();
        let receipt = r.records[1].settlement.unwrap().receipt_id;
        let f = r.records[0].settlement.as_mut().unwrap();
        match i {
            0 => f.trip_id = id(123),
            1 => f.receipt_id = receipt,
            2 => f.final_revision -= 1,
            3 => f.posted_at_ms = NOW,
            4 => f.posted_at_ms = FINAL + 1,
            5 => f.receipt_id = Uuid::nil(),
            _ => {
                r.records[0].journal.pop();
            }
        }
        assert!(r.result().is_err(), "case {i}");
    }
}

#[test]
fn missing_open_and_late_outcomes_stay_explicit() {
    let mut r = Run::new();
    let mut last = r.records.pop().unwrap();
    let missing = r.get();
    assert_eq!(missing.comparison, Err(Withheld::MissingJournal));
    assert_eq!(missing.assisted.all.missing_journal, 1);
    assert_eq!(missing.assisted.all.enrolled, 5);
    last.journal.truncate(4); // released and back to Requested
    last.settlement = None;
    r.records.push(last);
    let open = r.get();
    assert_eq!(open.assisted.all.cancelled, 0);
    assert_eq!(open.assisted.all.still_open, 1);
    assert_eq!(open.comparison, Err(Withheld::UnresolvedAtCutoff));
    let mut r = Run::new();
    r.study.follow_up_ms = 150_000;
    let late = r.get();
    assert_eq!(late.assisted.all.still_open, 4);
    assert_eq!(late.assisted.all.cancelled, 1);
    assert_eq!(late.assisted.all.completed, 0);
    assert_eq!(late.assisted.all.statements, 1);
    assert!(late.assisted.all.first_arrival.is_none());
}

#[test]
fn abort_after_boarding_and_cancellation_are_distinct() {
    let mut r = Run::new();
    let record = &mut r.records[0];
    record.journal.pop();
    advance(
        &mut record.journal,
        NOW + 150_000,
        Action::Abort {
            reason: CancellationReason::ServiceInterrupted,
        },
        None,
    );
    record.settlement = None;
    let x = r.get().standard.all;
    assert_eq!((x.completed, x.cancelled, x.aborted), (2, 2, 1));
    assert_eq!(x.ride_start.unwrap().samples, 3);
}

#[test]
fn delayed_information_does_not_travel_back_in_time() {
    let r = Run::new();
    let at = |now| report(&r.study, &r.roster, &r.observations, &r.records, now);
    assert!(at(NOW - 1).is_err());
    assert!(at(NOW + 130_000).is_err());
    let cutoff = r.study.closes_at_ms + r.study.follow_up_ms;
    assert_eq!(
        at(cutoff - 1).unwrap().comparison,
        Err(Withheld::FollowUpInProgress)
    );
    assert!(at(cutoff).unwrap().comparison.is_ok());
}

#[test]
fn shadow_small_and_single_block_studies_do_not_report_uplift() {
    let mut r = Run::new();
    r.study.design = Design::Shadow;
    assert!(r.result().is_err());
    for e in &mut r.roster {
        e.arm = Arm::Standard;
    }
    assert_eq!(r.get().comparison, Err(Withheld::ObservationOnly));
    r.study.design = Design::Controlled;
    assert_eq!(r.get().comparison, Err(Withheld::MissingArm));
    let mut r = Run::new();
    r.study.min_per_arm = 6;
    assert_eq!(r.get().comparison, Err(Withheld::SmallGroup));
    let mut r = Run::new();
    for e in &mut r.roster[..5] {
        e.block_id = id(801);
    }
    assert_eq!(r.get().comparison, Err(Withheld::InsufficientBlocks));
    let mut r = Run::new();
    r.observations.truncate(5);
    assert_eq!(r.get().comparison, Err(Withheld::NoAssistedRecommendations));
}

#[test]
fn a_shared_queue_and_pickup_cannot_cross_arms_or_blocks() {
    let mut r = Run::new();
    let q = row(4, None, &[(1, 75)]);
    let s = batch(vec![row(1, Some(420), &[(1, 120)]), q]);
    let obs = Observation::capture(&r.study.scope, &s, NOW).unwrap();
    r.observations.clear();
    r.observations.push(obs);
    let mut q = ride(4, &r.study.scope, false, false);
    q.journal.truncate(1);
    q.settlement = None;
    r.records[3] = q;
    r.roster[3].role = Role::Waiting;
    r.roster[3].revision = 1;
    assert!(r.result().is_err());
    r.roster[3].block_id = r.roster[0].block_id;
    let a = r.get().standard;
    assert_eq!(a.all.enrolled, 5);
    assert_eq!(a.waiting.seen_in_queue, 1);
    assert_eq!(a.accepted.contended, 1);
    assert_eq!(a.accepted.recommended, 0);
    r.roster[3].arm = Arm::Assisted;
    assert!(r.result().is_err());
}

#[test]
fn one_order_changing_roles_counts_once_and_remains_in_its_original_stratum() {
    let mut r = Run::new();
    r.roster[0].role = Role::Waiting;
    r.roster[0].revision = 1;
    r.roster[0].at_ms = NOW - 160_000;
    let x = r.get().standard;
    assert_eq!(
        (x.all.enrolled, x.waiting.enrolled, x.accepted.enrolled),
        (5, 1, 4)
    );
    assert_eq!(x.waiting.recommended, 1);
}

#[test]
fn invalid_scope_and_unrelated_histories_are_rejected() {
    for i in 0..9 {
        let mut r = Run::new();
        match i {
            0 => r.records[0].scope.tenant = TenantId::new(id(765)).unwrap(),
            1 => r.roster[1].scope.mode = RuntimeMode::Production,
            2 => r.study.scope.region = "jeddah".into(),
            3 => r.records[0].scope.study_id = id(650),
            4 => r.records[0].scope.graph = [0xbb; 32],
            5 => r.records[0].journal = r.records[1].journal.clone(),
            6 => r.study.follow_up_ms = i64::MAX,
            7 => r.roster[0].revision = i64::MAX,
            _ => {
                for j in &mut r.records[0].journal {
                    j.result.request.external_ref = "changed".into();
                }
            }
        }
        assert!(r.result().is_err(), "case {i}");
    }
}

#[test]
fn losses_extreme_amounts_and_fractional_differences_use_exact_signed_arithmetic() {
    let mut r = Run::new();
    for f in &mut r.records[5..] {
        let x = f.settlement.as_mut().unwrap();
        x.margin_before_cost_halalas = i64::MIN;
        x.rescue_cost_halalas = u64::MAX;
    }
    let x = r.get().comparison.unwrap().net_per_order_halalas.unwrap();
    assert_eq!(
        x.numerator,
        (i128::from(i64::MIN) - i128::from(u64::MAX) - 300) * 25
    );
    assert_eq!(x.denominator, 25);
    let mut r = Run::new();
    r.records[9]
        .settlement
        .as_mut()
        .unwrap()
        .rescue_cost_halalas += 1;
    let x = r.get().comparison.unwrap().net_per_order_halalas.unwrap();
    assert_eq!((x.numerator, x.denominator), (620, 25));
}

#[test]
fn third_driver_finishes_but_does_not_get_credited_to_the_replacement() {
    let mut r = Run::new();
    let a = &mut r.records[5];
    a.journal.truncate(6);
    advance(
        &mut a.journal,
        NOW + 9000,
        Action::Release {
            reason: ReleaseReason::DriverUnavailable,
        },
        None,
    );
    assign(&mut a.journal, NOW + 10_000, assignment(3));
    for (at, action) in [
        (60_000, Action::Arrive),
        (61_000, Action::Start),
        (100_000, Action::Complete),
    ] {
        advance(&mut a.journal, NOW + at, action, None);
    }
    a.settlement = None;
    let m = r.get().assisted.all;
    assert_eq!(
        (
            m.matched_acceptances,
            m.completed_after_match,
            m.completed_by_matched_driver
        ),
        (5, 4, 3)
    );
}

#[test]
fn different_composition_can_look_like_a_gain_despite_no_gain_in_either_stratum() {
    let mut r = Run::new();
    r.study.expected_orders = 30;
    r.roster.clear();
    r.records.clear();
    r.observations.clear();
    // Standard has 5 accepted and 10 waiting, assisted the reverse.
    for n in 1..=30 {
        let assisted = n > 15;
        let accepted = n <= 5 || (16..=25).contains(&n);
        let scope = &r.study.scope;
        let rec = ride(n, scope, assisted, accepted);
        r.roster.push(Enrollment {
            scope: scope.clone(),
            trip_id: rec.trip_id,
            arm: if assisted {
                Arm::Assisted
            } else {
                Arm::Standard
            },
            role: if accepted {
                Role::Accepted
            } else {
                Role::Waiting
            },
            block_id: id(5000 + n),
            at_ms: NOW - if accepted { 130_000 } else { 160_000 },
            revision: if accepted { 3 } else { 1 },
        });
        r.records.push(rec);
        r.observations.push(evidence(n, 7000 + n, NOW, scope));
    }
    let out = r.get();
    assert!(
        out.comparison
            .as_ref()
            .unwrap()
            .completion_delta_bp
            .as_f64()
            > 3333.
    );
    assert_eq!(
        out.accepted_share_delta_bp.unwrap(),
        out.comparison.unwrap().completion_delta_bp
    );
    assert_eq!(
        out.accepted_comparison
            .unwrap()
            .completion_delta_bp
            .numerator,
        0
    );
    assert_eq!(
        out.waiting_comparison
            .unwrap()
            .completion_delta_bp
            .numerator,
        0
    );
}

#[test]
fn no_control_logging_cannot_support_an_experimental_comparison() {
    let mut r = Run::new();
    r.observations.drain(..5);
    assert_eq!(r.get().comparison, Err(Withheld::NoControlObservations));
    r.observations.push(evidence(1, 3001, NOW, &r.study.scope));
    let out = r.get();
    assert_eq!(out.standard.all.without_observation, 4);
    assert_eq!(
        out.comparison.unwrap().observed_share_delta_bp.as_f64(),
        8000.
    );
}

#[test]
fn financial_statements_from_another_operator_study_or_mode_are_invalid() {
    for i in 0..3 {
        let mut r = Run::new();
        let f = r.records[0].settlement.as_mut().unwrap();
        match i {
            0 => f.tenant = TenantId::new(id(520)).unwrap(),
            1 => f.study_id = id(320),
            _ => f.mode = RuntimeMode::Production,
        }
        assert!(r.result().is_err());
    }
}

#[test]
fn later_fare_changes_and_stale_snapshot_ids_cannot_be_reconciled() {
    let mut r = Run::new();
    let mut snapshot = one();
    let p = snapshot.rows[0].pickup.as_mut().unwrap();
    p.original.total_halalas += 1;
    p.transferable = Some(p.original);
    let changed = Observation::capture(&r.study.scope, &snapshot, NOW).unwrap();
    r.observations.push(changed);
    assert!(r.result().is_err());
    r.observations.pop();
    r.observations
        .push(evidence(1, 3001, NOW + 10, &r.study.scope));
    assert!(r.result().is_err());
}

#[test]
fn receipt_and_journal_at_the_cutoff_are_checked_separately() {
    let mut r = Run::new();
    r.records[0].settlement.as_mut().unwrap().posted_at_ms = FINAL;
    assert!(r.get().comparison.unwrap().net_per_order_halalas.is_some());
    assert!(report(&r.study, &r.roster, &r.observations, &r.records, FINAL - 1).is_err());
}
