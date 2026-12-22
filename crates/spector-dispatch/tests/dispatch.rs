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
        pickup_basis: EstimateBasis::Mixed,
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
                snapshot_status: SnapshotStatus::Fresh,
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
