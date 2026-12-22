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
