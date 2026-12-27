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
            request: request.clone(),
            evaluated_at_ms: result.evaluated_at_ms,
            traffic_status: SnapshotStatus::Missing,
            traffic_as_of_ms: None,
            route_evaluation: Some(
                spector_dispatch::project_route_context(
                    &request.graph_sha256,
                    &spector_eta::EstimateContext {
                        schema_version: spector_eta::SCHEMA,
                        policy: spector_eta::POLICY,
                        graph_sha256: request.graph_sha256.clone(),
                        evaluated_at_ms: result.evaluated_at_ms,
                        snapshot_status: SnapshotStatus::Missing,
                        traffic_snapshot: None,
                    },
                )
                .unwrap(),
            ),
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
    let obs = s.eta_state(t, plan.trip_id).await.unwrap().current.unwrap();
    assert_eq!(obs.source, spector_dispatch::AssignmentSource::Direct);
    assert_eq!(
        obs.promise.as_ref().unwrap().dispatch_id,
        plan.request.dispatch_id
    );
    assert_eq!(obs.promise.as_ref().unwrap().calibration.samples, 0);
    assert!(matches!(
        s.eta_state(other, plan.trip_id).await,
        Err(DispatchError::NotFound)
    ));
    let mut current = winner.decision.trip.clone();
    for action in [
        Action::Accept,
        Action::Arrive,
        Action::Start,
        Action::Complete,
    ] {
        current = s
            .trip_command(t, current.request.id, cmd(current.revision, action))
            .await
            .unwrap()
            .trip;
    }
    let closed = s
        .eta_state(t, current.request.id)
        .await
        .unwrap()
        .current
        .unwrap();
    assert_eq!(closed.promise, obs.promise);
    assert!(closed.completed_at_ms.is_some() && closed.closed_at_ms.is_some());
    // A chronological, same-tenant cohort populated through actual storage
    // commands; zero-road synthetic quotes avoid waiting minutes per fixture.
    for i in 0..21 {
        fix(&s, t, shift.vehicle_id, 0).await;
        let ride = s.create_trip(t, request()).await.unwrap().trip;
        let mut p = prepared(&s, t, &ride).await;
        p.ranked[0].quote.pickup_seconds = 0;
        let assigned = s
            .dispatch_commit(t, &p, Some(0))
            .await
            .unwrap()
            .decision
            .trip;
        let row = s
            .eta_state(t, ride.request.id)
            .await
            .unwrap()
            .current
            .unwrap();
        let calibration = row.promise.unwrap().calibration;
        assert_eq!(calibration.samples, i + 1);
        if i >= 19 {
            assert!(calibration.residual_p90_ms.is_some());
        } else {
            assert!(calibration.residual_p90_ms.is_none());
        }
        let mut x = assigned;
        for action in [
            Action::Accept,
            Action::Arrive,
            Action::Start,
            Action::Complete,
        ] {
            x = s
                .trip_command(t, x.request.id, cmd(x.revision, action))
                .await
                .unwrap()
                .trip;
        }
        tokio::time::sleep(std::time::Duration::from_millis(2)).await;
    }
    let now = spector_telemetry::now_ms();
    let report = s
        .eta_report(
            t,
            spector_dispatch::EtaReportQuery {
                from_ms: now - 60000,
                to_ms: now + 1,
            },
        )
        .await
        .unwrap();
    assert_eq!(report.total.pickup_road_error.samples, 22);
    assert_eq!(report.total.empirical_band_samples, 2);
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
        terms: None,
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
        snaps: None,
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

#[tokio::test]
#[ignore = "requires disposable PostgreSQL in TEST_DATABASE_URL"]
async fn recovery_deadlines_races_reassign_review_and_outbox() {
    use sqlx::{postgres::PgConnectOptions, ConnectOptions};
    // Global recovery intentionally scans every tenant. Other integration
    // fixtures insert already-expired trips, so give this worker its own DB.
    // The disposable test admin (including CI's POSTGRES_USER) can CREATE DATABASE.
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    let options: PgConnectOptions = url.parse().unwrap();
    let admin = sqlx::PgPool::connect(&url).await.unwrap();
    let isolated = format!("spector_recovery_test_{}", id().simple());
    sqlx::query(&format!("CREATE DATABASE {isolated}"))
        .execute(&admin)
        .await
        .unwrap();
    let isolated_url = options.database(&isolated).to_url_lossy().to_string();
    let result = tokio::spawn(async move { run_recovery_test(isolated_url).await }).await;
    sqlx::query(&format!("DROP DATABASE {isolated} WITH (FORCE)"))
        .execute(&admin)
        .await
        .unwrap();
    result.unwrap();
}

async fn run_recovery_test(url: String) {
    let s = PostgresStore::connect(&url, 8).await.unwrap();
    s.migrate().await.unwrap();
    let replica = PostgresStore::connect(&url, 8).await.unwrap();
    let db = sqlx::PgPool::connect(&url).await.unwrap();
    let t = tenant();
    let a = setup(&s, t).await;
    let b = setup(&s, t).await;
    fix(&s, t, a.vehicle_id, 10).await;
    fix(&s, t, b.vehicle_id, 10).await;
    let r = request();
    let trip_id = r.id;
    s.create_trip(t, r.clone()).await.unwrap();
    let v = s.recovery_view(t, trip_id).await.unwrap();
    assert_eq!(v.control.request_deadline_ms, v.trip.created_at_ms + 900000);
    let assign1 = assign(a, 1);
    let assigned = s.trip_command(t, trip_id, assign1.clone()).await.unwrap();
    assert_eq!(assigned.trip.state, TripState::Assigned);
    let v = s.recovery_view(t, trip_id).await.unwrap();
    assert_eq!(v.control.assignment_attempts, 1);
    assert_eq!(
        v.control.due_at_ms,
        Some(assigned.trip.updated_at_ms + 45000)
    );

    async fn make_due(db: &sqlx::PgPool, t: TenantId, id: Uuid) {
        // Only this disposable test manipulates deadlines; serving API never accepts caller clocks.
        sqlx::query("UPDATE spector_trip_control SET due_at_ms=floor(extract(epoch FROM clock_timestamp())*1000)::bigint-1 WHERE tenant_id=$1 AND trip_id=$2")
            .bind(t.as_uuid()).bind(id).execute(db).await.unwrap();
    }
    make_due(&db, t, trip_id).await;
    let late = cmd(2, Action::Accept);
    let (accept, x, y) = tokio::join!(
        s.trip_command(t, trip_id, late),
        s.recover_due_trips(1),
        replica.recover_due_trips(1)
    );
    assert!(matches!(accept, Err(TripError::Conflict)));
    // Both workers may skip while the late accept holds the row;
    // the next tick must then process it exactly once.
    let processed = x.unwrap() + y.unwrap() + s.recover_due_trips(1).await.unwrap();
    assert_eq!(processed, 1);
    let current = s.trip_get(t, trip_id).await.unwrap();
    assert_eq!(current.state, TripState::Requested);
    assert!(current.assignment.is_none());
    assert_eq!(current.revision, 3);
    let receipt = s
        .trip_receipt(t, trip_id, assign1.command_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(receipt.result, assigned.trip);
    assert!(s
        .trip_receipt(tenant(), trip_id, assign1.command_id)
        .await
        .is_err());
    let history = s
        .recovery_events(
            t,
            trip_id,
            RecoveryQuery {
                after_sequence: 0,
                limit: 100,
            },
        )
        .await
        .unwrap();
    assert_eq!(history.items.len(), 1);
    assert_eq!(history.items[0].kind, RecoveryKind::OfferTimeout);
    assert!(history.items[0].operator_command.is_none());
    assert_eq!(
        s.trip_receipt(t, trip_id, history.items[0].event_id)
            .await
            .unwrap()
            .unwrap()
            .result,
        current
    );
    // Release and a new, different driver use the original trip ID.
    s.trip_command(t, trip_id, assign(b, 3)).await.unwrap();
    s.trip_command(
        t,
        trip_id,
        cmd(
            4,
            Action::Release {
                reason: ReleaseReason::DriverDeclined,
            },
        ),
    )
    .await
    .unwrap();
    s.trip_command(t, trip_id, assign(a, 5)).await.unwrap();
    make_due(&db, t, trip_id).await;
    assert_eq!(s.recover_due_trips(1).await.unwrap(), 1);
    let v = s.recovery_view(t, trip_id).await.unwrap();
    assert_eq!(v.trip.state, TripState::Cancelled);
    assert_eq!(v.trip.terminal_reason, Some(CancellationReason::NoSupply));
    assert_eq!(v.control.assignment_attempts, 3);
    assert!(v.control.due_at_ms.is_none());
    assert_eq!(
        s.recovery_events(
            t,
            trip_id,
            RecoveryQuery {
                after_sequence: 1,
                limit: 1
            }
        )
        .await
        .unwrap()
        .items[0]
            .kind,
        RecoveryKind::AttemptsExhausted
    );
    assert_eq!(s.recover_due_trips(1).await.unwrap(), 0);
    let state_events:i64=sqlx::query_scalar("SELECT count(*) FROM spector_enterprise_events WHERE tenant_id=$1 AND entity_id=$2 AND kind='trip.state'")
        .bind(t.as_uuid()).bind(trip_id).fetch_one(&db).await.unwrap();
    assert_eq!(state_events, v.trip.revision);

    // A request with no supply expires; a late manual assignment cannot win.
    let r = request();
    let no_supply = r.id;
    s.create_trip(t, r).await.unwrap();
    sqlx::query("UPDATE spector_trip_control SET request_deadline_ms=floor(extract(epoch FROM clock_timestamp())*1000)::bigint-1,due_at_ms=floor(extract(epoch FROM clock_timestamp())*1000)::bigint-1 WHERE tenant_id=$1 AND trip_id=$2")
        .bind(t.as_uuid()).bind(no_supply).execute(&db).await.unwrap();
    assert!(matches!(
        s.trip_command(t, no_supply, assign(b, 1)).await,
        Err(TripError::Conflict)
    ));
    assert_eq!(s.recover_due_trips(1).await.unwrap(), 1);
    assert_eq!(
        s.trip_get(t, no_supply).await.unwrap().state,
        TripState::Cancelled
    );

    // Accepted/arrived stays claimed on timer; review is durable, once-only.
    let r = request();
    let reviewed = r.id;
    s.create_trip(t, r).await.unwrap();
    s.trip_command(t, reviewed, assign(b, 1)).await.unwrap();
    s.trip_command(t, reviewed, cmd(2, Action::Accept))
        .await
        .unwrap();
    make_due(&db, t, reviewed).await;
    let (x, y) = tokio::join!(s.recover_due_trips(1), replica.recover_due_trips(1));
    assert_eq!(x.unwrap() + y.unwrap(), 1);
    let v = s.recovery_view(t, reviewed).await.unwrap();
    assert_eq!(v.trip.state, TripState::Accepted);
    assert_eq!(v.trip.revision, 3);
    assert_eq!(v.control.review_reason, Some(ReviewReason::PickupDelay));
    assert_eq!(v.trip.assignment.unwrap().vehicle_id, b.vehicle_id);
    assert_eq!(replica.recover_due_trips(1).await.unwrap(), 0);
    // A real driver progression is allowed; no silent cancellation.
    s.trip_command(t, reviewed, cmd(3, Action::Arrive))
        .await
        .unwrap();
    assert!(s
        .recovery_view(t, reviewed)
        .await
        .unwrap()
        .control
        .review_reason
        .is_none());
    make_due(&db, t, reviewed).await;
    s.recover_due_trips(1).await.unwrap();
    let v = s.recovery_view(t, reviewed).await.unwrap();
    assert_eq!(v.control.review_reason, Some(ReviewReason::NoShow));
    let mut command = RecoveryCommand {
        command_id: id(),
        expected_revision: 4,
        resolution: OperatorResolution::ConfirmNoShow,
        expected_session_id: Some(b.id),
        passenger_not_onboard: false,
        evidence_ref: "case-no-show-001".into(),
    };
    assert!(s
        .recovery_resolve(t, reviewed, command.clone())
        .await
        .is_err());
    command.passenger_not_onboard = true;
    let (x, y) = tokio::join!(
        s.recovery_resolve(t, reviewed, command.clone()),
        replica.recovery_resolve(t, reviewed, command.clone())
    );
    let x = x.unwrap();
    let y = y.unwrap();
    assert_ne!(x.replayed, y.replayed);
    assert_eq!(x.event, y.event);
    assert_eq!(x.event.kind, RecoveryKind::OperatorNoShow);
    assert_eq!(x.event.trip.state, TripState::Cancelled);
    assert_eq!(x.event.operator_command.as_ref(), Some(&command));
    command.evidence_ref = "different".into();
    assert!(s.recovery_resolve(t, reviewed, command).await.is_err());
    let review_feed:i64=sqlx::query_scalar("SELECT count(*) FROM spector_enterprise_events WHERE tenant_id=$1 AND entity_id=$2 AND kind='trip.recovery_review'")
        .bind(t.as_uuid()).bind(reviewed).fetch_one(&db).await.unwrap();
    assert_eq!(review_feed, 2);
    // Active onboard ride cannot be released by supervisor.
    let r = request();
    let active = r.id;
    s.create_trip(t, r).await.unwrap();
    s.trip_command(t, active, assign(a, 1)).await.unwrap();
    for (rev, action) in [(2, Action::Accept), (3, Action::Arrive), (4, Action::Start)] {
        s.trip_command(t, active, cmd(rev, action)).await.unwrap();
    }
    make_due(&db, t, active).await;
    s.recover_due_trips(1).await.unwrap();
    let v = s.recovery_view(t, active).await.unwrap();
    assert_eq!(v.trip.state, TripState::InProgress);
    assert_eq!(v.control.review_reason, Some(ReviewReason::LongRide));
    let bad = RecoveryCommand {
        command_id: id(),
        expected_revision: 5,
        resolution: OperatorResolution::Reassign,
        expected_session_id: Some(a.id),
        passenger_not_onboard: true,
        evidence_ref: "case".into(),
    };
    assert!(s.recovery_resolve(t, active, bad).await.is_err());
    assert_eq!(
        s.trip_get(t, active).await.unwrap().state,
        TripState::InProgress
    );
    s.trip_command(t, active, cmd(5, Action::Complete))
        .await
        .unwrap();
    db.close().await;
}

#[tokio::test]
#[ignore = "requires disposable PostgreSQL in TEST_DATABASE_URL with CREATEDB"]
async fn batch_queue_competing_workers_lease_replay_and_reopen() {
    use sqlx::{postgres::PgConnectOptions, ConnectOptions};
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    let opts: PgConnectOptions = url.parse().unwrap();
    let admin = sqlx::PgPool::connect(&url).await.unwrap();
    let name = format!("spector_dispatch_test_{}", id().simple());
    sqlx::query(&format!("CREATE DATABASE {name}"))
        .execute(&admin)
        .await
        .unwrap();
    let isolated = opts.database(&name).to_url_lossy().to_string();
    let result = tokio::spawn(async move { run_batch_queue_test(isolated).await }).await;
    sqlx::query(&format!("DROP DATABASE {name} WITH (FORCE)"))
        .execute(&admin)
        .await
        .unwrap();
    result.unwrap();
}
async fn run_batch_queue_test(url: String) {
    use spector_dispatch::*;
    use spector_eta::{EstimateBasis, EstimateContext, PickupBatch, PickupQuote};
    use spector_traffic::SnapshotStatus;
    let s = PostgresStore::connect(&url, 8).await.unwrap();
    s.migrate().await.unwrap();
    let r = PostgresStore::connect(&url, 8).await.unwrap();
    let db = sqlx::PgPool::connect(&url).await.unwrap();
    let t = tenant();
    let a = setup(&s, t).await;
    let b = setup(&s, t).await;
    fix(&s, t, a.vehicle_id, 10).await;
    fix(&s, t, b.vehicle_id, 10).await;
    let mut trips = Vec::new();
    for _ in 0..2 {
        let req = request();
        let trip = req.id;
        s.create_trip(t, req).await.unwrap();
        let q = QueueRequest {
            queue_id: id(),
            expected_revision: 1,
            graph_sha256: "a".repeat(64),
            region: "riyadh".into(),
            radius_m: 1000,
            candidate_limit: 8,
            max_pickup_seconds: 300,
            avoid_tolls: false,
        };
        assert!(s.queue_enroll(t, trip, q.clone()).await.unwrap().enabled);
        assert_eq!(s.queue_enroll(t, trip, q.clone()).await.unwrap().request, q);
        assert!(s.queue_view(tenant(), trip).await.is_err());
        trips.push(trip);
    }
    fn plan_work(work: WorkBatch) -> QueueCompletion {
        assert_eq!(work.items.len(), 1);
        let job = work.items.into_iter().next().unwrap();
        let candidates = job.candidates.unwrap();
        let quotes = candidates
            .candidates
            .iter()
            .map(|_| {
                Some(PickupQuote {
                    pickup_seconds: 30,
                    pickup_distance_m: 100.,
                    passenger_seconds: 90,
                    passenger_distance_m: 900.,
                    pickup_basis: EstimateBasis::StaticBaseline,
                    passenger_basis: EstimateBasis::StaticBaseline,
                })
            })
            .collect();
        let request = job.request.dispatch(job.attempt_id, job.trip.revision);
        let plan = rank(
            &job.trip,
            request.clone(),
            candidates,
            PickupBatch {
                context: EstimateContext {
                    schema_version: spector_eta::SCHEMA,
                    policy: spector_eta::POLICY,
                    graph_sha256: request.graph_sha256,
                    evaluated_at_ms: work.evaluated_at_ms,
                    snapshot_status: SnapshotStatus::Missing,
                    traffic_snapshot: None,
                },
                quotes,
            },
        )
        .unwrap();
        let (_, batch) = evaluate_batch(work.batch_id, std::slice::from_ref(&plan)).unwrap();
        QueueCompletion {
            batch_id: work.batch_id,
            attempt_id: job.attempt_id,
            trip_id: job.trip.request.id,
            expected_revision: job.trip.revision,
            evaluated_at_ms: work.evaluated_at_ms,
            result: QueueResult::Assigned,
            plan: Some(plan),
            selected_index: Some(0),
            prior_offer_exclusions: job.prior_offer_exclusions,
            batch: Some(batch),
        }
    }
    // Two separate replicas lease different orders. Both intentionally plan
    // the same closest car; exactly one commit is possible.
    let (x, y) = tokio::join!(s.queue_claim(1), r.queue_claim(1));
    let mut work = Vec::new();
    for item in [x, y] {
        match item {
            Ok(Some(b)) if !b.items.is_empty() => work.push(b),
            Ok(_) | Err(DispatchError::Unavailable) => {}
            Err(e) => panic!("{e}"),
        }
    }
    while work.len() < 2 {
        work.push(s.queue_claim(1).await.unwrap().unwrap());
    }
    let c1 = plan_work(work.remove(0));
    let c2 = plan_work(work.remove(0));
    assert_ne!(c1.trip_id, c2.trip_id);
    assert_eq!(
        c1.plan.as_ref().unwrap().ranked[0].vehicle_id,
        c2.plan.as_ref().unwrap().ranked[0].vehicle_id
    );
    assert!(s.queue_claim(1).await.unwrap().is_none());
    let (a, b) = tokio::join!(s.queue_finish(t, c1.clone()), r.queue_finish(t, c2.clone()));
    let (winner, loser, receipt) = match (a, b) {
        (Ok(a), Err(DispatchError::SupplyChanged)) => (c1, c2, a),
        (Err(DispatchError::SupplyChanged), Ok(b)) => (c2, c1, b),
        outcome => panic!("unexpected claim outcomes {outcome:?}"),
    };
    assert_eq!(receipt.result, QueueResult::Assigned);
    assert_eq!(
        s.queue_finish(t, winner.clone()).await.unwrap().attempt_id,
        receipt.attempt_id
    );
    let mut failure = loser.clone();
    failure.result = QueueResult::SupplyChanged;
    failure.selected_index = None;
    assert_eq!(
        s.queue_finish(t, failure).await.unwrap().result,
        QueueResult::SupplyChanged
    );
    // Retry after bounded backoff; fixture SQL accelerates time only.
    sqlx::query("UPDATE spector_dispatch_queue SET next_at_ms=1 WHERE tenant_id=$1 AND trip_id=$2")
        .bind(t.as_uuid())
        .bind(loser.trip_id)
        .execute(&db)
        .await
        .unwrap();
    let retry = plan_work(r.queue_claim(1).await.unwrap().unwrap());
    assert_ne!(
        retry.plan.as_ref().unwrap().ranked[0].vehicle_id,
        winner.plan.as_ref().unwrap().ranked[0].vehicle_id
    );
    assert_eq!(
        r.queue_finish(t, retry).await.unwrap().result,
        QueueResult::Assigned
    );
    let a = s.trip_get(t, winner.trip_id).await.unwrap();
    let b = s.trip_get(t, loser.trip_id).await.unwrap();
    assert_ne!(
        a.assignment.unwrap().vehicle_id,
        b.assignment.unwrap().vehicle_id
    );
    assert!(
        s.queue_history(
            t,
            loser.trip_id,
            QueueHistoryQuery {
                after_sequence: None,
                limit: 1
            }
        )
        .await
        .unwrap()
        .has_more
    );
    // A rejected offer releases the same enrolled booking for automatic retry.
    s.trip_command(
        t,
        winner.trip_id,
        cmd(
            2,
            Action::Release {
                reason: ReleaseReason::DriverDeclined,
            },
        ),
    )
    .await
    .unwrap();
    let third = setup(&s, t).await;
    fix(&s, t, third.vehicle_id, 10).await;
    let expired = plan_work(s.queue_claim(1).await.unwrap().unwrap());
    assert_eq!(
        expired.plan.as_ref().unwrap().ranked[0].vehicle_id,
        third.vehicle_id
    );
    assert_eq!(expired.prior_offer_exclusions, 1);
    sqlx::query(
        "UPDATE spector_dispatch_queue SET lease_until_ms=1 WHERE tenant_id=$1 AND trip_id=$2",
    )
    .bind(t.as_uuid())
    .bind(winner.trip_id)
    .execute(&db)
    .await
    .unwrap();
    let replacement = plan_work(r.queue_claim(1).await.unwrap().unwrap());
    assert_ne!(expired.attempt_id, replacement.attempt_id);
    assert!(matches!(
        s.queue_finish(t, expired).await,
        Err(DispatchError::Conflict)
    ));
    let q = s.queue_view(t, winner.trip_id).await.unwrap();
    s.queue_toggle(
        t,
        winner.trip_id,
        QueueToggle {
            queue_id: q.request.queue_id,
            enabled: false,
        },
    )
    .await
    .unwrap();
    assert!(matches!(
        r.queue_finish(t, replacement).await,
        Err(DispatchError::Conflict)
    ));
    assert!(s.queue_claim(1).await.unwrap().is_none());
    s.queue_toggle(
        t,
        winner.trip_id,
        QueueToggle {
            queue_id: q.request.queue_id,
            enabled: true,
        },
    )
    .await
    .unwrap();
    let final_plan = plan_work(s.queue_claim(1).await.unwrap().unwrap());
    assert_eq!(
        r.queue_finish(t, final_plan).await.unwrap().result,
        QueueResult::Assigned
    );
    let v = s.recovery_view(t, winner.trip_id).await.unwrap();
    assert_eq!(v.control.assignment_attempts, 2);
    assert_eq!(v.trip.revision, 4);
    // Distinct attempt audit, journal and enterprise events stay consistent.
    let n: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM spector_dispatch_queue_attempts WHERE tenant_id=$1 AND trip_id=$2",
    )
    .bind(t.as_uuid())
    .bind(winner.trip_id)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(n, 2);
    db.close().await;
}
