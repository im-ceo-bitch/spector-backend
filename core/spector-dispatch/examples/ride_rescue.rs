//! Offline public-API acceptance example for the saudi-synthetic v1 road graph.
//! Road costs for replacements and the waiting queue come from EtaEngine.
//! The incumbent's 7-minute stall, locked fare, outcomes and financial inputs
//! are synthetic. The two cost scenarios replay exactly the same ten journals.
use spector_core::{RuntimeMode, TenantId};
use spector_dispatch::rescue::impact::{
    report, Arm, Design, Enrollment, Observation, Record, Role, ScopeKey, Settlement, Study,
};
use spector_dispatch::{rescue::*, DispatchRequest};
use spector_eta::EtaEngine;
use spector_fleet::{
    project_channel, AvailabilityReason, AvailabilityView, CandidateInput, ChannelAction,
    ChannelEvent, ChannelSource, OpenSession, ProviderKind, ServiceClass, Session,
};
use spector_telemetry::{classify, Coordinate, Fix as GpsFix};
use spector_traffic::{SnapshotSlice, TrafficGraph};
use spector_trip::{
    rescue::{Fix, Road, Scope},
    Action, Assignment, CancellationReason, Command, JournalEntry, NewTrip, ReleaseReason, Trip,
    TripControl,
};
use std::{path::Path, sync::Arc};
use uuid::Uuid;

const NOW: i64 = 1_800_000_000_000;
fn id(n: u128) -> Uuid {
    Uuid::from_u128(n)
}
fn point(lon: f64) -> Coordinate {
    Coordinate { lon, lat: 24.7 }
}

fn probes(graph: &TrafficGraph, tenant: TenantId) -> SnapshotSlice {
    let mut records = vec![];
    for n in 0..3 {
        for (i, time, lon) in [(0, NOW - 21_000, 46.6702), (1, NOW - 1_000, 46.6708)] {
            let fix = GpsFix {
                sample_id: id(100 + n * 2 + i),
                recorded_at_ms: time,
                coordinate: point(lon),
                accuracy_m: 3.,
                speed_mps: None,
                heading_deg: None,
            };
            records.push(classify(id(200 + n), fix, time + 100, None));
        }
    }
    let s = graph
        .build(tenant, NOW, records)
        .expect("synthetic traffic");
    assert_eq!(s.meta().observed_edges, 1);
    SnapshotSlice {
        meta: s.meta().clone(),
        observations: s.observations().clone(),
    }
}

fn supply(stamp: Stamp, base: u128) -> Supply {
    let identity = OpenSession {
        id: id(base + 10),
        fleet_id: id(11),
        driver_id: id(base + 12),
        vehicle_id: id(base + 13),
    };
    let session = Session::new(identity, NOW - 60_000).unwrap();
    let event = ChannelEvent {
        schema_version: 1,
        event_id: id(base + 14),
        expected_revision: 0,
        source: ChannelSource::Synthetic,
        source_id: "demo".into(),
        observed_at_ms: NOW - 1_000,
        action: ChannelAction::Available,
    };
    let channel = project_channel(None, identity, &event, NOW, true, stamp.mode).unwrap();
    let availability = AvailabilityView {
        schema_version: 1,
        evaluated_at_ms: NOW,
        identity,
        session_revision: session.revision,
        session_lease_until_ms: session.lease_until_ms,
        reason: AvailabilityReason::Available,
        eligible_for_digital: true,
        external: Some(channel),
        digital_trip_id: None,
        airport_ticket_id: None,
    };
    Supply {
        stamp,
        availability,
        fleet: CandidateInput {
            session,
            provider_kind: ProviderKind::Owned,
            service_class: ServiceClass::Comfort,
            passenger_seats: 4,
            wheelchair_accessible: false,
            coordinate: point(46.6702),
            recorded_at_ms: NOW - 1_000,
            received_at_ms: NOW - 500,
            accuracy_m: 3.,
        },
    }
}

fn advance(
    journal: &mut Vec<JournalEntry>,
    at: i64,
    transition: Action,
    eligible: Option<Assignment>,
) {
    let previous = &journal.last().unwrap().result;
    let command = Command {
        command_id: id(previous.request.id.as_u128() + 100 + previous.revision as u128),
        expected_revision: previous.revision,
        transition,
    };
    let result = previous.transition(&command, at, eligible).unwrap();
    journal.push(JournalEntry {
        revision: result.revision,
        occurred_at_ms: at,
        command: Some(command),
        result,
    });
}

fn assign_and_accept(journal: &mut Vec<JournalEntry>, at: i64, vehicle: Assignment) {
    advance(
        journal,
        at,
        Action::Assign {
            session_id: vehicle.session_id,
            expected_session_revision: vehicle.session_revision,
            max_pickup_distance_m: 3000.,
        },
        Some(vehicle),
    );
    advance(journal, at + 10_000, Action::Accept, None);
}

fn request(
    stamp: Stamp,
    engine: &EtaEngine,
    accepted: bool,
    base: u128,
) -> (RowInput, Vec<JournalEntry>) {
    let n = u128::from(accepted);
    let initial = Trip::new(
        NewTrip {
            id: id(base + 30 + n),
            external_ref: format!("synthetic-{base}-{n}"),
            pickup: point(46.6708),
            dropoff: point(46.6718),
            service_class: ServiceClass::Comfort,
            passenger_count: 2,
            wheelchair_accessible: false,
        },
        NOW - 180_000,
    )
    .unwrap();
    let mut journal = vec![JournalEntry {
        revision: initial.revision,
        occurred_at_ms: initial.created_at_ms,
        command: None,
        result: initial,
    }];
    let mut offered_drivers = vec![];
    let pickup = accepted.then(|| {
        let a = Assignment {
            session_id: id(base + 21),
            session_revision: 1,
            fleet_id: id(11),
            driver_id: id(base + 22),
            vehicle_id: id(base + 23),
        };
        assign_and_accept(&mut journal, NOW - 150_000, a);
        let trip = &journal.last().unwrap().result;
        offered_drivers.push(a.driver_id);
        let scope = Scope {
            tenant: stamp.tenant,
            trip_id: trip.request.id,
            revision: trip.revision,
            assignment: a,
            graph: stamp.graph,
        };
        let fixes = (0..=4)
            .map(|i| Fix {
                scope,
                at_ms: NOW - 120_000 + 30_000 * i,
                accuracy_m: 5,
                remaining_m: 2200,
                eta_s: 420,
                road: Road::Clear,
                reliable_match: true,
            })
            .collect();
        let original = FareLock {
            quote_id: id(base + 26),
            total_halalas: 3375,
        };
        Pickup {
            fixes,
            original,
            transferable: Some(original),
        }
    });
    let trip = journal.last().unwrap().result.clone();
    let control = TripControl {
        policy_version: 1,
        trip_revision: trip.revision,
        assignment_attempts: offered_drivers.len() as i64,
        request_deadline_ms: NOW + 720_000,
        due_at_ms: Some(if accepted {
            NOW + 1_060_000
        } else {
            NOW + 720_000
        }),
        review_reason: None,
        review_since_ms: None,
    };
    let request = DispatchRequest {
        dispatch_id: id(base + 40 + n),
        expected_revision: trip.revision,
        graph_sha256: engine.graph_sha().into(),
        radius_m: 3000,
        candidate_limit: 12,
        max_pickup_seconds: 900,
        avoid_tolls: false,
    };
    (
        RowInput {
            stamp,
            trip,
            enqueued_at_ms: NOW - 170_000,
            control,
            request,
            offered_drivers,
            pickup,
        },
        journal,
    )
}

fn main() {
    let path = std::env::args_os()
        .nth(1)
        .expect("pass the path to saudi-synthetic v1 graph JSON");
    let graph = Arc::new(TrafficGraph::load(Path::new(&path)).unwrap());
    let engine = EtaEngine::new(graph.clone()).unwrap();
    let sha = engine.graph_sha();
    let stamp = Stamp {
        tenant: TenantId::new(id(1)).unwrap(),
        mode: RuntimeMode::Sandbox,
        snapshot_id: id(2),
        graph: std::array::from_fn(|i| u8::from_str_radix(&sha[2 * i..2 * i + 2], 16).unwrap()),
        at_ms: NOW,
    };
    let traffic = probes(&graph, stamp.tenant);
    let car = supply(stamp, 0);
    let run = |generation: Option<SnapshotSlice>, permit: bool, queued: bool| {
        let route = |accepted| {
            request(stamp, &engine, accepted, 0)
                .0
                .route(&engine, &[&car], generation.clone(), |_, _, _| permit)
                .unwrap()
        };
        let mut rows = vec![route(true)];
        if queued {
            rows.push(route(false));
        }
        let result = evaluate(
            &Snapshot {
                stamp,
                supply: vec![car.clone()],
                rows,
                complete: true,
            },
            NOW,
        )
        .unwrap();
        let outcome = match result.pickups[0].decision {
            Decision::Review {
                alternative,
                net_gain_s,
            } => {
                format!(
                    "review pickup={}s projected_gain={net_gain_s}s",
                    alternative.pickup_s
                )
            }
            Decision::Keep(reason) => format!("keep {reason:?}"),
        };
        println!(
            "synthetic traffic={} snap_permitted={permit} waiting={queued} | {outcome}",
            generation.is_some()
        );
        result
    };
    let result = run(Some(traffic.clone()), true, false);
    let Decision::Review {
        alternative,
        net_gain_s,
    } = result.pickups[0].decision
    else {
        panic!("expected backup review")
    };
    assert_eq!(alternative.vehicle.vehicle_id, id(13));
    assert!((20..=21).contains(&alternative.pickup_s));
    assert_eq!(net_gain_s + alternative.pickup_s + 60, 420);
    assert_eq!(
        run(None, true, false).pickups[0].decision,
        Decision::Keep(Keep::UncertainTraffic)
    );
    assert_eq!(
        run(Some(traffic.clone()), false, false).pickups[0].decision,
        Decision::Keep(Keep::NoEligibleBackup)
    );
    let busy = run(Some(traffic.clone()), true, true);
    assert_eq!(busy.pickups[0].decision, Decision::Keep(Keep::Contended));
    assert_eq!(busy.waiting[0].baseline, Some(alternative));
    assert_eq!(busy.waiting[0].protected, Some(alternative));
    controlled_example(stamp, &engine, &traffic);
}

// These are hypothetical outcomes for an accounting check. A recommendation
// by itself never changes a real trip, and the fixture does not predict demand.
fn controlled_example(stamp: Stamp, engine: &EtaEngine, traffic: &SnapshotSlice) {
    let study = Study {
        scope: ScopeKey {
            study_id: id(300),
            tenant: stamp.tenant,
            mode: stamp.mode,
            region: "saudi-synthetic".into(),
            graph: stamp.graph,
        },
        design: Design::Controlled,
        opens_at_ms: NOW - 200_000,
        closes_at_ms: NOW + 1_000,
        follow_up_ms: 1_800_000,
        expected_orders: 10,
        min_per_arm: 5,
    };
    let mut enrollments = Vec::new();
    let mut observations = Vec::new();
    let mut records = Vec::new();

    // Independent sandbox runs with distinct vehicles, drivers and receipts.
    for i in 0..study.expected_orders {
        let assisted = i % 2 == 1;
        let completed = i / 2 < if assisted { 4 } else { 3 };
        let base = (i as u128 + 1) * 1_000;
        let stamp = Stamp {
            snapshot_id: id(base + 2),
            ..stamp
        };
        let car = supply(stamp, base);
        let (input, mut journal) = request(stamp, engine, true, base);
        let trip_id = input.trip.request.id;
        enrollments.push(Enrollment {
            scope: study.scope.clone(),
            trip_id,
            arm: if assisted {
                Arm::Assisted
            } else {
                Arm::Standard
            },
            role: Role::Accepted,
            block_id: id(base + 3),
            at_ms: NOW - 130_000,
            revision: input.trip.revision,
        });
        let row = input
            .route(engine, &[&car], Some(traffic.clone()), |_, _, _| true)
            .unwrap();
        let snapshot = Snapshot {
            stamp,
            supply: vec![car],
            rows: vec![row],
            complete: true,
        };
        let review = evaluate(&snapshot, NOW).unwrap();
        let Decision::Review { alternative, .. } = review.pickups[0].decision else {
            panic!("expected a recommendation for both arms")
        };
        observations.push(Observation::capture(&study.scope, &snapshot, NOW).unwrap());

        if assisted {
            advance(
                &mut journal,
                NOW + 1_000,
                Action::Release {
                    reason: ReleaseReason::OperatorReassign,
                },
                None,
            );
            assign_and_accept(&mut journal, NOW + 2_000, alternative.vehicle);
        }
        if completed {
            let arrival = NOW + if assisted { 36_000 } else { 420_000 };
            advance(&mut journal, arrival, Action::Arrive, None);
            advance(&mut journal, arrival + 20_000, Action::Start, None);
            advance(&mut journal, arrival + 80_000, Action::Complete, None);
        } else {
            advance(
                &mut journal,
                NOW + 24_000,
                Action::Cancel {
                    reason: CancellationReason::RiderCancelled,
                },
                None,
            );
        }
        let last = journal.last().unwrap();
        let settlement = Settlement {
            study_id: study.scope.study_id,
            tenant: study.scope.tenant,
            mode: study.scope.mode,
            trip_id,
            receipt_id: id(base + 4),
            final_revision: last.revision,
            posted_at_ms: last.occurred_at_ms + 1_000,
            margin_before_cost_halalas: if completed { 500 } else { 0 },
            rescue_cost_halalas: if assisted { 120 } else { 0 },
            driver_net_halalas: if completed { 1_800 } else { 0 },
            empty_m: match (assisted, completed) {
                (true, true) => 120,
                (true, false) => 90,
                (false, true) => 2_350,
                (false, false) => 60,
            },
        };
        records.push(Record {
            scope: study.scope.clone(),
            trip_id,
            journal,
            settlement: Some(settlement),
        });
    }

    // Charge every assisted order, even the one cancelled after reassignment.
    for (cost, expected_net) in [(120, -20.0), (25, 75.0)] {
        for (entry, record) in enrollments.iter().zip(&mut records) {
            if entry.arm == Arm::Assisted {
                record.settlement.as_mut().unwrap().rescue_cost_halalas = cost;
            }
        }
        let result = report(
            &study,
            &enrollments,
            &observations,
            &records,
            study.closes_at_ms + study.follow_up_ms,
        )
        .unwrap();
        assert_eq!(result.standard.all.completed, 3);
        assert_eq!(result.assisted.all.completed, 4);
        assert_eq!(result.standard.all.matched_acceptances, 0);
        assert_eq!(result.assisted.all.matched_acceptances, 5);
        let comparison = result.comparison.as_ref().unwrap();
        let completion = comparison.completion_delta_bp.as_f64();
        let net = comparison.net_per_order_halalas.as_ref().unwrap().as_f64();
        assert_eq!(completion, 2_000.0);
        assert_eq!(net, expected_net);
        println!("synthetic controlled example | completed standard {}/5, assisted {}/5 | matched acceptances {}/5 | completion {completion:+} bp | cost {cost} halalas per assisted order | net difference {net:+} halalas/order",
            result.standard.all.completed, result.assisted.all.completed, result.assisted.all.matched_acceptances);
    }
}
