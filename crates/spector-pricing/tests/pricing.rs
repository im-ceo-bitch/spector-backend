use spector_core::RuntimeMode;
use spector_eta::EstimateBasis;
use spector_fleet::ServiceClass;
use spector_pricing::*;
use spector_telemetry::Coordinate;
use spector_traffic::SnapshotStatus;
use spector_trip::{Action, Assignment, Command, NewTrip, Trip, TripState};
use uuid::Uuid;
const NOW: i64 = 1_800_000_000_000;
fn id(n: u128) -> Uuid {
    Uuid::from_u128(n)
}
fn policy() -> Tariff {
    Tariff {
        id: id(10),
        code: "riyadh-demo".into(),
        version: 1,
        market: Market::Riyadh,
        service_class: ServiceClass::Comfort,
        kind: FareKind::AppUpfront,
        source: PolicySource::Synthetic,
        approval_ref: "fixture-only".into(),
        graph_sha256: "a".repeat(64),
        valid_from_ms: NOW - 1000,
        valid_until_ms: NOW + 600_000,
        quote_ttl_seconds: 120,
        base_halalas: 500,
        per_km_halalas: 200,
        per_minute_halalas: 60,
        booking_halalas: 100,
        fixed_discount_halalas: 200,
        multiplier_bps: 12000,
        max_multiplier_bps: 15000,
        min_halalas: 1000,
        max_halalas: 5000,
        tax: TaxPolicy {
            mode: TaxMode::Inclusive,
            vat_bps: 1500,
            treatment_ref: "synthetic-vat".into(),
        },
        platform_share_bps: 1500,
        avoid_tolls: true,
    }
}
fn trip() -> Trip {
    Trip::new(
        NewTrip {
            id: id(1),
            external_ref: "ride-1".into(),
            pickup: Coordinate {
                lon: 46.67,
                lat: 24.7,
            },
            dropoff: Coordinate {
                lon: 46.68,
                lat: 24.7,
            },
            service_class: ServiceClass::Comfort,
            passenger_count: 2,
            wheelchair_accessible: false,
        },
        NOW - 500,
    )
    .unwrap()
}
fn evidence(t: &Trip) -> Evidence {
    Evidence {
        graph_sha256: "a".repeat(64),
        origin: t.request.pickup,
        destination: t.request.dropoff,
        distance_m: 7500,
        driving_seconds: 600,
        traffic_status: SnapshotStatus::Fresh,
        traffic_as_of_ms: Some(NOW - 100),
        estimate_basis: EstimateBasis::Mixed,
        evaluated_at_ms: NOW,
        uses_toll_road: false,
    }
}
fn request() -> QuoteRequest {
    QuoteRequest {
        quote_id: id(20),
        tariff_id: id(10),
        expected_revision: 1,
    }
}
#[test]
fn exact_sar_breakdown_inclusive_and_exclusive() {
    let mut p = policy();
    let f = calculate(&p, RuntimeMode::Sandbox, 7500, 600, NOW).unwrap();
    assert_eq!(
        (
            f.base_halalas,
            f.distance_halalas,
            f.time_halalas,
            f.multiplier_adjustment_halalas
        ),
        (500, 1500, 600, 520)
    );
    assert_eq!(
        (
            f.nominal_halalas,
            f.net_halalas,
            f.vat_halalas,
            f.total_halalas
        ),
        (3020, 2626, 394, 3020)
    );
    assert_eq!(
        (f.indicative_platform_halalas, f.indicative_supplier_halalas),
        (394, 2232)
    );
    p.tax.mode = TaxMode::Exclusive;
    let f = calculate(&p, RuntimeMode::Sandbox, 7500, 600, NOW).unwrap();
    assert_eq!(
        (f.net_halalas, f.vat_halalas, f.total_halalas),
        (3020, 453, 3473)
    );
    p.tax.mode = TaxMode::NotCharged;
    p.tax.vat_bps = 0;
    assert_eq!(
        calculate(&p, RuntimeMode::Sandbox, 7500, 600, NOW)
            .unwrap()
            .vat_halalas,
        0
    );
}
#[test]
fn minimum_cap_discount_and_rounding() {
    let mut p = policy();
    let f = calculate(&p, RuntimeMode::Sandbox, 0, 0, NOW).unwrap();
    assert_eq!(f.nominal_halalas, 1000);
    assert_eq!(f.minimum_top_up_halalas, 500);
    let f = calculate(&p, RuntimeMode::Sandbox, 100_000, 3600, NOW).unwrap();
    assert_eq!(f.nominal_halalas, 5000);
    assert!(f.cap_reduction_halalas > 0);
    p.base_halalas = 0;
    p.per_km_halalas = 1;
    p.per_minute_halalas = 1;
    p.booking_halalas = 0;
    p.fixed_discount_halalas = 0;
    p.multiplier_bps = 10000;
    p.min_halalas = 0;
    let f = calculate(&p, RuntimeMode::Sandbox, 500, 30, NOW).unwrap();
    assert_eq!(
        (f.distance_halalas, f.time_halalas, f.total_halalas),
        (1, 1, 2)
    );
    assert!(calculate(&p, RuntimeMode::Sandbox, MAX_METERS + 1, 0, NOW).is_err());
}
#[test]
fn mode_graph_validity_and_toll_guard() {
    let mut p = policy();
    assert!(matches!(
        p.validate(RuntimeMode::Production),
        Err(FareError::ApprovalRequired)
    ));
    p.source = PolicySource::OperatorAttested;
    assert!(p.validate(RuntimeMode::Production).is_ok());
    p.tax.vat_bps = 500;
    assert!(p.validate(RuntimeMode::Sandbox).is_err());
    let t = trip();
    let mut e = evidence(&t);
    e.graph_sha256 = "b".repeat(64);
    assert!(matches!(
        issue(&t, request(), policy(), e, RuntimeMode::Sandbox, NOW),
        Err(FareError::Conflict)
    ));
    let mut e = evidence(&t);
    e.uses_toll_road = true;
    assert!(matches!(
        issue(&t, request(), policy(), e, RuntimeMode::Sandbox, NOW),
        Err(FareError::Conflict)
    ));
    assert!(matches!(
        issue(
            &t,
            request(),
            policy(),
            evidence(&t),
            RuntimeMode::Sandbox,
            NOW + EVIDENCE_TTL_MS + 1
        ),
        Err(FareError::Expired)
    ));
}
#[test]
fn meter_is_estimate_not_upfront_or_predicted_waiting() {
    let t = trip();
    let mut p = policy();
    p.kind = FareKind::MeterEstimate;
    assert!(p.validate(RuntimeMode::Sandbox).is_err());
    p.multiplier_bps = 10000;
    p.max_multiplier_bps = 10000;
    p.booking_halalas = 0;
    p.fixed_discount_halalas = 0;
    p.platform_share_bps = 0;
    let q = issue(&t, request(), p, evidence(&t), RuntimeMode::Sandbox, NOW).unwrap();
    assert_eq!(q.breakdown.time_halalas, 0);
    assert!(!q.binding_upfront);
    assert!(matches!(
        accept(
            &t,
            AcceptRequest {
                quote_id: id(20),
                expected_revision: 1
            },
            q,
            RuntimeMode::Sandbox,
            NOW
        ),
        Err(FareError::MeterEstimateOnly)
    ));
}
#[test]
fn upfront_quote_expiry_and_immutable_completed_fare() {
    let mut t = trip();
    let q = issue(
        &t,
        request(),
        policy(),
        evidence(&t),
        RuntimeMode::Sandbox,
        NOW,
    )
    .unwrap();
    let a = AcceptRequest {
        quote_id: id(20),
        expected_revision: 1,
    };
    assert!(matches!(
        accept(&t, a, q.clone(), RuntimeMode::Sandbox, q.expires_at_ms),
        Err(FareError::Expired)
    ));
    let accepted = accept(&t, a, q.clone(), RuntimeMode::Sandbox, NOW + 100).unwrap();
    assert!(finalize(
        &t,
        FinalizeRequest {
            expected_revision: 1
        },
        &accepted,
        NOW + 200
    )
    .is_err());
    let assignment = Assignment {
        session_id: id(30),
        session_revision: 1,
        fleet_id: id(31),
        driver_id: id(32),
        vehicle_id: id(33),
    };
    let actions = [
        Action::Assign {
            session_id: id(30),
            expected_session_revision: 1,
            max_pickup_distance_m: 1000.,
        },
        Action::Accept,
        Action::Arrive,
        Action::Start,
        Action::Complete,
    ];
    for (i, action) in actions.into_iter().enumerate() {
        let req = Command {
            command_id: id(100 + i as u128),
            expected_revision: t.revision,
            transition: action,
        };
        t = t
            .transition(
                &req,
                NOW + 1000 + i as i64 * 1000,
                (i == 0).then_some(assignment),
            )
            .unwrap();
    }
    assert_eq!(t.state, TripState::Completed);
    let f = finalize(
        &t,
        FinalizeRequest {
            expected_revision: t.revision,
        },
        &accepted,
        NOW + 700_000,
    )
    .unwrap();
    assert_eq!(f.breakdown, q.breakdown);
    assert_eq!(f.currency, "SAR");
}
#[test]
fn ten_thousand_deterministic_integer_reconciliations() {
    let mut total = 0_u64;
    for n in 1..=10_000 {
        let mut p = policy();
        p.tax.mode = if n % 2 == 0 {
            TaxMode::Inclusive
        } else {
            TaxMode::Exclusive
        };
        let a = calculate(&p, RuntimeMode::Sandbox, n * 137, n * 3, NOW).unwrap();
        let b = calculate(&p, RuntimeMode::Sandbox, n * 137, n * 3, NOW).unwrap();
        assert_eq!(a, b);
        assert_eq!(a.net_halalas + a.vat_halalas, a.total_halalas);
        assert_eq!(
            a.indicative_platform_halalas + a.indicative_supplier_halalas,
            a.net_halalas
        );
        assert_eq!(
            a.base_halalas
                + a.distance_halalas
                + a.time_halalas
                + a.multiplier_adjustment_halalas
                + a.booking_halalas
                + a.minimum_top_up_halalas
                - a.applied_discount_halalas
                - a.cap_reduction_halalas,
            a.nominal_halalas
        );
        total += a.total_halalas;
    }
    assert!(total > 0);
}
