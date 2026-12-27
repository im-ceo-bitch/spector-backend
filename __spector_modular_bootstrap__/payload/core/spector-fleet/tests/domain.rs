use spector_fleet::*;
use spector_telemetry::{Coordinate, FRESH_MS, MAX_NEARBY_CANDIDATES};
use uuid::Uuid;

fn id(n: u128) -> Uuid {
    Uuid::from_u128(n)
}
fn identity(n: u128) -> OpenSession {
    OpenSession {
        id: id(n),
        fleet_id: id(1),
        driver_id: id(n + 100_000),
        vehicle_id: id(n + 200_000),
    }
}
fn command(rev: i64, action: SessionAction) -> SessionCommand {
    SessionCommand {
        expected_revision: rev,
        action,
    }
}
fn query() -> CandidateQuery {
    CandidateQuery {
        lon: 46.67,
        lat: 24.7,
        radius_m: 1000.,
        fleet_id: None,
        provider_kind: None,
        service_class: None,
        min_seats: 1,
        require_wheelchair_accessible: false,
        limit: 10,
    }
}
const NOW: i64 = 1_000_000;
fn input(n: u128, lon: f64) -> CandidateInput {
    CandidateInput {
        session: Session::new(identity(n), NOW - 1000).unwrap(),
        provider_kind: ProviderKind::Partner,
        service_class: ServiceClass::Comfort,
        passenger_seats: 4,
        wheelchair_accessible: false,
        coordinate: Coordinate { lon, lat: 24.7 },
        recorded_at_ms: NOW - 100,
        received_at_ms: NOW - 50,
        accuracy_m: 5.,
    }
}
#[test]
fn registrations_and_queries_validate() {
    let mut reg = Registration::Provider {
        id: id(1),
        external_ref: "riyadh:001".into(),
        label: "الرياض".into(),
        provider_kind: ProviderKind::Owned,
    };
    reg.validate().unwrap();
    if let Registration::Provider { external_ref, .. } = &mut reg {
        *external_ref = "has spaces".into();
    }
    assert!(reg.validate().is_err());
    let vehicle = Registration::Vehicle {
        id: id(2),
        fleet_id: id(1),
        external_ref: "v-2".into(),
        service_class: ServiceClass::Economy,
        passenger_seats: 0,
        wheelchair_accessible: false,
    };
    assert!(vehicle.validate().is_err());
    let mut s = identity(3);
    s.driver_id = s.vehicle_id;
    assert!(s.validate().is_err());
    let mut q = query();
    q.lat = 51.;
    assert!(q.validate().is_err());
    q = query();
    q.min_seats = 16;
    assert!(q.validate().is_err());
    q = query();
    q.radius_m = f64::NAN;
    assert!(q.validate().is_err());
    q = query();
    q.limit = 101;
    assert!(q.validate().is_err());
    let page = page(vec![id(1), id(2), id(3)], 2, |i| *i);
    assert_eq!(page.items, vec![id(1), id(2)]);
    assert_eq!(page.next_after_id, Some(id(2)));
    assert!(page.has_more);
}
#[test]
fn lifecycle_cas_pause_heartbeat_resume_and_expiry() {
    let s = Session::new(identity(3), NOW).unwrap();
    assert!(s.is_available(NOW));
    assert!(!s.is_available(NOW + LEASE_MS));
    assert!(matches!(
        s.transition(command(1, SessionAction::Heartbeat), NOW + LEASE_MS, true),
        Err(FleetError::Inactive)
    ));
    assert!(matches!(
        s.transition(command(2, SessionAction::Pause), NOW, true),
        Err(FleetError::Conflict)
    ));
    assert!(matches!(
        s.transition(command(1, SessionAction::Heartbeat), NOW, false),
        Err(FleetError::Disabled)
    ));
    let paused = s
        .transition(command(1, SessionAction::Pause), NOW + 1, true)
        .unwrap();
    assert!(!paused.is_available(NOW + 1));
    let heartbeat = paused
        .transition(command(2, SessionAction::Heartbeat), NOW + 500, true)
        .unwrap();
    assert_eq!(heartbeat.state, SessionState::Paused);
    assert_eq!(heartbeat.lease_until_ms, NOW + 500 + LEASE_MS);
    let resumed = heartbeat
        .transition(command(3, SessionAction::Resume), NOW + 600, true)
        .unwrap();
    assert!(resumed.is_available(NOW + 600));
    let closed = resumed
        .transition(
            command(4, SessionAction::Close),
            NOW + LEASE_MS + 1000,
            false,
        )
        .unwrap();
    assert_eq!(closed.close_reason, Some(CloseReason::Operator));
    assert_eq!(
        closed
            .transition(
                command(5, SessionAction::Close),
                NOW + LEASE_MS + 2000,
                false
            )
            .unwrap(),
        closed
    );
    assert!(matches!(
        closed.transition(
            command(5, SessionAction::Resume),
            NOW + LEASE_MS + 2000,
            true
        ),
        Err(FleetError::Inactive)
    ));
}
#[test]
fn candidates_filter_before_exact_ranking() {
    let a = input(2, 46.67);
    let b = input(3, 46.67);
    let c = input(4, 46.675);
    let mut stale = input(5, 46.67);
    stale.recorded_at_ms = NOW - FRESH_MS - 1;
    let mut future = input(6, 46.67);
    future.recorded_at_ms = NOW + 1;
    let mut accuracy = input(7, 46.67);
    accuracy.accuracy_m = 26.;
    let mut paused = input(8, 46.67);
    paused.session.state = SessionState::Paused;
    let mut expired = input(9, 46.67);
    expired.session.lease_until_ms = NOW;
    let mut future_receipt = input(10, 46.67);
    future_receipt.received_at_ms = NOW + 1;
    let mut q = query();
    q.provider_kind = Some(ProviderKind::Partner);
    q.min_seats = 4;
    q.service_class = Some(ServiceClass::Comfort);
    let result = rank_candidates(
        q,
        NOW,
        vec![
            c,
            b.clone(),
            accuracy,
            future,
            a.clone(),
            stale,
            paused,
            expired,
            future_receipt,
            input(11, 46.69),
        ],
    )
    .unwrap();
    assert_eq!(
        result
            .candidates
            .iter()
            .map(|r| r.vehicle_id)
            .collect::<Vec<_>>(),
        vec![
            a.session.identity.vehicle_id,
            b.session.identity.vehicle_id,
            identity(4).vehicle_id
        ]
    );
    assert_eq!(result.candidates[0].distance_m, 0.);
    q.require_wheelchair_accessible = true;
    assert!(rank_candidates(q, NOW, vec![a])
        .unwrap()
        .candidates
        .is_empty());
}
#[test]
fn bounded_work_and_duplicate_invariant() {
    let q = query();
    assert!(matches!(
        rank_candidates(q, NOW, vec![input(2, 46.67); MAX_NEARBY_CANDIDATES + 1]),
        Err(FleetError::Budget)
    ));
    assert!(matches!(
        rank_candidates(q, NOW, vec![input(2, 46.67); 2]),
        Err(FleetError::Internal)
    ));
    let mut q = query();
    q.limit = 1;
    assert_eq!(
        rank_candidates(q, NOW, vec![input(3, 46.6701), input(2, 46.67)])
            .unwrap()
            .candidates[0]
            .vehicle_id,
        identity(2).vehicle_id
    );
}

#[test]
fn internal_census_does_not_inherit_public_page_limit() {
    let rows: Vec<_> = (2..=202).map(|n| input(n, 46.67)).collect();
    let paged = rank_candidates(query(), NOW, rows.clone()).unwrap();
    let complete = census_candidates(query(), NOW, rows).unwrap();
    assert_eq!(paged.candidates.len(), 10);
    assert_eq!(complete.candidates.len(), 201);
    assert!(matches!(
        census_candidates(
            query(),
            NOW,
            vec![input(2, 46.67); MAX_NEARBY_CANDIDATES + 1]
        ),
        Err(FleetError::Budget)
    ));
}
