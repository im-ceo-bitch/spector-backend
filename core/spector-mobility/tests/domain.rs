use spector_core::RuntimeMode;
use spector_fleet::ServiceClass;
use spector_mobility::*;
use spector_telemetry::Coordinate;
use spector_trip::{NewTrip, Trip};
use uuid::Uuid;
const NOW: i64 = 1_800_000_000_000;
fn id(n: u128) -> Uuid {
    Uuid::from_u128(n)
}
fn c(lon: f64, lat: f64) -> Coordinate {
    Coordinate { lon, lat }
}
fn zone(lon: f64, lat: f64, radius_m: u32) -> Zone {
    Zone {
        center: c(lon, lat),
        radius_m,
    }
}
fn airport() -> Policy {
    Policy {
        id: id(1),
        code: "ruh-demo".into(),
        version: 1,
        graph_sha256: "a".repeat(64),
        source: Source::Synthetic,
        approval_ref: "synthetic-only".into(),
        valid_from_ms: NOW - 1000,
        valid_until_ms: NOW + 100000,
        service: Service::AirportQueue(AirportQueue {
            airport_iata: "RUH".into(),
            terminal: "محطة تجريبية".into(),
            pickup: zone(46.6705, 24.7, 30),
            staging: zone(46.6703, 24.7, 40),
            fleet_ids: vec![id(2)],
            service_class: ServiceClass::Comfort,
            capacity: 100,
            ticket_ttl_seconds: 900,
            max_pickup_radius_m: 1000,
            max_pickup_seconds: 300,
            avoid_tolls: true,
        }),
    }
}
fn trip(p: Coordinate, d: Coordinate, cls: ServiceClass) -> Trip {
    Trip::new(
        NewTrip {
            id: id(4),
            external_ref: "fixture".into(),
            pickup: p,
            dropoff: d,
            service_class: cls,
            passenger_count: 1,
            wheelchair_accessible: false,
        },
        NOW,
    )
    .unwrap()
}
#[test]
fn operator_policy_is_graph_pinned_time_bounded_and_mode_separated() {
    let mut p = airport();
    p.validate().unwrap();
    let r = PolicyRecord {
        policy: p.clone(),
        published_at_ms: NOW - 1000,
        retired_at_ms: None,
    };
    assert!(r.active(RuntimeMode::Sandbox, NOW).is_ok());
    assert!(r.active(RuntimeMode::Sandbox, p.valid_until_ms).is_err());
    assert!(r.active(RuntimeMode::Production, NOW).is_err());
    p.source = Source::OperatorApproved;
    assert!(p.allowed_mode(RuntimeMode::Production));
    assert!(!p.allowed_mode(RuntimeMode::Sandbox));
    p.graph_sha256 = "not-a-sha".into();
    assert!(p.validate().is_err());
    p = airport();
    p.valid_until_ms = i64::MAX;
    assert!(p.validate().is_err());
}
#[test]
fn airport_staging_and_pickup_are_separate_bounded_geofences() {
    let p = airport();
    let a = p.airport().unwrap();
    assert!(a.staging.admits_fix(a.staging.center, 5.));
    assert!(a.admits_road_pair(a.staging.center, a.pickup.center, a.pickup.center));
    assert!(!a.admits_road_pair(a.staging.center, a.pickup.center, c(46.68, 24.7)));
    assert!(!a.admits_road_pair(c(46.68, 24.7), a.pickup.center, a.pickup.center));
    assert!(!a.staging.admits_fix(a.staging.center, 41.));
    assert!(!a.staging.admits_fix(c(46.8, 24.7), 1.));
    assert!(a
        .validate_trip(&trip(
            a.pickup.center,
            c(46.68, 24.7),
            ServiceClass::Comfort
        ))
        .is_ok());
    assert!(a
        .validate_trip(&trip(c(46.9, 24.7), c(46.68, 24.7), ServiceClass::Comfort))
        .is_err());
    assert!(a
        .validate_trip(&trip(
            a.pickup.center,
            c(46.68, 24.7),
            ServiceClass::Economy
        ))
        .is_err());
}
#[test]
fn disallows_unbounded_queues_duplicate_fleets_and_remote_staging() {
    let mut p = airport();
    if let Service::AirportQueue(a) = &mut p.service {
        a.capacity = 501;
    }
    assert!(p.validate().is_err());
    p = airport();
    if let Service::AirportQueue(a) = &mut p.service {
        a.fleet_ids.push(id(2));
    }
    assert!(p.validate().is_err());
    p = airport();
    if let Service::AirportQueue(a) = &mut p.service {
        a.staging.center = c(39.2, 21.5);
    }
    assert!(p.validate().is_err());
}
#[test]
fn claim_constraints_come_from_policy_not_client() {
    let p = airport();
    let r = ClaimRequest {
        claim_id: id(99),
        expected_ticket_id: id(100),
        trip_id: id(4),
        expected_trip_revision: 2,
    };
    let q = r.dispatch_request(&p).unwrap();
    assert_eq!(q.candidate_limit, 1);
    assert_eq!(q.radius_m, 1000);
    assert_eq!(q.max_pickup_seconds, 300);
    assert_eq!(q.expected_revision, 2);
    assert!(q.avoid_tolls);
}
#[test]
fn directed_regional_corridor_checks_endpoints_class_and_orientation() {
    // Illustrative broad geographic centers, not licensed service boundaries.
    let mut p = airport();
    p.service = Service::RegionalCorridor(RegionalCorridor {
        origin_label: "Jeddah demo".into(),
        destination_label: "Makkah demo".into(),
        origin: zone(39.2, 21.5, 10_000),
        destination: zone(39.83, 21.42, 10_000),
        service_classes: vec![ServiceClass::Comfort],
        max_distance_m: 250_000,
        max_driving_seconds: 14400,
        avoid_tolls: false,
    });
    p.validate().unwrap();
    let r = p.corridor().unwrap();
    let direct = trip(r.origin.center, r.destination.center, ServiceClass::Comfort);
    let route = r.route_request(&direct, p.graph_sha256.clone()).unwrap();
    assert_eq!(route.origin, r.origin.center);
    assert_eq!(route.destination, r.destination.center);
    assert!(r
        .route_request(
            &trip(r.destination.center, r.origin.center, ServiceClass::Comfort),
            p.graph_sha256.clone()
        )
        .is_err());
    assert!(r
        .route_request(
            &trip(r.origin.center, r.destination.center, ServiceClass::Economy),
            p.graph_sha256.clone()
        )
        .is_err());
    if let Service::RegionalCorridor(r) = &mut p.service {
        r.destination = r.origin;
    }
    assert!(p.validate().is_err());
}
#[test]
fn retirement_is_irreversible_at_policy_level() {
    let p = airport();
    let r = PolicyRecord {
        policy: p,
        published_at_ms: NOW - 1000,
        retired_at_ms: Some(NOW),
    };
    assert!(r.active(RuntimeMode::Sandbox, NOW).is_err());
    assert!(JoinRequest {
        ticket_id: Uuid::nil(),
        session_id: id(1),
        expected_session_revision: 1
    }
    .validate()
    .is_err());
    assert!(ClaimRequest {
        claim_id: id(1),
        expected_ticket_id: id(2),
        trip_id: id(3),
        expected_trip_revision: 0
    }
    .validate()
    .is_err());
}
