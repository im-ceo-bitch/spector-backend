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
        terms: None,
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
        snaps: None,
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

fn extended(mut p: Tariff) -> Tariff {
    p.multiplier_bps = 10_000;
    p.max_multiplier_bps = 10_000;
    p.terms = Some(FareTerms {
        schema_version: 2,
        currency: "SAR".into(),
        scope: FareScope::Local {
            area: FareZone {
                lon_e6: 46_675_000,
                lat_e6: 24_700_000,
                radius_m: 5000,
            },
        },
        price_model: PriceModel::DistanceTime,
        max_route_m: 100_000,
        max_route_seconds: 3600,
        max_snap_m: 30,
        rider_ceiling_halalas: 6000,
        fees: vec![FeeLine {
            code: "booking".into(),
            amount_halalas: p.booking_halalas,
            approval_ref: "fee-policy".into(),
        }],
        adjustment: None,
        waiting_grace_seconds: 60,
        waiting_per_minute_halalas: 120,
        cancellation_grace_seconds: 60,
        cancellation_nominal_halalas: 350,
        adapters: vec![
            Adapter {
                id: "cash-1".into(),
                kind: AdapterKind::Cash,
                approval_ref: "cash-fixture".into(),
            },
            Adapter {
                id: "psp-1".into(),
                kind: AdapterKind::Psp,
                approval_ref: "psp-fixture".into(),
            },
        ],
    });
    p
}
fn v2_evidence(t: &Trip) -> Evidence {
    let mut e = evidence(t);
    e.snaps = Some(RouteSnaps {
        origin: e.origin,
        destination: e.destination,
    });
    e
}
fn accepted_v2(p: Tariff) -> (Trip, Acceptance) {
    let t = trip();
    let q = issue(&t, request(), p, v2_evidence(&t), RuntimeMode::Sandbox, NOW).unwrap();
    let a = accept(
        &t,
        AcceptRequest {
            quote_id: id(20),
            expected_revision: 1,
        },
        q,
        RuntimeMode::Sandbox,
        NOW + 1,
    )
    .unwrap();
    (t, a)
}
fn transitioned(mut t: Trip, last: Action) -> (Trip, Vec<spector_trip::JournalEntry>) {
    let assignment = Assignment {
        session_id: id(30),
        session_revision: 1,
        fleet_id: id(31),
        driver_id: id(32),
        vehicle_id: id(33),
    };
    let mut entries = Vec::new();
    let mut actions = vec![
        (
            Action::Assign {
                session_id: id(30),
                expected_session_revision: 1,
                max_pickup_distance_m: 1000.,
            },
            1000,
        ),
        (Action::Accept, 2000),
        (Action::Arrive, 3000),
    ];
    if matches!(last, Action::Complete | Action::Abort { .. }) {
        actions.push((Action::Start, 123_000));
    }
    actions.push((last, 183_000));
    for (i, (action, ms)) in actions.into_iter().enumerate() {
        let cmd = Command {
            command_id: id(100 + i as u128),
            expected_revision: t.revision,
            transition: action,
        };
        t = t
            .transition(&cmd, NOW + ms, (i == 0).then_some(assignment))
            .unwrap();
        entries.push(spector_trip::JournalEntry {
            revision: t.revision,
            occurred_at_ms: t.updated_at_ms,
            command: Some(cmd),
            result: t.clone(),
        });
    }
    entries.reverse();
    (t, entries)
}
fn statement_req(t: &Trip, meter: Option<MeterReceipt>) -> StatementRequest {
    StatementRequest {
        expected_revision: t.revision,
        quote_id: id(20),
        meter,
    }
}
#[test]
fn v2_fixed_directed_corridor_snap_terms_and_price() {
    let mut p = extended(policy());
    p.base_halalas = 2500;
    p.per_km_halalas = 0;
    p.per_minute_halalas = 0;
    p.fixed_discount_halalas = 0;
    p.terms.as_mut().unwrap().price_model = PriceModel::Fixed;
    p.terms.as_mut().unwrap().scope = FareScope::Airport {
        airport_iata: "RUH".into(),
        pickup: FareZone {
            lon_e6: 46_670_000,
            lat_e6: 24_700_000,
            radius_m: 100,
        },
        dropoff: FareZone {
            lon_e6: 46_680_000,
            lat_e6: 24_700_000,
            radius_m: 100,
        },
    };
    let t = trip();
    let q = issue(
        &t,
        request(),
        p.clone(),
        v2_evidence(&t),
        RuntimeMode::Sandbox,
        NOW,
    )
    .unwrap();
    assert_eq!(q.schema_version, 2);
    assert_eq!(q.breakdown.total_halalas, 2600);
    assert_eq!(q.breakdown.distance_halalas + q.breakdown.time_halalas, 0);
    let mut e = v2_evidence(&t);
    e.snaps.as_mut().unwrap().origin.lon += 0.0005;
    assert!(issue(&t, request(), p.clone(), e, RuntimeMode::Sandbox, NOW).is_err());
    let mut reversed = t.clone();
    std::mem::swap(&mut reversed.request.pickup, &mut reversed.request.dropoff);
    assert!(issue(
        &reversed,
        request(),
        p.clone(),
        v2_evidence(&reversed),
        RuntimeMode::Sandbox,
        NOW
    )
    .is_err());
    p.multiplier_bps = 11000;
    p.max_multiplier_bps = 11000;
    assert!(p.validate(RuntimeMode::Sandbox).is_err());
}
#[test]
fn v2_policy_amount_currency_caps_mode_and_counterfactual() {
    let mut p = extended(policy());
    let t = trip();
    p.terms.as_mut().unwrap().currency = "USD".into();
    assert!(p.validate(RuntimeMode::Sandbox).is_err());
    p.terms.as_mut().unwrap().currency = "SAR".into();
    p.terms.as_mut().unwrap().rider_ceiling_halalas = 4999;
    assert!(p.validate(RuntimeMode::Sandbox).is_err());
    p.terms.as_mut().unwrap().rider_ceiling_halalas = 6000;
    p.terms.as_mut().unwrap().fees[0].amount_halalas += 1;
    assert!(p.validate(RuntimeMode::Sandbox).is_err());
    p.terms.as_mut().unwrap().fees[0].amount_halalas -= 1;
    p.multiplier_bps = 12000;
    p.max_multiplier_bps = 12000;
    assert!(p.validate(RuntimeMode::Sandbox).is_err());
    p.terms.as_mut().unwrap().adjustment = Some(AdjustmentAuthorization {
        reason_code: "approved-fixed-factor".into(),
        approval_ref: "fixture".into(),
    });
    let q = issue(
        &t,
        request(),
        p.clone(),
        v2_evidence(&t),
        RuntimeMode::Sandbox,
        NOW,
    )
    .unwrap();
    let s = price_scenario(&q, RuntimeMode::Sandbox, NOW).unwrap();
    assert_eq!(s.difference_total_halalas, 520);
    assert!(!s.binding && !s.automatic_demand_adjustment);
    p.source = PolicySource::OperatorAttested;
    assert!(p.validate(RuntimeMode::Sandbox).is_err());
    assert!(p.validate(RuntimeMode::Production).is_ok());
    p.tax.mode = TaxMode::Exclusive;
    p.terms.as_mut().unwrap().rider_ceiling_halalas = 5749;
    assert!(p.validate(RuntimeMode::Production).is_err());
}
#[test]
fn v2_waiting_disclosure_without_repricing_and_cancellation_proof() {
    let (t, a) = accepted_v2(extended(policy()));
    let (completed, journal) = transitioned(t.clone(), Action::Complete);
    let s = statement(
        &completed,
        statement_req(&completed, None),
        &a.quote,
        Some(&a),
        &journal,
        RuntimeMode::Sandbox,
        NOW + 700_000,
    )
    .unwrap();
    assert_eq!(s.expected_gross(), Some(a.quote.breakdown.total_halalas));
    let w = s.waiting.unwrap();
    assert_eq!(
        (
            w.observed_seconds,
            w.beyond_grace_seconds,
            w.indicative_halalas
        ),
        (120, 60, 120)
    );
    let (cancelled, journal) = transitioned(
        t.clone(),
        Action::Cancel {
            reason: spector_trip::CancellationReason::RiderCancelled,
        },
    );
    let s = statement(
        &cancelled,
        statement_req(&cancelled, None),
        &a.quote,
        Some(&a),
        &journal,
        RuntimeMode::Sandbox,
        NOW + 700_000,
    )
    .unwrap();
    assert_eq!(s.basis, StatementBasis::CancellationFee);
    assert_eq!(s.expected_gross(), Some(350));
    let no_proof = statement(
        &cancelled,
        statement_req(&cancelled, None),
        &a.quote,
        Some(&a),
        &[],
        RuntimeMode::Sandbox,
        NOW + 700_000,
    )
    .unwrap();
    assert_eq!(no_proof.expected_gross(), Some(0));
    assert!(no_proof.waiting.is_none());
    let unaccepted = statement(
        &cancelled,
        statement_req(&cancelled, None),
        &a.quote,
        None,
        &journal,
        RuntimeMode::Sandbox,
        NOW + 700_000,
    )
    .unwrap();
    assert_eq!(unaccepted.expected_gross(), Some(0));
    let (other, journal) = transitioned(
        t,
        Action::Cancel {
            reason: spector_trip::CancellationReason::DriverUnavailable,
        },
    );
    assert_eq!(
        statement(
            &other,
            statement_req(&other, None),
            &a.quote,
            Some(&a),
            &journal,
            RuntimeMode::Sandbox,
            NOW + 700_000
        )
        .unwrap()
        .expected_gross(),
        Some(0)
    );
}
#[test]
fn v2_meter_receipt_not_payment_and_cap_review() {
    let mut p = extended(policy());
    p.kind = FareKind::MeterEstimate;
    p.booking_halalas = 0;
    p.fixed_discount_halalas = 0;
    p.platform_share_bps = 0;
    let terms = p.terms.as_mut().unwrap();
    terms.fees.clear();
    terms.cancellation_nominal_halalas = 0;
    terms.waiting_per_minute_halalas = p.per_minute_halalas;
    terms.adapters.push(Adapter {
        id: "meter-1".into(),
        kind: AdapterKind::Meter,
        approval_ref: "fixture".into(),
    });
    let t = trip();
    let q = issue(&t, request(), p, v2_evidence(&t), RuntimeMode::Sandbox, NOW).unwrap();
    assert!(!q.binding_upfront);
    assert_eq!(q.breakdown.time_halalas, 0);
    let (completed, journal) = transitioned(t, Action::Complete);
    let m = MeterReceipt {
        adapter_id: "meter-1".into(),
        external_ref: "meter-reading-1".into(),
        currency: CURRENCY.into(),
        source: PolicySource::Synthetic,
        total_halalas: 3100,
        observed_at_ms: completed.updated_at_ms,
        distance_m: Some(9000),
        waiting_seconds: Some(100),
    };
    let s = statement(
        &completed,
        statement_req(&completed, Some(m.clone())),
        &q,
        None,
        &journal,
        RuntimeMode::Sandbox,
        NOW + 700_000,
    )
    .unwrap();
    assert_eq!(s.basis, StatementBasis::ExternalMeter);
    assert!(s.charge.is_none());
    assert_eq!(s.expected_gross(), Some(3100));
    assert_eq!(
        reconcile(s, vec![]).unwrap().status,
        ReconciliationStatus::Unpaid
    );
    let mut over = m.clone();
    over.total_halalas = 6001;
    let s = statement(
        &completed,
        statement_req(&completed, Some(over)),
        &q,
        None,
        &journal,
        RuntimeMode::Sandbox,
        NOW + 700_000,
    )
    .unwrap();
    assert_eq!(s.basis, StatementBasis::MeterCeilingReview);
    assert_eq!(s.expected_gross(), None);
    assert_eq!(
        reconcile(s, vec![]).unwrap().status,
        ReconciliationStatus::ReviewRequired
    );
    let mut bad = m;
    bad.adapter_id = "unknown".into();
    assert!(statement(
        &completed,
        statement_req(&completed, Some(bad)),
        &q,
        None,
        &journal,
        RuntimeMode::Sandbox,
        NOW + 700_000
    )
    .is_err());
}
#[test]
fn v2_settlement_partial_duplicate_refund_and_aborted_review() {
    let (t, a) = accepted_v2(extended(policy()));
    let (completed, journal) = transitioned(t.clone(), Action::Complete);
    let now = NOW + 700_000;
    let s = statement(
        &completed,
        statement_req(&completed, None),
        &a.quote,
        Some(&a),
        &journal,
        RuntimeMode::Sandbox,
        now,
    )
    .unwrap();
    let expected = s.expected_gross().unwrap();
    let r = SettlementRequest {
        event_id: id(201),
        adapter_id: "psp-1".into(),
        adapter_kind: AdapterKind::Psp,
        external_ref: "receipt-1".into(),
        currency: CURRENCY.into(),
        source: PolicySource::Synthetic,
        amount_halalas: expected / 2,
        observed_at_ms: NOW + 600_000,
        action: SettlementAction::Received,
    };
    let one = record_settlement(
        &s,
        &a.quote.tariff,
        r.clone(),
        &[],
        RuntimeMode::Sandbox,
        now,
    )
    .unwrap();
    assert_eq!(
        reconcile(s.clone(), vec![one.clone()]).unwrap().status,
        ReconciliationStatus::Partial
    );
    assert!(record_settlement(
        &s,
        &a.quote.tariff,
        r.clone(),
        std::slice::from_ref(&one),
        RuntimeMode::Sandbox,
        now
    )
    .is_err());
    let mut two = r.clone();
    two.event_id = id(202);
    two.external_ref = "receipt-2".into();
    two.amount_halalas = expected - one.request.amount_halalas + 100;
    let two = record_settlement(
        &s,
        &a.quote.tariff,
        two,
        std::slice::from_ref(&one),
        RuntimeMode::Sandbox,
        now,
    )
    .unwrap();
    let history = vec![one, two];
    assert_eq!(
        reconcile(s.clone(), history.clone()).unwrap().status,
        ReconciliationStatus::Overpaid
    );
    let mut refund = r.clone();
    refund.event_id = id(203);
    refund.external_ref = "refund-1".into();
    refund.action = SettlementAction::Refunded {
        original_event_id: id(202),
    };
    refund.amount_halalas = 100;
    let e = record_settlement(
        &s,
        &a.quote.tariff,
        refund.clone(),
        &history,
        RuntimeMode::Sandbox,
        now,
    )
    .unwrap();
    let mut all = history;
    all.push(e);
    assert_eq!(
        reconcile(s.clone(), all.clone()).unwrap().status,
        ReconciliationStatus::Matched
    );
    refund.event_id = id(204);
    refund.external_ref = "refund-2".into();
    refund.amount_halalas = expected;
    assert!(
        record_settlement(&s, &a.quote.tariff, refund, &all, RuntimeMode::Sandbox, now).is_err()
    );
    let mut bad = r;
    bad.adapter_id = "unknown".into();
    bad.event_id = id(205);
    bad.external_ref = "fake".into();
    assert!(record_settlement(&s, &a.quote.tariff, bad, &all, RuntimeMode::Sandbox, now).is_err());
    let (aborted, journal) = transitioned(
        t,
        Action::Abort {
            reason: spector_trip::CancellationReason::SafetyConcern,
        },
    );
    let aborted = statement(
        &aborted,
        statement_req(&aborted, None),
        &a.quote,
        Some(&a),
        &journal,
        RuntimeMode::Sandbox,
        now,
    )
    .unwrap();
    assert_eq!(aborted.expected_gross(), None);
}
#[test]
fn v2_legacy_evidence_and_gross_ceiling_properties() {
    let legacy = policy();
    let q = issue(
        &trip(),
        request(),
        legacy.clone(),
        evidence(&trip()),
        RuntimeMode::Sandbox,
        NOW,
    )
    .unwrap();
    assert_eq!(q.schema_version, 1);
    assert!(q.tariff.terms.is_none() && q.evidence.snaps.is_none());
    let mut p = extended(legacy);
    for i in 1..=10000 {
        p.tax.mode = if i % 2 == 0 {
            TaxMode::Inclusive
        } else {
            TaxMode::Exclusive
        };
        let a = calculate(&p, RuntimeMode::Sandbox, i * 7, i * 3, NOW).unwrap();
        assert_eq!(a.net_halalas + a.vat_halalas, a.total_halalas);
        assert!(a.total_halalas <= p.terms.as_ref().unwrap().rider_ceiling_halalas);
    }
}
