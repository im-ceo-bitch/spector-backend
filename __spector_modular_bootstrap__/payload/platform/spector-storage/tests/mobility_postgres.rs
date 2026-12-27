//! Disposable Postgres only; trusted synthetic plan evidence tests transaction
//! races separately from the real routed HTTP smoke test.
use spector_core::{RuntimeMode, TenantId};
use spector_dispatch::{AssignmentSource, DispatchStore, Disposition, Plan, RankedCandidate};
use spector_eta::{EstimateBasis, PickupQuote};
use spector_fleet::*;
use spector_mobility::*;
use spector_storage::PostgresStore;
use spector_telemetry::{now_ms, Batch, Coordinate, Fix, TelemetryStore};
use spector_traffic::SnapshotStatus;
use spector_trip::*;
use uuid::Uuid;
fn id() -> Uuid {
    Uuid::new_v4()
}
fn tenant() -> TenantId {
    TenantId::new(id()).unwrap()
}
fn coordinate(lon: f64) -> Coordinate {
    Coordinate { lon, lat: 24.7 }
}
async fn enable(s: &PostgresStore, t: TenantId, r: Registration) {
    s.register(t, r.clone()).await.unwrap();
    s.set_status(
        t,
        r.kind(),
        r.id(),
        StatusChange {
            expected_revision: 1,
            enabled: true,
        },
    )
    .await
    .unwrap();
}
async fn setup(s: &PostgresStore, t: TenantId) -> OpenSession {
    let (p, d, v) = (id(), id(), id());
    enable(
        s,
        t,
        Registration::Provider {
            id: p,
            external_ref: p.to_string(),
            label: "Synthetic".into(),
            provider_kind: ProviderKind::Partner,
        },
    )
    .await;
    enable(
        s,
        t,
        Registration::Driver {
            id: d,
            fleet_id: p,
            external_ref: d.to_string(),
        },
    )
    .await;
    enable(
        s,
        t,
        Registration::Vehicle {
            id: v,
            fleet_id: p,
            external_ref: v.to_string(),
            service_class: ServiceClass::Comfort,
            passenger_seats: 4,
            wheelchair_accessible: false,
        },
    )
    .await;
    let a = OpenSession {
        id: id(),
        fleet_id: p,
        driver_id: d,
        vehicle_id: v,
    };
    s.open_session(t, a).await.unwrap();
    a
}
async fn fix(s: &PostgresStore, t: TenantId, v: Uuid, lon: f64) {
    let now = now_ms();
    s.ingest(
        t,
        Batch {
            vehicle_id: v,
            fixes: vec![Fix {
                sample_id: id(),
                recorded_at_ms: now - 10,
                coordinate: coordinate(lon),
                accuracy_m: 3.,
                speed_mps: None,
                heading_deg: None,
            }],
        },
        now,
    )
    .await
    .unwrap();
}
fn policy(f: Uuid) -> Policy {
    let now = now_ms();
    Policy {
        id: id(),
        code: id().to_string(),
        version: 1,
        graph_sha256: "a".repeat(64),
        source: Source::Synthetic,
        approval_ref: "fixture".into(),
        valid_from_ms: now - 1000,
        valid_until_ms: now + 600_000,
        service: Service::AirportQueue(AirportQueue {
            airport_iata: "RUH".into(),
            terminal: "Synthetic".into(),
            pickup: Zone {
                center: coordinate(46.6705),
                radius_m: 50,
            },
            staging: Zone {
                center: coordinate(46.6703),
                radius_m: 60,
            },
            fleet_ids: vec![f],
            service_class: ServiceClass::Comfort,
            capacity: 5,
            ticket_ttl_seconds: 120,
            max_pickup_radius_m: 1000,
            max_pickup_seconds: 300,
            avoid_tolls: false,
        }),
    }
}
async fn trip(s: &PostgresStore, t: TenantId) -> Trip {
    s.create_trip(
        t,
        NewTrip {
            id: id(),
            external_ref: id().to_string(),
            pickup: coordinate(46.6705),
            dropoff: coordinate(46.672),
            service_class: ServiceClass::Comfort,
            passenger_count: 1,
            wheelchair_accessible: false,
        },
    )
    .await
    .unwrap()
    .trip
}
fn trusted_plan(ctx: ClaimContext, r: &ClaimRequest) -> Plan {
    let c = &ctx.candidates.candidates[0];
    Plan {
        schema_version: spector_dispatch::SCHEMA,
        policy: spector_dispatch::POLICY.into(),
        trip_id: ctx.trip.request.id,
        request: r.dispatch_request(&ctx.policy.policy).unwrap(),
        evaluated_at_ms: ctx.candidates.evaluated_at_ms,
        traffic_status: SnapshotStatus::Missing,
        traffic_as_of_ms: None,
        route_evaluation: Some(
            spector_dispatch::project_route_context(
                &r.dispatch_request(&ctx.policy.policy).unwrap().graph_sha256,
                &spector_eta::EstimateContext {
                    schema_version: spector_eta::SCHEMA,
                    policy: spector_eta::POLICY,
                    graph_sha256: (r.dispatch_request(&ctx.policy.policy).unwrap().graph_sha256)
                        .to_string(),
                    evaluated_at_ms: ctx.candidates.evaluated_at_ms,
                    snapshot_status: SnapshotStatus::Missing,
                    traffic_snapshot: None,
                },
            )
            .unwrap(),
        ),
        considered: 1,
        unreachable: 0,
        above_pickup_limit: 0,
        disposition: Disposition::Ranked,
        ranked: vec![RankedCandidate {
            session_id: c.session_id,
            session_revision: c.session_revision,
            fleet_id: c.fleet_id,
            driver_id: c.driver_id,
            vehicle_id: c.vehicle_id,
            coordinate: c.coordinate,
            fix_recorded_at_ms: c.fix_recorded_at_ms,
            accuracy_m: c.accuracy_m,
            geodesic_distance_m: c.distance_m,
            quote: PickupQuote {
                pickup_seconds: 10,
                pickup_distance_m: 50.,
                passenger_seconds: 50,
                passenger_distance_m: 200.,
                pickup_basis: EstimateBasis::StaticBaseline,
                passenger_basis: EstimateBasis::StaticBaseline,
            },
        }],
    }
}
#[tokio::test]
#[ignore = "requires disposable PostgreSQL in TEST_DATABASE_URL"]
async fn stale_proof_expiry_queue_reservation_and_atomic_claim() {
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    let s = PostgresStore::connect(&url, 12).await.unwrap();
    s.migrate().await.unwrap();
    s.bind_runtime_mode(RuntimeMode::Sandbox).await.unwrap();
    let (t, other) = (tenant(), tenant());
    let a = setup(&s, t).await;
    fix(&s, t, a.vehicle_id, 46.6703).await;
    let p = policy(a.fleet_id);
    let mut wrong = p.clone();
    wrong.source = Source::OperatorApproved;
    assert!(matches!(
        s.mobility_publish(t, wrong).await,
        Err(MobilityError::Inactive)
    ));
    s.mobility_publish(t, p.clone()).await.unwrap();
    assert!(matches!(
        s.mobility_policy(other, p.id).await,
        Err(MobilityError::NotFound)
    ));
    let join = JoinRequest {
        ticket_id: id(),
        session_id: a.id,
        expected_session_revision: 1,
    };
    let (x, y) = tokio::join!(
        s.mobility_join(t, p.id, join.clone()),
        s.mobility_join(t, p.id, join.clone())
    );
    assert_ne!(x.unwrap().replayed, y.unwrap().replayed);
    let b = trip(&s, t).await;
    assert!(s
        .candidates(t, b.request.eligibility_query(1000.))
        .await
        .unwrap()
        .candidates
        .is_empty());
    let command = Command {
        command_id: id(),
        expected_revision: 1,
        transition: Action::Assign {
            session_id: a.id,
            expected_session_revision: 1,
            max_pickup_distance_m: 1000.,
        },
    };
    assert!(matches!(
        s.trip_command(t, b.request.id, command).await,
        Err(TripError::SupplyUnavailable)
    ));
    let r = ClaimRequest {
        claim_id: id(),
        expected_ticket_id: join.ticket_id,
        trip_id: b.request.id,
        expected_trip_revision: 1,
    };
    let stale = trusted_plan(s.mobility_prepare(t, p.id, &r).await.unwrap(), &r);
    fix(&s, t, a.vehicle_id, 46.67032).await;
    assert!(matches!(
        s.mobility_commit(t, p.id, &r, &stale).await,
        Err(MobilityError::SupplyChanged)
    ));
    assert_eq!(
        s.trip_get(t, b.request.id).await.unwrap().state,
        TripState::Requested
    );
    assert_eq!(s.mobility_queue(t, p.id).await.unwrap().waiting.len(), 1);
    assert!(s
        .mobility_claim_lookup(t, p.id, r.claim_id)
        .await
        .unwrap()
        .is_none());
    let good = trusted_plan(s.mobility_prepare(t, p.id, &r).await.unwrap(), &r);
    let (x, y) = tokio::join!(
        s.mobility_commit(t, p.id, &r, &good),
        s.mobility_commit(t, p.id, &r, &good)
    );
    let (x, y) = (x.unwrap(), y.unwrap());
    assert_ne!(x.replayed, y.replayed);
    assert_eq!(x.item.ticket.state, TicketState::Claimed);
    assert_eq!(x.item.trip.assignment.unwrap().session_id, a.id);
    let eta = s.eta_state(t, b.request.id).await.unwrap().current.unwrap();
    assert_eq!(eta.source, AssignmentSource::Airport);
    assert!(eta.airport_driver_queue_ms.is_some());
    assert_eq!(eta.promise.unwrap().dispatch_id, r.claim_id);

    assert_eq!(s.trip_get(t, b.request.id).await.unwrap().revision, 2);
    assert!(s.mobility_queue(t, p.id).await.unwrap().waiting.is_empty());
    assert!(s
        .mobility_claim_lookup(other, p.id, r.claim_id)
        .await
        .unwrap()
        .is_none());
    s.mobility_retire(t, p.id).await.unwrap();
    assert!(
        s.mobility_commit(t, p.id, &r, &good)
            .await
            .unwrap()
            .replayed
    );

    // Expired tickets stop reserving supply even before lazy cleanup.
    let a = setup(&s, t).await;
    fix(&s, t, a.vehicle_id, 46.6703).await;
    let p = policy(a.fleet_id);
    s.mobility_publish(t, p.clone()).await.unwrap();
    let j = JoinRequest {
        ticket_id: id(),
        session_id: a.id,
        expected_session_revision: 1,
    };
    s.mobility_join(t, p.id, j.clone()).await.unwrap();
    let db = sqlx::PgPool::connect(&url).await.unwrap();
    sqlx::query("UPDATE spector_airport_tickets SET expires_at_ms=joined_at_ms+1 WHERE tenant_id=$1 AND id=$2")
        .bind(t.as_uuid()).bind(j.ticket_id).execute(&db).await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    assert!(s.mobility_queue(t, p.id).await.unwrap().waiting.is_empty());
    assert_eq!(
        s.mobility_join(t, p.id, j.clone())
            .await
            .unwrap()
            .item
            .state,
        TicketState::Expired
    );
    let b = trip(&s, t).await;
    assert!(s
        .candidates(t, b.request.eligibility_query(1000.))
        .await
        .unwrap()
        .candidates
        .iter()
        .any(|c| c.session_id == a.id));
    assert!(
        !s.mobility_join(
            t,
            p.id,
            JoinRequest {
                ticket_id: id(),
                ..j
            }
        )
        .await
        .unwrap()
        .replayed
    );
    s.mobility_retire(t, p.id).await.unwrap();
    assert!(matches!(
        s.mobility_queue(t, p.id).await,
        Err(MobilityError::Inactive)
    ));
}

fn channel(rev: i64, ts: i64, action: ChannelAction) -> ChannelEvent {
    ChannelEvent {
        schema_version: HYBRID_SCHEMA,
        event_id: id(),
        expected_revision: rev,
        source: ChannelSource::Synthetic,
        source_id: "airport-street-fixture".into(),
        observed_at_ms: ts,
        action,
    }
}

#[tokio::test]
#[ignore = "requires disposable PostgreSQL in TEST_DATABASE_URL"]
async fn external_claim_races_digital_and_airport_across_pools() {
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    let s = PostgresStore::connect(&url, 8).await.unwrap();
    s.migrate().await.unwrap();
    s.bind_runtime_mode(RuntimeMode::Sandbox).await.unwrap();
    let other = PostgresStore::connect(&url, 8).await.unwrap();
    for n in 0..12 {
        let t = tenant();
        let a = setup(&s, t).await;
        fix(&s, t, a.vehicle_id, 46.6703).await;
        let ts = now_ms() - 1000;
        s.channel_event(t, a.id, channel(0, ts, ChannelAction::Available))
            .await
            .unwrap();
        let claim = channel(
            1,
            ts + 1,
            ChannelAction::Claim {
                claim_id: id(),
                channel: ExternalChannel::IntercityReservation,
            },
        );
        if n % 2 == 0 {
            let b = trip(&s, t).await;
            let assign = Command {
                command_id: id(),
                expected_revision: 1,
                transition: Action::Assign {
                    session_id: a.id,
                    expected_session_revision: 1,
                    max_pickup_distance_m: 1000.,
                },
            };
            let (x, y) = tokio::join!(
                s.channel_event(t, a.id, claim.clone()),
                other.trip_command(t, b.request.id, assign)
            );
            assert_ne!(
                x.is_ok(),
                y.is_ok(),
                "one digital or physical winner: {x:?} {y:?}"
            );
            let view = s.availability(t, a.id).await.unwrap();
            assert_eq!(
                view.reason,
                if x.is_ok() {
                    AvailabilityReason::ExternalClaim
                } else {
                    AvailabilityReason::DigitalTrip
                }
            );
            if x.is_ok() {
                assert_eq!(
                    s.trip_get(t, b.request.id).await.unwrap().state,
                    TripState::Requested
                );
            } else {
                assert!(s.channel_event(t, a.id, claim).await.is_err());
            }
        } else {
            let p = policy(a.fleet_id);
            s.mobility_publish(t, p.clone()).await.unwrap();
            let join = JoinRequest {
                ticket_id: id(),
                session_id: a.id,
                expected_session_revision: 1,
            };
            let (x, y) = tokio::join!(
                s.channel_event(t, a.id, claim.clone()),
                other.mobility_join(t, p.id, join)
            );
            assert_ne!(
                x.is_ok(),
                y.is_ok(),
                "one airport or physical winner: {x:?} {y:?}"
            );
            let view = s.availability(t, a.id).await.unwrap();
            assert_eq!(
                view.reason,
                if x.is_ok() {
                    AvailabilityReason::ExternalClaim
                } else {
                    AvailabilityReason::AirportQueue
                }
            );
            if x.is_ok() {
                assert!(s.mobility_queue(t, p.id).await.unwrap().waiting.is_empty());
            } else {
                assert!(s.channel_event(t, a.id, claim).await.is_err());
            }
        }
    }
}
