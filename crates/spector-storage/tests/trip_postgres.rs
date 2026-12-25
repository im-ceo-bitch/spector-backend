//! Disposable real PostgreSQL: exclusivity, replay, lifecycle and environment.
use spector_core::{RuntimeMode, TenantId};
use spector_fleet::*;
use spector_storage::PostgresStore;
use spector_telemetry::{now_ms, Batch, Coordinate, Fix, TelemetryStore};
use spector_trip::*;
use uuid::Uuid;
fn id() -> Uuid {
    Uuid::new_v4()
}
fn tenant() -> TenantId {
    TenantId::new(id()).unwrap()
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
fn request() -> NewTrip {
    NewTrip {
        id: id(),
        external_ref: id().to_string(),
        pickup: Coordinate {
            lon: 46.67,
            lat: 24.7,
        },
        dropoff: Coordinate {
            lon: 46.68,
            lat: 24.71,
        },
        service_class: ServiceClass::Comfort,
        passenger_count: 2,
        wheelchair_accessible: true,
    }
}
fn cmd(rev: i64, action: Action) -> Command {
    Command {
        command_id: id(),
        expected_revision: rev,
        transition: action,
    }
}
fn assign(session: OpenSession, rev: i64) -> Command {
    cmd(
        rev,
        Action::Assign {
            session_id: session.id,
            expected_session_revision: 1,
            max_pickup_distance_m: 1000.,
        },
    )
}
async fn setup(s: &PostgresStore, t: TenantId) -> OpenSession {
    let (p, d, v) = (id(), id(), id());
    enable(
        s,
        t,
        Registration::Provider {
            id: p,
            external_ref: p.to_string(),
            label: "Riyadh fixture".into(),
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
            wheelchair_accessible: true,
        },
    )
    .await;
    let shift = OpenSession {
        id: id(),
        fleet_id: p,
        driver_id: d,
        vehicle_id: v,
    };
    s.open_session(t, shift).await.unwrap();
    shift
}
async fn fix(s: &PostgresStore, t: TenantId, v: Uuid, age: i64) {
    let now = now_ms();
    s.ingest(
        t,
        Batch {
            vehicle_id: v,
            fixes: vec![Fix {
                sample_id: id(),
                recorded_at_ms: now - age,
                coordinate: Coordinate {
                    lon: 46.67,
                    lat: 24.7,
                },
                accuracy_m: 5.,
                speed_mps: None,
                heading_deg: None,
            }],
        },
        now,
    )
    .await
    .unwrap();
}
#[tokio::test]
#[ignore = "requires disposable PostgreSQL in TEST_DATABASE_URL"]
async fn claims_replay_reassign_completion_and_tenant_boundaries() {
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    let s = PostgresStore::connect(&url, 12).await.unwrap();
    s.migrate().await.unwrap();
    s.trip_ready().await.unwrap();
    let (t, other) = (tenant(), tenant());
    let shift = setup(&s, t).await;
    let (a, b) = (request(), request());
    let (x, y) = tokio::join!(s.create_trip(t, a.clone()), s.create_trip(t, a.clone()));
    assert_ne!(x.unwrap().created, y.unwrap().created);
    s.create_trip(t, b.clone()).await.unwrap();
    let mut conflict = a.clone();
    conflict.passenger_count = 3;
    assert!(matches!(
        s.create_trip(t, conflict).await,
        Err(TripError::Conflict)
    ));
    assert!(matches!(
        s.trip_get(other, a.id).await,
        Err(TripError::NotFound)
    ));
    assert!(matches!(
        s.trip_command(other, a.id, assign(shift, 1)).await,
        Err(TripError::NotFound)
    ));
    assert!(matches!(
        s.trip_command(t, a.id, assign(shift, 1)).await,
        Err(TripError::SupplyUnavailable)
    ));
    fix(&s, t, shift.vehicle_id, 40_000).await;
    assert!(matches!(
        s.trip_command(t, a.id, assign(shift, 1)).await,
        Err(TripError::SupplyUnavailable)
    ));
    fix(&s, t, shift.vehicle_id, 100).await;
    let (ca, cb) = (assign(shift, 1), assign(shift, 1));
    let (x, y) = tokio::join!(
        s.trip_command(t, a.id, ca.clone()),
        s.trip_command(t, b.id, cb.clone())
    );
    let (winner, loser, original) = match (x, y) {
        (Ok(w), Err(TripError::Conflict)) => (w.trip.request.id, b.id, ca),
        (Err(TripError::Conflict), Ok(w)) => (w.trip.request.id, a.id, cb),
        other => panic!("exclusive claim failed: {other:?}"),
    };
    assert!(s
        .candidates(t, a.eligibility_query(1000.))
        .await
        .unwrap()
        .candidates
        .is_empty());
    let accepted = s
        .trip_command(t, winner, cmd(2, Action::Accept))
        .await
        .unwrap()
        .trip;
    assert_eq!(accepted.state, TripState::Accepted);
    let replay = s.trip_command(t, winner, original.clone()).await.unwrap();
    assert!(replay.replayed);
    assert_eq!(replay.trip.revision, 2);
    let mut wrong = original.clone();
    wrong.expected_revision = 2;
    assert!(matches!(
        s.trip_command(t, winner, wrong).await,
        Err(TripError::Conflict)
    ));
    // New session with same driver/vehicle cannot bypass a reserved trip.
    s.session_transition(
        t,
        shift.id,
        SessionCommand {
            expected_revision: 1,
            action: SessionAction::Close,
        },
    )
    .await
    .unwrap();
    let fresh = OpenSession { id: id(), ..shift };
    s.open_session(t, fresh).await.unwrap();
    assert!(s
        .candidates(t, a.eligibility_query(1000.))
        .await
        .unwrap()
        .candidates
        .is_empty());
    assert!(matches!(
        s.trip_command(t, loser, assign(fresh, 1)).await,
        Err(TripError::Conflict)
    ));
    assert!(matches!(
        s.trip_command(t, winner, cmd(3, Action::Arrive)).await,
        Err(TripError::SupplyUnavailable)
    ));
    s.trip_command(
        t,
        winner,
        cmd(
            3,
            Action::Release {
                reason: ReleaseReason::DriverUnavailable,
            },
        ),
    )
    .await
    .unwrap();
    assert_eq!(
        s.candidates(t, a.eligibility_query(1000.))
            .await
            .unwrap()
            .candidates
            .len(),
        1
    );
    s.trip_command(t, loser, assign(fresh, 1)).await.unwrap();
    for (rev, action) in [
        (2, Action::Accept),
        (3, Action::Arrive),
        (4, Action::Start),
        (5, Action::Complete),
    ] {
        s.trip_command(t, loser, cmd(rev, action)).await.unwrap();
    }
    assert_eq!(
        s.trip_get(t, loser).await.unwrap().state,
        TripState::Completed
    );
    assert_eq!(
        s.candidates(t, a.eligibility_query(1000.))
            .await
            .unwrap()
            .candidates
            .len(),
        1
    );
    let page = s
        .trip_journal(
            t,
            loser,
            JournalQuery {
                after_revision: 0,
                limit: 3,
            },
        )
        .await
        .unwrap();
    assert_eq!(page.items.len(), 3);
    assert_eq!(page.next_after_revision, Some(3));
    assert!(page.has_more);
    let tail = s
        .trip_journal(
            t,
            loser,
            JournalQuery {
                after_revision: 3,
                limit: 100,
            },
        )
        .await
        .unwrap();
    assert_eq!(
        tail.items.iter().map(|r| r.revision).collect::<Vec<_>>(),
        vec![4, 5, 6]
    );
    assert!(matches!(
        s.trip_journal(
            other,
            loser,
            JournalQuery {
                after_revision: 0,
                limit: 100
            }
        )
        .await,
        Err(TripError::NotFound)
    ));
    assert_eq!(
        s.trip_list(
            t,
            TripQuery {
                state: Some(TripState::Completed),
                after_id: None,
                limit: 100
            }
        )
        .await
        .unwrap()
        .items
        .len(),
        1
    );
}
#[tokio::test]
#[ignore = "requires disposable PostgreSQL in TEST_DATABASE_URL"]
async fn mode_and_command_revision_race() {
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    let s = PostgresStore::connect(&url, 8).await.unwrap();
    s.migrate().await.unwrap();
    s.bind_runtime_mode(RuntimeMode::Sandbox).await.unwrap();
    assert!(s.bind_runtime_mode(RuntimeMode::Production).await.is_err());
    s.bind_runtime_mode(RuntimeMode::Sandbox).await.unwrap();
    let t = tenant();
    let r = request();
    s.create_trip(t, r.clone()).await.unwrap();
    let (x, y) = tokio::join!(
        s.trip_command(
            t,
            r.id,
            cmd(
                1,
                Action::Cancel {
                    reason: CancellationReason::NoSupply
                }
            )
        ),
        s.trip_command(
            t,
            r.id,
            cmd(
                1,
                Action::Cancel {
                    reason: CancellationReason::OperatorCancelled
                }
            )
        )
    );
    assert!(matches!(
        (x, y),
        (Ok(_), Err(TripError::Conflict)) | (Err(TripError::Conflict), Ok(_))
    ));
    assert_eq!(
        s.trip_journal(
            t,
            r.id,
            JournalQuery {
                after_revision: 0,
                limit: 100
            }
        )
        .await
        .unwrap()
        .items
        .len(),
        2
    );
    let second = request();
    s.create_trip(t, second.clone()).await.unwrap();
    let c = cmd(
        1,
        Action::Cancel {
            reason: CancellationReason::NoSupply,
        },
    );
    let (x, y) = tokio::join!(
        s.trip_command(t, second.id, c.clone()),
        s.trip_command(t, second.id, c.clone())
    );
    let (x, y) = (x.unwrap(), y.unwrap());
    assert_ne!(x.replayed, y.replayed);
    assert_eq!(x.trip, y.trip);
    assert_eq!(
        s.trip_journal(
            t,
            second.id,
            JournalQuery {
                after_revision: 0,
                limit: 100
            }
        )
        .await
        .unwrap()
        .items
        .len(),
        2
    );
}

#[tokio::test]
#[ignore = "requires disposable PostgreSQL in TEST_DATABASE_URL"]
async fn dispatch_atomic_replay_no_match_stale_supply_and_race() {
    use spector_dispatch::{
        DispatchError, DispatchRequest, DispatchStore, Disposition, Plan, RankedCandidate, POLICY,
        SCHEMA,
    };
    use spector_eta::{EstimateBasis, PickupQuote};
    use spector_traffic::SnapshotStatus;
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    let s = PostgresStore::connect(&url, 12).await.unwrap();
    s.migrate().await.unwrap();
    s.dispatch_ready().await.unwrap();
    let t = tenant();
    let other = tenant();
    let shift = setup(&s, t).await;
    fix(&s, t, shift.vehicle_id, 100).await;
    let a = s.create_trip(t, request()).await.unwrap().trip;
    let b = s.create_trip(t, request()).await.unwrap().trip;
    async fn prepared(s: &PostgresStore, t: TenantId, trip: &Trip) -> Plan {
        let request = DispatchRequest {
            dispatch_id: id(),
            expected_revision: trip.revision,
            graph_sha256: "a".repeat(64),
            radius_m: 1000,
            candidate_limit: 8,
            max_pickup_seconds: 900,
            avoid_tolls: false,
        };
        let result = s.candidates(t, request.query(trip).unwrap()).await.unwrap();
        let ranked: Vec<_> = result
            .candidates
            .into_iter()
            .map(|c| RankedCandidate {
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
                    pickup_distance_m: 20.,
                    passenger_seconds: 100,
                    passenger_distance_m: 200.,
                    pickup_basis: EstimateBasis::StaticBaseline,
                    passenger_basis: EstimateBasis::StaticBaseline,
                },
            })
            .collect();
        Plan {
            schema_version: SCHEMA,
            policy: POLICY.into(),
            trip_id: trip.request.id,
            request,
            evaluated_at_ms: result.evaluated_at_ms,
            traffic_status: SnapshotStatus::Missing,
            traffic_as_of_ms: None,
            considered: ranked.len(),
            unreachable: 0,
            above_pickup_limit: 0,
            disposition: if ranked.is_empty() {
                Disposition::NoEligibleSupply
            } else {
                Disposition::Ranked
            },
            ranked,
        }
    }
    let stale = prepared(&s, t, &a).await;
    fix(&s, t, shift.vehicle_id, 0).await;
    assert!(matches!(
        s.dispatch_commit(t, &stale, Some(0)).await,
        Err(DispatchError::SupplyChanged)
    ));
    assert!(s
        .dispatch_lookup(t, a.request.id, stale.request.dispatch_id)
        .await
        .unwrap()
        .is_none());
    let (pa, pb) = (prepared(&s, t, &a).await, prepared(&s, t, &b).await);
    let (x, y) = tokio::join!(
        s.dispatch_commit(t, &pa, Some(0)),
        s.dispatch_commit(t, &pb, Some(0))
    );
    let (winner, loser, plan) = match (x, y) {
        (Ok(w), Err(DispatchError::SupplyChanged)) => (w, b, &pa),
        (Err(DispatchError::SupplyChanged), Ok(w)) => (w, a, &pb),
        v => panic!("dispatch claim exclusivity failed: {v:?}"),
    };
    assert_eq!(winner.decision.trip.state, TripState::Assigned);
    assert_eq!(winner.decision.trip.revision, 2);
    assert!(!winner.replayed);
    let mut mismatch = plan.clone();
    mismatch.request.radius_m += 1;
    assert!(matches!(
        s.dispatch_commit(t, &mismatch, Some(0)).await,
        Err(DispatchError::Conflict)
    ));
    assert!(s
        .dispatch_lookup(other, plan.trip_id, plan.request.dispatch_id)
        .await
        .unwrap()
        .is_none());
    let replay = s.dispatch_commit(t, plan, Some(0)).await.unwrap();
    assert!(replay.replayed);
    assert_eq!(replay.decision, winner.decision);
    let journal = s
        .trip_journal(
            t,
            plan.trip_id,
            JournalQuery {
                after_revision: 0,
                limit: 10,
            },
        )
        .await
        .unwrap();
    assert_eq!(journal.items.len(), 2);
    assert_eq!(journal.items[1].command, winner.decision.command);
    let empty = prepared(&s, t, &loser).await;
    assert!(empty.ranked.is_empty());
    let no_match = s.dispatch_commit(t, &empty, None).await.unwrap();
    assert_eq!(no_match.decision.trip.state, TripState::Requested);
    assert_eq!(no_match.decision.trip.revision, 1);
    assert!(no_match.decision.command.is_none());
    assert!(s.dispatch_commit(t, &empty, None).await.unwrap().replayed);
}

#[tokio::test]
#[ignore = "requires disposable PostgreSQL in TEST_DATABASE_URL"]
async fn fare_atomic_quote_accept_retire_finalize_and_tenant_isolation() {
    use spector_eta::EstimateBasis;
    use spector_pricing::{
        AcceptRequest, Evidence, FareError, FareKind, FareStore, FinalizeRequest, Market,
        PolicySource, QuoteRequest, Tariff, TaxMode, TaxPolicy,
    };
    use spector_traffic::SnapshotStatus;
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    let s = PostgresStore::connect(&url, 12).await.unwrap();
    s.migrate().await.unwrap();
    s.bind_runtime_mode(RuntimeMode::Sandbox).await.unwrap();
    s.fare_ready().await.unwrap();
    let (t, other) = (tenant(), tenant());
    let now = now_ms();
    let tariff = Tariff {
        id: id(),
        code: id().to_string(),
        version: 1,
        market: Market::Riyadh,
        service_class: ServiceClass::Comfort,
        kind: FareKind::AppUpfront,
        source: PolicySource::Synthetic,
        approval_ref: "fixture-only".into(),
        graph_sha256: "a".repeat(64),
        valid_from_ms: now - 60_000,
        valid_until_ms: now + 600_000,
        quote_ttl_seconds: 120,
        base_halalas: 500,
        per_km_halalas: 200,
        per_minute_halalas: 60,
        booking_halalas: 100,
        fixed_discount_halalas: 0,
        multiplier_bps: 10000,
        max_multiplier_bps: 10000,
        min_halalas: 700,
        max_halalas: 15_000,
        tax: TaxPolicy {
            mode: TaxMode::Inclusive,
            vat_bps: 1500,
            treatment_ref: "fixture-vat".into(),
        },
        platform_share_bps: 1500,
        avoid_tolls: false,
    };
    let (x, y) = tokio::join!(
        s.fare_tariff_publish(t, tariff.clone()),
        s.fare_tariff_publish(t, tariff.clone())
    );
    assert_ne!(x.unwrap().replayed, y.unwrap().replayed);
    assert!(matches!(
        s.fare_tariff(other, tariff.id).await,
        Err(FareError::NotFound)
    ));
    assert_eq!(s.fare_tariffs(t, None, 10).await.unwrap().items.len(), 1);
    let mut overlapping = tariff.clone();
    overlapping.id = id();
    overlapping.version = 2;
    assert!(matches!(
        s.fare_tariff_publish(t, overlapping.clone()).await,
        Err(FareError::Conflict)
    ));
    let trip = s.create_trip(t, request()).await.unwrap().trip;
    let shift = setup(&s, t).await;
    fix(&s, t, shift.vehicle_id, 100).await;
    let r = QuoteRequest {
        quote_id: id(),
        tariff_id: tariff.id,
        expected_revision: trip.revision,
    };
    let e = Evidence {
        graph_sha256: tariff.graph_sha256.clone(),
        origin: trip.request.pickup,
        destination: trip.request.dropoff,
        distance_m: 7500,
        driving_seconds: 600,
        traffic_status: SnapshotStatus::Missing,
        traffic_as_of_ms: None,
        estimate_basis: EstimateBasis::StaticBaseline,
        evaluated_at_ms: now_ms(),
        uses_toll_road: false,
    };
    let (a, b) = tokio::join!(
        s.fare_issue(t, trip.request.id, r, e.clone()),
        s.fare_issue(t, trip.request.id, r, e.clone())
    );
    let (a, b) = (a.unwrap(), b.unwrap());
    assert_eq!(a.item, b.item);
    assert_ne!(a.replayed, b.replayed);
    assert!(s
        .fare_quote_lookup(other, trip.request.id, r.quote_id)
        .await
        .unwrap()
        .is_none());
    let mut changed = r;
    changed.expected_revision += 1;
    assert!(matches!(
        s.fare_issue(t, trip.request.id, changed, e.clone()).await,
        Err(FareError::Conflict)
    ));
    let r2 = QuoteRequest {
        quote_id: id(),
        ..r
    };
    s.fare_issue(t, trip.request.id, r2, e.clone())
        .await
        .unwrap();
    let ar = AcceptRequest {
        quote_id: r.quote_id,
        expected_revision: 1,
    };
    let (a, b) = tokio::join!(
        s.fare_accept(t, trip.request.id, ar),
        s.fare_accept(t, trip.request.id, ar)
    );
    let (a, b) = (a.unwrap(), b.unwrap());
    assert_eq!(a.item, b.item);
    assert_ne!(a.replayed, b.replayed);
    assert!(matches!(
        s.fare_accept(
            t,
            trip.request.id,
            AcceptRequest {
                quote_id: r2.quote_id,
                expected_revision: 1
            }
        )
        .await,
        Err(FareError::Conflict)
    ));
    assert!(matches!(
        s.fare_finalize(
            t,
            trip.request.id,
            FinalizeRequest {
                expected_revision: 1
            }
        )
        .await,
        Err(FareError::Conflict)
    ));
    // Retirement prevents new unaccepted quotes but preserves existing agreement.
    let retired = s.fare_tariff_retire(t, tariff.id).await.unwrap();
    assert!(retired.item.retired_at_ms.is_some());
    assert!(s.fare_tariff_retire(t, tariff.id).await.unwrap().replayed);
    overlapping.valid_from_ms = retired.item.retired_at_ms.unwrap();
    overlapping.version = 2;
    s.fare_tariff_publish(t, overlapping).await.unwrap();
    let other_trip = s.create_trip(t, request()).await.unwrap().trip;
    let other_req = QuoteRequest {
        quote_id: id(),
        tariff_id: tariff.id,
        expected_revision: 1,
    };
    assert!(matches!(
        s.fare_issue(t, other_trip.request.id, other_req, e).await,
        Err(FareError::Expired)
    ));
    s.trip_command(t, trip.request.id, assign(shift, 1))
        .await
        .unwrap();
    for (rev, action) in [
        (2, Action::Accept),
        (3, Action::Arrive),
        (4, Action::Start),
        (5, Action::Complete),
    ] {
        s.trip_command(t, trip.request.id, cmd(rev, action))
            .await
            .unwrap();
    }
    let f = s
        .fare_finalize(
            t,
            trip.request.id,
            FinalizeRequest {
                expected_revision: 6,
            },
        )
        .await
        .unwrap();
    assert_eq!(f.item.breakdown, a.item.quote.breakdown);
    assert!(
        s.fare_finalize(
            t,
            trip.request.id,
            FinalizeRequest {
                expected_revision: 6
            }
        )
        .await
        .unwrap()
        .replayed
    );
    assert!(
        s.fare_accept(t, trip.request.id, ar)
            .await
            .unwrap()
            .replayed
    );
    assert!(s.fare_agreement(other, trip.request.id).await.is_err());
    assert_eq!(
        s.fare_agreement(t, trip.request.id)
            .await
            .unwrap()
            .finalized
            .unwrap(),
        f.item
    );
}
