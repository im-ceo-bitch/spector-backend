//! Synthetic end-to-end Rust domain tests. No server, payments or live dispatch.
use super::*;
use spector_core::{RuntimeMode, TenantId};
use spector_eta::{EstimateBasis, EstimateContext, PickupBatch, PickupBatchRequest, PickupQuote};
use spector_fleet::{
    project_channel, AvailabilityReason, AvailabilityView, CandidateInput, ChannelAction,
    ChannelEvent, ChannelSource, OpenSession, ProviderKind, ServiceClass, Session,
};
use spector_telemetry::Coordinate;
use spector_traffic::{SnapshotMeta, SnapshotStatus};
use spector_trip::{
    rescue::{Fix, Road, Scope},
    Assignment, NewTrip, OperatorResolution, RecoveryCommand, Trip, TripControl, TripState,
};
use uuid::Uuid;

const NOW: i64 = 1_800_000_000_000;
fn id(n: u128) -> Uuid {
    Uuid::from_u128(n)
}
fn stamp() -> Stamp {
    Stamp {
        tenant: TenantId::new(id(1)).unwrap(),
        mode: RuntimeMode::Sandbox,
        snapshot_id: id(2),
        graph: [0xaa; 32],
        at_ms: NOW,
    }
}
fn assignment(n: u128) -> Assignment {
    Assignment {
        session_id: id(1000 + n),
        session_revision: 1,
        fleet_id: id(40),
        driver_id: id(2000 + n),
        vehicle_id: id(3000 + n),
    }
}
fn point(n: u128) -> Coordinate {
    Coordinate {
        lon: 46.67 + n as f64 * 0.0001,
        lat: 24.7,
    }
}
fn car(n: u128) -> Supply {
    let a = assignment(n);
    let identity = OpenSession {
        id: a.session_id,
        fleet_id: a.fleet_id,
        driver_id: a.driver_id,
        vehicle_id: a.vehicle_id,
    };
    let session = Session::new(identity, NOW - 60_000).unwrap();
    let event = ChannelEvent {
        schema_version: 1,
        event_id: id(n + 5000),
        expected_revision: 0,
        source: ChannelSource::Synthetic,
        source_id: "operator".into(),
        observed_at_ms: NOW - 1_000,
        action: ChannelAction::Available,
    };
    let channel = project_channel(None, identity, &event, NOW, true, RuntimeMode::Sandbox).unwrap();
    let availability = AvailabilityView {
        schema_version: 1,
        evaluated_at_ms: NOW,
        identity,
        session_revision: 1,
        session_lease_until_ms: session.lease_until_ms,
        reason: AvailabilityReason::Available,
        eligible_for_digital: true,
        external: Some(channel),
        digital_trip_id: None,
        airport_ticket_id: None,
    };
    Supply {
        stamp: stamp(),
        fleet: CandidateInput {
            session,
            provider_kind: ProviderKind::Owned,
            service_class: ServiceClass::Comfort,
            passenger_seats: 4,
            wheelchair_accessible: false,
            coordinate: point(n),
            recorded_at_ms: NOW - 1_000,
            received_at_ms: NOW - 500,
            accuracy_m: 6.,
        },
        availability,
    }
}
fn row(n: u128, incumbent_eta: Option<u32>, edges: &[(u128, u64)]) -> Row {
    let mut trip = Trip::new(
        NewTrip {
            id: id(100 + n),
            external_ref: format!("test-{n}"),
            pickup: point(0),
            dropoff: point(80),
            service_class: ServiceClass::Comfort,
            passenger_count: 2,
            wheelchair_accessible: false,
        },
        NOW - 180_000,
    )
    .unwrap();
    let mut offered_drivers = vec![];
    let pickup = incumbent_eta.map(|eta_s| {
        let a = assignment(500 + n);
        trip.assignment = Some(a);
        trip.state = TripState::Accepted;
        trip.revision = 3;
        trip.updated_at_ms = NOW - 140_000;
        offered_drivers.push(a.driver_id);
        let scope = Scope {
            tenant: stamp().tenant,
            trip_id: trip.request.id,
            revision: trip.revision,
            assignment: a,
            graph: stamp().graph,
        };
        let fixes = (0..=4)
            .map(|i| Fix {
                scope,
                at_ms: NOW - 120_000 + i * 30_000,
                accuracy_m: 5,
                remaining_m: 2200,
                eta_s,
                road: Road::Clear,
                reliable_match: true,
            })
            .collect();
        let original = FareLock {
            quote_id: id(7000 + n),
            total_halalas: 3375,
        };
        Pickup {
            fixes,
            original,
            transferable: Some(original),
        }
    });
    let control = TripControl {
        policy_version: 1,
        trip_revision: trip.revision,
        assignment_attempts: offered_drivers.len() as i64,
        request_deadline_ms: NOW + 720_000,
        due_at_ms: Some(if pickup.is_some() {
            NOW + 1_060_000
        } else {
            NOW + 720_000
        }),
        review_reason: None,
        review_since_ms: None,
    };
    let graph = "a".repeat(64);
    let request = DispatchRequest {
        dispatch_id: id(n + 8000),
        expected_revision: trip.revision,
        graph_sha256: graph.clone(),
        radius_m: 3000,
        candidate_limit: 12,
        max_pickup_seconds: 900,
        avoid_tolls: false,
    };
    // Make an explicit no-route observation for all other cars in the census.
    let mut edges = edges.to_vec();
    for j in 1..=3 {
        if !edges.iter().any(|(i, _)| *i == j) {
            edges.push((j, 0));
        }
    }
    let route_request = PickupBatchRequest {
        graph_sha256: graph.clone(),
        origins: edges.iter().map(|(j, _)| point(*j)).collect(),
        pickup: trip.request.pickup,
        destination: trip.request.dropoff,
        avoid_tolls: false,
    };
    let context = EstimateContext {
        schema_version: spector_eta::SCHEMA,
        policy: spector_eta::POLICY,
        graph_sha256: graph.clone(),
        evaluated_at_ms: NOW,
        snapshot_status: SnapshotStatus::Fresh,
        traffic_snapshot: Some(SnapshotMeta {
            schema_version: spector_traffic::SCHEMA,
            policy: spector_traffic::POLICY.into(),
            graph_sha256: graph,
            window_start_ms: NOW - 1000 - spector_traffic::WINDOW_MS,
            as_of_ms: NOW - 1000,
            expires_at_ms: NOW - 1000 + spector_traffic::TTL_MS,
            input_records: 50,
            eligible_pairs: 20,
            observed_edges: 2,
            graph_edges: 100,
        }),
    };
    let quotes = edges
        .iter()
        .map(|(_, s)| {
            (*s != 0).then_some(PickupQuote {
                pickup_seconds: *s,
                pickup_distance_m: *s as f64 * 4.,
                passenger_seconds: 300,
                passenger_distance_m: 1100.,
                pickup_basis: EstimateBasis::Mixed,
                passenger_basis: EstimateBasis::StaticBaseline,
            })
        })
        .collect();
    Row {
        stamp: stamp(),
        trip,
        control,
        request,
        enqueued_at_ms: NOW - 170_000,
        sessions: edges
            .iter()
            .map(|(j, _)| assignment(*j).session_id)
            .collect(),
        route_request,
        routes: PickupBatch { context, quotes },
        offered_drivers,
        pickup,
    }
}
fn batch(rows: Vec<Row>) -> Snapshot {
    Snapshot {
        stamp: stamp(),
        supply: vec![car(1), car(2), car(3)],
        rows,
        complete: true,
    }
}
fn one() -> Snapshot {
    batch(vec![row(1, Some(420), &[(1, 120)])])
}
fn choice(s: &Snapshot) -> Decision {
    evaluate(s, NOW).unwrap().pickups[0].decision
}
fn approvals(r: &BatchReview) -> Vec<Attestation> {
    r.pickups
        .iter()
        .filter_map(|p| {
            let Decision::Review { alternative, .. } = p.decision else {
                return None;
            };
            let n = p.trip_id.as_u128();
            Some(Attestation {
                stamp: r.stamp,
                reviewed_at_ms: r.reviewed_at_ms,
                trip_id: p.trip_id,
                expected_backup: alternative.vehicle,
                expected_fare: p.original,
                next_offer_id: id(n + 20_000),
                operator: RecoveryCommand {
                    command_id: id(n + 30_000),
                    expected_revision: p.revision,
                    resolution: OperatorResolution::Reassign,
                    expected_session_id: Some(p.incumbent.session_id),
                    passenger_not_onboard: true,
                    evidence_ref: "test-case".into(),
                },
            })
        })
        .collect()
}

#[test]
fn ordinary_rider_keeps_their_only_car_even_when_other_pickup_is_late() {
    let s = batch(vec![
        row(1, Some(420), &[(1, 120), (2, 150)]),
        row(2, None, &[(1, 90)]),
    ]);
    let r = evaluate(&s, NOW).unwrap();
    let w = &r.waiting[0];
    assert_eq!(w.baseline, w.protected);
    assert_eq!(w.protected.unwrap().vehicle, assignment(1));
    assert_eq!(
        r.pickups[0].decision,
        Decision::Review {
            alternative: Match {
                vehicle: assignment(2),
                pickup_s: 150
            },
            net_gain_s: 210
        }
    );
    println!(
        "synthetic: protected pickup 90 -> 90 s; delayed 420 -> 150+60 s; projected saving {} s",
        r.total_net_gain_s
    );
}

#[test]
fn a_one_second_penalty_blocks_the_rescue() {
    let s = batch(vec![
        row(1, Some(700), &[(1, 90)]),
        row(2, None, &[(1, 50), (2, 51)]),
    ]);
    assert_eq!(choice(&s), Decision::Keep(Keep::Contended))
}

#[test]
fn equal_queue_eta_permits_batch_rematch() {
    let mut s = batch(vec![
        row(1, Some(420), &[]),
        row(2, None, &[(2, 50), (1, 50)]),
    ]);
    let chosen = evaluate(&s, NOW).unwrap().waiting[0]
        .baseline
        .unwrap()
        .vehicle;
    s.rows[0] = row(1, Some(420), &[(chosen.vehicle_id.as_u128() - 3000, 60)]);
    let r = evaluate(&s, NOW).unwrap();
    assert_eq!(r.total_net_gain_s, 300);
    assert_ne!(r.waiting[0].protected.unwrap().vehicle, chosen);
    assert_eq!(r.waiting[0].protected.unwrap().pickup_s, 50);
}

#[test]
fn contested_backup_follows_larger_saving_not_nearest_distance() {
    let mut s = batch(vec![
        row(1, Some(240), &[(1, 60)]),
        row(2, Some(750), &[(1, 90)]),
    ]);
    let r = evaluate(&s, NOW).unwrap();
    assert_eq!(r.total_net_gain_s, 600);
    assert_eq!(r.pickups[0].decision, Decision::Keep(Keep::Contended));
    s.rows.reverse();
    s.supply.reverse();
    assert_eq!(r, evaluate(&s, NOW).unwrap());
}

#[test]
fn road_times_stay_bound_to_sessions_after_geodesic_sort() {
    let mut s = batch(vec![row(1, Some(420), &[(3, 80), (1, 175), (2, 120)])]);
    let r = evaluate(&s, NOW).unwrap();
    assert_eq!(r.total_net_gain_s, 280);
    let row = &mut s.rows[0];
    row.sessions.reverse();
    row.route_request.origins.reverse();
    row.routes.quotes.reverse();
    assert_eq!(r, evaluate(&s, NOW).unwrap());
    s.rows[0].sessions.swap(0, 1);
    assert!(evaluate(&s, NOW).is_err());
}

#[test]
fn no_return_to_previously_offered_driver() {
    let mut s = batch(vec![row(1, Some(420), &[(1, 80), (2, 150)])]);
    s.rows[0].offered_drivers.insert(0, assignment(1).driver_id);
    s.rows[0].control.assignment_attempts = 2;
    assert_eq!(evaluate(&s, NOW).unwrap().total_net_gain_s, 210);
    s.rows[0].offered_drivers.insert(0, assignment(3).driver_id);
    s.rows[0].control.assignment_attempts = 3;
    assert_eq!(choice(&s), Decision::Keep(Keep::RetryBudget));
}

#[test]
fn no_silent_changes_to_the_price_or_the_quote() {
    for i in 0..3 {
        let mut s = one();
        let p = s.rows[0].pickup.as_mut().unwrap();
        match i {
            0 => p.transferable = None,
            1 => p.transferable.as_mut().unwrap().total_halalas += 1,
            _ => p.transferable.as_mut().unwrap().quote_id = id(999),
        }
        assert_eq!(choice(&s), Decision::Keep(Keep::FareNotTransferable));
    }
}
#[test]
fn neither_incompatible_nor_unreachable_supply_is_offered() {
    for i in 0..7 {
        let mut s = one();
        match i {
            0 => s.rows[0].trip.request.wheelchair_accessible = true,
            1 => s.rows[0].trip.request.passenger_count = 5,
            2 => s.supply[0].fleet.service_class = ServiceClass::Economy,
            3 => s.supply[0].fleet.accuracy_m = 26.,
            4 => s.rows[0].routes.quotes[0] = None,
            5 => s.rows[0].request.max_pickup_seconds = 119,
            _ => s.rows[0].request.radius_m = 1,
        }
        assert_eq!(choice(&s), Decision::Keep(Keep::NoEligibleBackup));
    }
}

#[test]
fn preview_revalidates_without_mutating_or_requiring_the_same_millisecond() {
    let s = one();
    let r = evaluate(&s, NOW).unwrap();
    let a = approvals(&r);
    let old = &s.rows[0];
    for elapsed in [0, 1, 1000, PLAN_TTL_MS] {
        let result = preview(&s, &r, &a, NOW + elapsed).unwrap();
        assert_eq!(
            result,
            vec![OfferPreview {
                trip_id: old.trip.request.id,
                previous_revision: 3,
                projected_revision: 5,
                replacement: assignment(1),
                attempts_after: 2,
                original_deadline_ms: old.control.request_deadline_ms,
                fare: old.pickup.as_ref().unwrap().original,
            }]
        );
    }
    assert_eq!(old.trip.state, TripState::Accepted);
    assert_eq!(old.trip.assignment, Some(assignment(501)));
    assert_eq!(old.control.assignment_attempts, 1);
    assert!(preview(&s, &r, &a, NOW - 1).is_err());
    assert!(preview(&s, &r, &a, NOW + PLAN_TTL_MS + 1).is_err());
}

#[test]
fn falling_below_the_minimum_or_losing_a_lease_expires_the_review() {
    let s = batch(vec![row(1, Some(300), &[(1, 120)])]);
    let r = evaluate(&s, NOW).unwrap();
    assert_eq!(r.total_net_gain_s, MIN_GAIN_S);
    assert!(preview(&s, &r, &approvals(&r), NOW + 1).is_err());
    let mut s = one();
    let ext = s.supply[0].availability.external.as_mut().unwrap();
    ext.observed_at_ms = NOW - spector_fleet::SIGNAL_LEASE_MS + 200;
    ext.signal_until_ms = NOW + 200;
    let r = evaluate(&s, NOW).unwrap();
    assert!(preview(&s, &r, &approvals(&r), NOW + 199).is_ok());
    assert!(preview(&s, &r, &approvals(&r), NOW + 200).is_err());
}

#[test]
fn attestation_must_bind_the_actual_order_driver_fare_and_cleared_cabin() {
    let s = one();
    let r = evaluate(&s, NOW).unwrap();
    for i in 0..15 {
        let mut a = approvals(&r);
        let c = &mut a[0];
        match i {
            0 => c.operator.passenger_not_onboard = false,
            1 => c.operator.expected_revision -= 1,
            2 => c.operator.expected_session_id = Some(id(19)),
            3 => c.operator.resolution = OperatorResolution::ConfirmNoShow,
            4 => c.operator.evidence_ref.clear(),
            5 => c.expected_fare.total_halalas += 1,
            6 => c.expected_fare.quote_id = id(99),
            7 => c.expected_backup = assignment(2),
            8 => c.expected_backup.session_revision += 1,
            9 => c.next_offer_id = c.operator.command_id,
            10 => c.next_offer_id = Uuid::nil(),
            11 => c.stamp.snapshot_id = id(88),
            12 => c.reviewed_at_ms -= 1,
            13 => c.trip_id = id(99),
            _ => c.operator.command_id = Uuid::nil(),
        }
        assert!(preview(&s, &r, &a, NOW).is_err(), "case {i}");
    }
}

#[test]
fn tampering_with_the_recommendation_or_protected_queue_fails_closed() {
    let s = batch(vec![
        row(1, Some(420), &[(1, 120)]),
        row(2, None, &[(2, 50)]),
    ]);
    let r = evaluate(&s, NOW).unwrap();
    let a = approvals(&r);
    for i in 0..5 {
        let mut altered = r.clone();
        match i {
            0 => altered.total_net_gain_s += 1,
            1 => altered.waiting.clear(),
            2 => altered.waiting[0].protected = None,
            3 => altered.pickups[0].incumbent = assignment(3),
            _ => altered.pickups[0].revision += 1,
        }
        assert!(preview(&s, &altered, &a, NOW).is_err());
    }
}

#[test]
fn multiple_reviews_are_indivisible_and_commands_are_unique_across_orders() {
    let s = batch(vec![
        row(1, Some(420), &[(1, 120)]),
        row(2, Some(340), &[(2, 95)]),
    ]);
    let r = evaluate(&s, NOW).unwrap();
    let mut a = approvals(&r);
    let offers = preview(&s, &r, &a, NOW).unwrap();
    assert_eq!(offers.len(), 2);
    a.reverse();
    assert_eq!(preview(&s, &r, &a, NOW).unwrap(), offers);
    assert!(preview(&s, &r, &[], NOW).is_err());
    assert!(preview(&s, &r, &a[..1], NOW).is_err());
    for i in 0..4 {
        let mut bad = a.clone();
        match i {
            0 => bad[1].operator.command_id = bad[0].next_offer_id,
            1 => bad[1].trip_id = bad[0].trip_id,
            2 => bad[1].operator.passenger_not_onboard = false,
            _ => bad.push(a[0].clone()),
        }
        assert!(preview(&s, &r, &bad, NOW).is_err());
    }
}

#[test]
fn a_previous_decline_does_not_consume_the_last_queue_slot() {
    let mut q = row(2, None, &[(2, 55)]);
    q.request.candidate_limit = 1;
    q.control.assignment_attempts = 1;
    q.offered_drivers.push(assignment(1).driver_id);
    q.sessions.truncate(1);
    q.route_request.origins.truncate(1);
    q.routes.quotes.truncate(1);
    let mut s = batch(vec![q, row(1, Some(420), &[(2, 70)])]);
    let r = evaluate(&s, NOW).unwrap();
    assert_eq!(r.waiting[0].baseline.unwrap().vehicle, assignment(2));
    assert_eq!(r.pickups[0].decision, Decision::Keep(Keep::Contended));
    // A truncated-before-filter list cannot hide a competing rider.
    s.rows[0].sessions[0] = assignment(1).session_id;
    s.rows[0].route_request.origins[0] = point(1);
    assert!(evaluate(&s, NOW).is_err());
}

#[test]
fn genuine_shortage_preserves_oldest_rider_even_when_rows_are_shuffled() {
    let mut older = row(3, None, &[(1, 50)]);
    older.enqueued_at_ms -= 1;
    let s = batch(vec![
        row(1, Some(800), &[(1, 30)]),
        row(2, None, &[(1, 50)]),
        older,
    ]);
    let r = evaluate(&s, NOW).unwrap();
    assert_eq!(r.waiting[0].trip_id, id(103));
    assert_eq!(r.waiting[0].protected.unwrap().vehicle, assignment(1));
    assert_eq!(r.waiting[1].protected, None);
    assert_eq!(r.total_net_gain_s, 0);
}

#[test]
fn reject_incomplete_duplicate_mixed_or_inconsistent_inputs() {
    for i in 0..16 {
        let mut s = one();
        match i {
            0 => s.complete = false,
            1 => s.rows.clear(),
            2 => s.rows.push(s.rows[0].clone()),
            3 => s.supply.push(s.supply[0].clone()),
            4 => s.supply[0].stamp.tenant = TenantId::new(id(45)).unwrap(),
            5 => s.rows[0].stamp.snapshot_id = id(33),
            6 => s.rows[0].stamp.graph[0] ^= 1,
            7 => s.rows[0].control.trip_revision -= 1,
            8 => s.rows[0].offered_drivers.clear(),
            9 => s.rows[0].trip.state = TripState::Arrived,
            10 => s.rows[0].pickup.as_mut().unwrap().fixes[0].scope.revision -= 1,
            11 => s.rows[0].routes.context.evaluated_at_ms -= 1,
            12 => s.rows[0].route_request.pickup = point(2),
            13 => {
                s.rows[0].routes.quotes.pop();
            }
            14 => s.supply.push(car(501)),
            _ => {
                s.rows = (1..=u128::from(crate::QUEUE_MAX_BATCH) + 1)
                    .map(|n| row(n, None, &[]))
                    .collect()
            }
        }
        assert!(evaluate(&s, NOW).is_err(), "case {i}");
    }
}

#[test]
fn reject_occupied_unknown_unmanaged_or_expired_vehicle() {
    use spector_fleet::{ChannelState, ExternalChannel, ExternalClaim};
    for i in 0..10 {
        let mut s = one();
        let v = &mut s.supply[0].availability;
        match i {
            0 => v.digital_trip_id = Some(id(900)),
            1 => v.airport_ticket_id = Some(id(900)),
            2 => v.external = None,
            3 => v.session_revision += 1,
            4 => v.external.as_mut().unwrap().state = ChannelState::Unknown,
            5 => v.external.as_mut().unwrap().source = ChannelSource::OperatorAttested,
            6 => v.external.as_mut().unwrap().identity.driver_id = id(500),
            7 => {
                v.external.as_mut().unwrap().claim = Some(ExternalClaim {
                    claim_id: id(999),
                    channel: ExternalChannel::StreetHail,
                })
            }
            8 => v.external.as_mut().unwrap().signal_until_ms = NOW,
            _ => v.eligible_for_digital = false,
        }
        assert!(
            matches!(evaluate(&s, NOW), Err(DispatchError::SupplyChanged)),
            "case {i}"
        );
    }
}

#[test]
fn stale_gps_static_costs_and_unsubstantiated_probe_claims_are_not_enough() {
    let mut s = one();
    s.rows[0].routes.quotes[0].as_mut().unwrap().pickup_basis = EstimateBasis::StaticBaseline;
    assert_eq!(choice(&s), Decision::Keep(Keep::UncertainTraffic));
    let mut s = one();
    s.supply[0].fleet.recorded_at_ms = NOW - 15_001;
    assert_eq!(choice(&s), Decision::Keep(Keep::StaleBackup));
    for i in 0..4 {
        let mut s = one();
        let c = &mut s.rows[0].routes.context;
        match i {
            0 => c.traffic_snapshot = None,
            1 => c.traffic_snapshot.as_mut().unwrap().observed_edges = 0,
            2 => c.traffic_snapshot.as_mut().unwrap().expires_at_ms = NOW,
            _ => c.snapshot_status = SnapshotStatus::Expired,
        }
        assert!(evaluate(&s, NOW).is_err(), "case {i}");
    }
}

#[test]
fn do_not_bypass_existing_review_or_equate_congestion_with_driver_stall() {
    for (i, expected) in [
        Advice::ExistingReview,
        Advice::TrafficDelay,
        Advice::CheckTraffic,
        Advice::ChangingApproach,
        Advice::InsufficientHistory,
        Advice::NearPickup,
    ]
    .into_iter()
    .enumerate()
    {
        let mut s = one();
        let r = &mut s.rows[0];
        let f = &mut r.pickup.as_mut().unwrap().fixes;
        match i {
            0 => r.control.due_at_ms = Some(NOW),
            1 => f[1].road = Road::Congested,
            2 => f[2].road = Road::Unknown,
            3 => f[4].eta_s = 900,
            4 => f.clear(),
            _ => f[3].remaining_m = 103,
        }
        assert_eq!(choice(&s), Decision::Keep(Keep::Supervision(expected)));
    }
}

#[test]
fn no_reset_of_deadline_or_inflation_of_estimated_savings() {
    for offset in [-1, 0, 59_999, 60_000] {
        let mut s = one();
        s.rows[0].control.request_deadline_ms = NOW + offset;
        assert_eq!(choice(&s), Decision::Keep(Keep::RetryBudget));
    }
    let s = batch(vec![row(1, Some(1801), &[(1, 50)])]);
    assert_eq!(choice(&s), Decision::Keep(Keep::OutsideEtaHorizon));
    let s = batch(vec![row(1, Some(299), &[(1, 120)])]);
    assert_eq!(choice(&s), Decision::Keep(Keep::InsufficientGain));
}

#[test]
fn economic_threshold_is_a_ceiling_in_percentage_points_not_a_revenue_claim() {
    assert!(break_even_uplift_bp(0, 0).is_err());
    for (margin, cost, bp) in [
        (500, 0, Some(0)),
        (500, 25, Some(500)),
        (3, 1, Some(3334)),
        (1, 2, None),
        (u64::MAX, u64::MAX, Some(10000)),
        (1, u64::MAX, None),
    ] {
        assert_eq!(break_even_uplift_bp(margin, cost).unwrap(), bp);
    }
}

#[test]
fn waiting_results_are_identical_to_the_existing_queue_on_every_three_by_three_mask() {
    // The extra accepted row sees all cars, including columns invisible to
    // normal dispatch. Test every combination of reachable waiting edges.
    for mask in 0..512 {
        let mut rows = vec![row(8, Some(420), &[(1, 40), (2, 50), (3, 60)])];
        for i in 0..3 {
            let edges = (0..3)
                .filter(|j| mask & (1 << (3 * i + j)) != 0)
                .map(|j| (j + 1, if i == j { 45 } else { 60 }))
                .collect::<Vec<_>>();
            let mut q = row(i + 1, None, &edges);
            q.enqueued_at_ms -= i as i64;
            rows.push(q);
        }
        let s = batch(rows);
        let review = evaluate(&s, NOW).unwrap();
        let checked = s.check(NOW).unwrap();
        let plans = checked
            .ordered
            .into_iter()
            .filter_map(|(r, p)| r.pickup.is_none().then_some(p))
            .collect::<Vec<_>>();
        let (ordinary, _) = crate::evaluate_batch(id(500), &plans).unwrap();
        assert_eq!(review.waiting.len(), plans.len());
        for (w, p) in review.waiting.iter().zip(plans) {
            assert_eq!(w.trip_id, p.trip_id);
            let expected = ordinary
                .matched
                .iter()
                .find(|x| x.trip_id == w.trip_id)
                .map(|x| (x.vehicle_id, x.pickup_seconds));
            assert_eq!(
                w.baseline
                    .map(|x| (x.vehicle.vehicle_id, u64::from(x.pickup_s))),
                expected,
                "mask={mask}"
            );
        }
    }
}

#[test]
fn closed_cohort_without_supply_does_not_create_a_phantom_replacement() {
    let mut s = batch(vec![row(1, Some(420), &[]), row(2, None, &[])]);
    s.supply.clear();
    for r in &mut s.rows {
        r.sessions.clear();
        r.route_request.origins.clear();
        r.routes.quotes.clear();
    }
    let r = evaluate(&s, NOW).unwrap();
    assert_eq!(r.waiting[0].baseline, None);
    assert_eq!(r.waiting[0].protected, None);
    assert_eq!(
        r.pickups[0].decision,
        Decision::Keep(Keep::NoEligibleBackup)
    );
    assert_eq!(r.total_net_gain_s, 0);
}

mod impact_cases;
