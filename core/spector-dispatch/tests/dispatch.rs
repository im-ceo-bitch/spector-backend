use spector_dispatch::*;
use spector_eta::{EstimateBasis, EstimateContext, PickupBatch, PickupQuote};
use spector_fleet::{Candidate, CandidateResult, ProviderKind, ServiceClass};
use spector_telemetry::Coordinate;
use spector_traffic::SnapshotStatus;
use spector_trip::{NewTrip, Trip};
use uuid::Uuid;
const NOW: i64 = 1_800_000_000_000;
fn id(n: u128) -> Uuid {
    Uuid::from_u128(n)
}
fn coord() -> Coordinate {
    Coordinate {
        lon: 46.67,
        lat: 24.7,
    }
}
fn trip(n: u128) -> Trip {
    Trip::new(
        NewTrip {
            id: id(n),
            external_ref: n.to_string(),
            pickup: coord(),
            dropoff: Coordinate {
                lon: 46.671,
                lat: 24.7,
            },
            service_class: ServiceClass::Comfort,
            passenger_count: 2,
            wheelchair_accessible: false,
        },
        NOW - 1000,
    )
    .unwrap()
}
fn request(t: &Trip) -> DispatchRequest {
    DispatchRequest {
        dispatch_id: id(10000 + t.request.id.as_u128()),
        expected_revision: 1,
        graph_sha256: "a".repeat(64),
        radius_m: 3000,
        candidate_limit: 8,
        max_pickup_seconds: 300,
        avoid_tolls: false,
    }
}
fn candidate(n: u128, dist: f64) -> Candidate {
    Candidate {
        session_id: id(200 + n),
        session_revision: 1,
        fleet_id: id(100),
        driver_id: id(300 + n),
        vehicle_id: id(400 + n),
        provider_kind: ProviderKind::Partner,
        service_class: ServiceClass::Comfort,
        passenger_seats: 4,
        wheelchair_accessible: false,
        lease_until_ms: NOW + 60_000,
        coordinate: coord(),
        fix_recorded_at_ms: NOW - 500,
        fix_age_ms: 500,
        accuracy_m: 4.,
        distance_m: dist,
    }
}
fn quote(secs: u64) -> PickupQuote {
    PickupQuote {
        pickup_seconds: secs,
        pickup_distance_m: secs as f64 * 5.,
        passenger_seconds: 120,
        passenger_distance_m: 700.,
        pickup_basis: EstimateBasis::StaticBaseline,
        passenger_basis: EstimateBasis::StaticBaseline,
    }
}
fn make(t: &Trip, rows: Vec<(Candidate, Option<PickupQuote>)>) -> Plan {
    let request = request(t);
    let (candidates, quotes) = rows.into_iter().unzip();
    rank(
        t,
        request.clone(),
        CandidateResult {
            schema_version: 1,
            evaluated_at_ms: NOW,
            candidates,
        },
        PickupBatch {
            context: EstimateContext {
                schema_version: 1,
                policy: spector_eta::POLICY,
                graph_sha256: request.graph_sha256.clone(),
                evaluated_at_ms: NOW,
                snapshot_status: SnapshotStatus::Missing,
                traffic_snapshot: None,
            },
            quotes,
        },
    )
    .unwrap()
}
#[test]
fn road_eta_wins_over_geodesic_distance_and_excludes_bad_routes() {
    let t = trip(1);
    let p = make(
        &t,
        vec![
            (candidate(1, 20.), Some(quote(90))),
            (candidate(2, 70.), Some(quote(15))),
            (candidate(3, 10.), None),
            (candidate(4, 40.), Some(quote(301))),
        ],
    );
    assert_eq!(p.disposition, Disposition::Ranked);
    assert_eq!(p.ranked[0].vehicle_id, id(402));
    assert_eq!(
        (
            p.considered,
            p.unreachable,
            p.above_pickup_limit,
            p.ranked.len()
        ),
        (4, 1, 1, 2)
    );
    assert_eq!(p.ranked[0].quote.pickup_seconds, 15);
    assert!(p.ranked[0].matches(&candidate(2, 70.)));
    let mut c = candidate(2, 70.);
    c.fix_recorded_at_ms += 1;
    assert!(!p.ranked[0].matches(&c));
}
#[test]
fn distinct_no_match_reasons_and_deterministic_ties() {
    let t = trip(1);
    assert_eq!(make(&t, vec![]).disposition, Disposition::NoEligibleSupply);
    assert_eq!(
        make(&t, vec![(candidate(1, 1.), None)]).disposition,
        Disposition::NoFeasibleRoute
    );
    assert_eq!(
        make(&t, vec![(candidate(1, 1.), Some(quote(301)))]).disposition,
        Disposition::PickupLimitExceeded
    );
    let a = make(
        &t,
        vec![
            (candidate(2, 1.), Some(quote(20))),
            (candidate(1, 1.), Some(quote(20))),
        ],
    );
    let b = make(
        &t,
        vec![
            (candidate(1, 1.), Some(quote(20))),
            (candidate(2, 1.), Some(quote(20))),
        ],
    );
    assert_eq!(a, b);
    assert_eq!(a.ranked[0].vehicle_id, id(401));
}
#[test]
fn request_limits_and_stale_revision() {
    let t = trip(1);
    let mut q = request(&t);
    q.candidate_limit = 13;
    assert!(q.validate().is_err());
    q.candidate_limit = 1;
    q.radius_m = 10001;
    assert!(q.validate().is_err());
    q.radius_m = 100;
    q.expected_revision = 2;
    assert!(matches!(q.query(&t), Err(DispatchError::Conflict)));
}
#[test]
fn batch_solver_maximizes_served_then_minimizes_wait_without_duplicate_supply() {
    // Greedy first-trip choice leaves trip 2 unserved. Existing Hungarian
    // solver assigns the slightly slower vehicle to trip 1 and both get rides.
    let first = make(
        &trip(1),
        vec![
            (candidate(1, 2.), Some(quote(1))),
            (candidate(2, 3.), Some(quote(3))),
        ],
    );
    let second = make(&trip(2), vec![(candidate(1, 2.), Some(quote(2)))]);
    let empty = make(&trip(3), vec![]);
    let p = match_batch(&[first.clone(), second.clone(), empty.clone()]).unwrap();
    assert_eq!(p.matched.len(), 2);
    assert_eq!(p.matched[0].vehicle_id, id(402));
    assert_eq!(p.matched[1].vehicle_id, id(401));
    assert_eq!(p.unmatched_trip_ids, vec![id(3)]);
    assert_eq!(p.total_pickup_seconds, 5);
    assert_eq!(
        p,
        match_batch(&[empty, second.clone(), first.clone()]).unwrap()
    );
    assert!(match_batch(&[first.clone(), first]).is_err());
    let mut conflict = second.clone();
    conflict.ranked[0].vehicle_id = id(500);
    conflict.trip_id = id(4);
    assert!(match_batch(&[second, conflict]).is_err());
}
#[test]
fn deterministic_1000_batch_trials() {
    let mut total = 0;
    for n in 1..=1000_u64 {
        let a = make(
            &trip(1),
            vec![
                (candidate(1, 1.), Some(quote(n % 100 + 1))),
                (candidate(2, 2.), Some(quote(50))),
            ],
        );
        let b = make(&trip(2), vec![(candidate(1, 1.), Some(quote(10)))]);
        let result = match_batch(&[a.clone(), b.clone()]).unwrap();
        assert_eq!(result, match_batch(&[b, a]).unwrap());
        assert_eq!(result.total_pickup_seconds, 60);
        total += result.matched.len();
    }
    assert_eq!(total, 2000);
}

#[test]
fn dispatch_rejects_untrusted_maps_contract_and_non_finite_costs() {
    let t = trip(9);
    let r = request(&t);
    let candidates = || CandidateResult {
        schema_version: spector_fleet::SCHEMA,
        evaluated_at_ms: NOW,
        candidates: vec![candidate(1, 1.)],
    };
    let batch = || PickupBatch {
        context: EstimateContext {
            schema_version: spector_eta::SCHEMA,
            policy: spector_eta::POLICY,
            graph_sha256: r.graph_sha256.clone(),
            evaluated_at_ms: NOW,
            snapshot_status: SnapshotStatus::Missing,
            traffic_snapshot: None,
        },
        quotes: vec![Some(quote(20))],
    };
    assert!(rank(&t, r.clone(), candidates(), batch()).is_ok());
    let mut b = batch();
    b.context.schema_version += 1;
    assert!(matches!(
        rank(&t, r.clone(), candidates(), b),
        Err(DispatchError::Internal)
    ));
    let mut b = batch();
    b.context.policy = "unknown-policy";
    assert!(rank(&t, r.clone(), candidates(), b).is_err());
    let mut b = batch();
    b.context.graph_sha256 = "b".repeat(64);
    assert!(rank(&t, r.clone(), candidates(), b).is_err());
    let mut b = batch();
    b.context.snapshot_status = SnapshotStatus::Fresh;
    assert!(rank(&t, r.clone(), candidates(), b).is_err());
    let mut b = batch();
    b.quotes[0].as_mut().unwrap().pickup_basis = EstimateBasis::Mixed;
    assert!(rank(&t, r.clone(), candidates(), b).is_err());
    let mut b = batch();
    b.quotes[0].as_mut().unwrap().pickup_distance_m = f64::NAN;
    assert!(rank(&t, r.clone(), candidates(), b).is_err());
    let mut stale = candidates();
    stale.schema_version += 1;
    assert!(rank(&t, r.clone(), stale, batch()).is_err());
    let mut invalid = candidates();
    invalid.evaluated_at_ms = i64::MIN;
    assert!(rank(&t, r.clone(), invalid, batch()).is_err());
}

#[test]
fn scheduler_evidence_and_age_tie_break_share_the_solver() {
    // Older request's UUID sorts after newer request. In equal-cost scarcity
    // the caller-provided age order must win without changing the primary ETA objective.
    let newer = make(&trip(1), vec![(candidate(1, 1.), Some(quote(20)))]);
    let older = make(&trip(2), vec![(candidate(1, 1.), Some(quote(20)))]);
    let (result, evidence) = evaluate_batch(id(999), &[older.clone(), newer.clone()]).unwrap();
    assert_eq!(result.matched[0].trip_id, older.trip_id);
    assert_eq!(evidence.planned_matches, 1);
    assert_eq!(evidence.greedy_matches, 1);
    assert_eq!(
        minimum_pickup_assignment(&[vec![Some(20)], vec![Some(20)]]).unwrap(),
        vec![Some(0), None]
    );
    let two_options = make(
        &trip(2),
        vec![
            (candidate(1, 1.), Some(quote(10))),
            (candidate(2, 2.), Some(quote(12))),
        ],
    );
    let (result, evidence) = evaluate_batch(id(1000), &[two_options, newer]).unwrap();
    assert_eq!(result.matched.len(), 2);
    assert_eq!(evidence.greedy_matches, 1);
    assert_eq!(evidence.planned_pickup_seconds, 32);
    assert_eq!(evidence.greedy_pickup_seconds, 10);
}

#[test]
fn age_is_secondary_to_total_eta_and_cardinality() {
    let r = minimum_pickup_assignment(&[vec![Some(21)], vec![Some(20)]]).unwrap();
    assert_eq!(r, vec![None, Some(0)]);
    let r =
        minimum_pickup_assignment(&[vec![Some(0), Some(1800)], vec![Some(1800), None]]).unwrap();
    assert_eq!(r, vec![Some(1), Some(0)]);
}

#[test]
fn core05_commit_rejects_stale_and_incompatible_route_evidence() {
    use spector_core::contracts::{Sha256Hex, TrafficValidity, TrafficWindow};
    let t = trip(910);
    let p = make(&t, vec![(candidate(1, 15.), Some(quote(30)))]);
    assert!(p.validate_eta_commit(NOW).is_ok());
    assert!(matches!(
        p.validate_eta_commit(NOW + PLAN_TTL_MS + 1),
        Err(DispatchError::SupplyChanged)
    ));
    let mut changed = p.clone();
    changed.route_evaluation.as_mut().unwrap().graph_sha256 =
        Sha256Hex::parse(&"b".repeat(64)).unwrap();
    assert!(changed.validate_eta_commit(NOW).is_err());
    let mut missing = p.clone();
    missing.route_evaluation = None;
    assert!(missing.validate_eta_commit(NOW).is_err());
    let mut fresh = p.clone();
    fresh.traffic_status = SnapshotStatus::Fresh;
    fresh.traffic_as_of_ms = Some(NOW - 100);
    let e = fresh.route_evaluation.as_mut().unwrap();
    e.traffic_status = TrafficValidity::Fresh;
    e.traffic_window = Some(TrafficWindow {
        graph_sha256: e.graph_sha256.clone(),
        as_of_ms: NOW - 100,
        expires_at_ms: NOW + 500,
    });
    fresh.ranked[0].quote.pickup_basis = EstimateBasis::Mixed;
    assert!(fresh.validate_eta_commit(NOW + 499).is_ok());
    assert!(matches!(
        fresh.validate_eta_commit(NOW + 500),
        Err(DispatchError::SupplyChanged)
    ));
    let mut expired = fresh.clone();
    expired.traffic_status = SnapshotStatus::Expired;
    let e = expired.route_evaluation.as_mut().unwrap();
    e.traffic_status = TrafficValidity::Expired;
    e.traffic_window.as_mut().unwrap().expires_at_ms = NOW;
    assert!(expired.validate_eta_commit(NOW).is_err());
    expired.ranked[0].quote.pickup_basis = EstimateBasis::StaticBaseline;
    assert!(expired.validate_eta_commit(NOW).is_ok());
}
#[test]
fn core05_calibration_is_bounded_chronological_and_honest() {
    use spector_trip::{Action, Assignment, Command};
    let t = trip(911);
    let p = make(&t, vec![(candidate(1, 15.), Some(quote(30)))]);
    let c = &p.ranked[0];
    let next = t
        .transition(
            &Command {
                command_id: id(999),
                expected_revision: 1,
                transition: Action::Assign {
                    session_id: c.session_id,
                    expected_session_revision: 1,
                    max_pickup_distance_m: 500.,
                },
            },
            NOW,
            Some(Assignment {
                session_id: c.session_id,
                session_revision: 1,
                fleet_id: c.fleet_id,
                driver_id: c.driver_id,
                vehicle_id: c.vehicle_id,
            }),
        )
        .unwrap();
    let cold = calibrate(vec![60_000; 19], NOW).unwrap();
    assert_eq!(cold.allowance_ms, 0);
    assert_eq!(cold.residual_p90_ms, None);
    assert!(calibrate(vec![0; 129], NOW).is_err());
    assert_eq!(
        calibrate(vec![900_000; 20], NOW).unwrap().allowance_ms,
        300_000
    );
    assert_eq!(calibrate(vec![-30000; 20], NOW).unwrap().allowance_ms, 0);
    // Synthetic chronological split, not a real-world accuracy study.
    let history: Vec<_> = (0..40).map(|i| 45_000 + (i % 5) * 5_000).collect();
    let calibration = calibrate(history, NOW).unwrap();
    let promise = promise(&p, 0, &next, AssignmentSource::Direct, calibration).unwrap();
    let heldout: Vec<_> = (0..20)
        .map(|i| EtaObservation {
            assignment_revision: 2,
            source: AssignmentSource::Direct,
            cohort: Cohort {
                lat_cell: 494,
                lon_cell: 933,
                saudi_slot: 2,
                weekend: false,
            },
            requested_at_ms: NOW - 1000,
            assigned_at_ms: NOW,
            accepted_at_ms: Some(NOW + 5000),
            arrived_at_ms: Some(NOW + 30_000 + 45_000 + (i % 5) * 5_000),
            started_at_ms: None,
            completed_at_ms: None,
            closed_at_ms: None,
            close_state: None,
            airport_driver_queue_ms: None,
            promise: Some(promise.clone()),
        })
        .collect();
    let m = metrics(&heldout);
    assert_eq!(m.pickup_road_error.mae_seconds, Some(55.));
    assert_eq!(m.pickup_operational_error.mae_seconds, Some(6.));
    assert_eq!(
        m.pickup_operational_error.p90_absolute_error_seconds,
        Some(10.)
    );
    assert_eq!(m.empirical_band_coverage, Some(1.));
    let report = report(
        EtaReportQuery {
            from_ms: NOW - 20,
            to_ms: NOW + 20,
        },
        heldout.clone(),
        false,
    );
    assert_eq!(report.cohorts.len(), 1);
    assert_eq!(report.total.assignments, 20);
    assert_eq!(metrics(&[]).prediction_coverage, None);
    let mut view = MobilityEtaView::new(
        EtaState {
            trip: next,
            current: Some(heldout[0].clone()),
        },
        NOW,
    );
    view.live_status = LiveStatus::NoRoute;
    view.assess(NOW);
    assert_eq!(view.advice, EtaAdvice::ReviewPickupRoute);
    view.live_status = LiveStatus::LocationUnavailable;
    view.assess(NOW + 300_000);
    assert_eq!(view.advice, EtaAdvice::ReviewPickupDelay);
}
