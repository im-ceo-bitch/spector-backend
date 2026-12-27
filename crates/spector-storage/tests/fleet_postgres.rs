//! Actual SQL constraints, concurrent claims, tenant isolation and telemetry join.
use spector_core::TenantId;
use spector_fleet::*;
use spector_storage::PostgresStore;
use spector_telemetry::{now_ms, Batch, Coordinate, Fix, TelemetryStore};
use uuid::Uuid;

fn id() -> Uuid {
    Uuid::new_v4()
}
fn tenant() -> TenantId {
    TenantId::new(id()).unwrap()
}
fn provider(id: Uuid, kind: ProviderKind) -> Registration {
    Registration::Provider {
        id,
        external_ref: id.to_string(),
        label: "أسطول الرياض".into(),
        provider_kind: kind,
    }
}
fn driver(id: Uuid, fleet_id: Uuid) -> Registration {
    Registration::Driver {
        id,
        fleet_id,
        external_ref: id.to_string(),
    }
}
fn vehicle(id: Uuid, fleet_id: Uuid, class: ServiceClass) -> Registration {
    Registration::Vehicle {
        id,
        fleet_id,
        external_ref: id.to_string(),
        service_class: class,
        passenger_seats: 4,
        wheelchair_accessible: true,
    }
}
fn open(fleet_id: Uuid, driver_id: Uuid, vehicle_id: Uuid) -> OpenSession {
    OpenSession {
        id: id(),
        fleet_id,
        driver_id,
        vehicle_id,
    }
}
fn command(expected_revision: i64, action: SessionAction) -> SessionCommand {
    SessionCommand {
        expected_revision,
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
        limit: 100,
    }
}
async fn enable(store: &PostgresStore, t: TenantId, r: Registration) {
    let entry = store.register(t, r.clone()).await.unwrap();
    assert!(entry.created && !entry.item.enabled && entry.item.revision == 1);
    let entry = store
        .set_status(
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
    assert!(entry.enabled && entry.revision == 2);
}
async fn fix(store: &PostgresStore, t: TenantId, v: Uuid, age: i64, accuracy: f64) {
    let now = now_ms();
    store
        .ingest(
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
                    accuracy_m: accuracy,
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
async fn hybrid_registry_concurrent_sessions_and_candidates() {
    let url = std::env::var("TEST_DATABASE_URL").expect("disposable database required");
    let store = PostgresStore::connect(&url, 12).await.unwrap();
    store.migrate().await.unwrap();
    store.fleet_ready().await.unwrap();
    let (a, b) = (tenant(), tenant());
    let (p, d, d2, v, v2) = (id(), id(), id(), id(), id());
    let r = provider(p, ProviderKind::Owned);
    enable(&store, a, r.clone()).await;
    let replay = store.register(a, r.clone()).await.unwrap();
    assert!(!replay.created && replay.item.enabled);
    assert!(matches!(
        store.register(a, provider(p, ProviderKind::Partner)).await,
        Err(FleetError::Conflict)
    ));
    let collision = Registration::Provider {
        id: id(),
        external_ref: p.to_string(),
        label: "other".into(),
        provider_kind: ProviderKind::Owned,
    };
    assert!(matches!(
        store.register(a, collision).await,
        Err(FleetError::Conflict)
    ));
    assert!(matches!(
        store.registry_get(b, RegistryKind::Provider, p).await,
        Err(FleetError::NotFound)
    ));
    assert!(matches!(
        store.register(b, driver(d, p)).await,
        Err(FleetError::NotFound)
    ));
    enable(&store, b, r).await;
    enable(&store, a, driver(d, p)).await;
    enable(&store, a, driver(d2, p)).await;
    enable(&store, a, vehicle(v, p, ServiceClass::Comfort)).await;
    enable(&store, a, vehicle(v2, p, ServiceClass::Economy)).await;
    let page = store
        .registry_list(
            a,
            RegistryQuery {
                kind: RegistryKind::Vehicle,
                fleet_id: Some(p),
                after_id: None,
                limit: 1,
            },
        )
        .await
        .unwrap();
    assert!(page.has_more);
    let next = store
        .registry_list(
            a,
            RegistryQuery {
                kind: RegistryKind::Vehicle,
                fleet_id: Some(p),
                after_id: page.next_after_id,
                limit: 1,
            },
        )
        .await
        .unwrap();
    assert_eq!(next.items.len(), 1);
    assert!(!next.has_more);
    assert_ne!(
        page.items[0].registration.id(),
        next.items[0].registration.id()
    );
    let another = id();
    enable(&store, a, provider(another, ProviderKind::Independent)).await;
    assert!(matches!(
        store.open_session(a, open(another, d, v)).await,
        Err(FleetError::NotFound)
    ));
    let disabled = id();
    store
        .register(a, vehicle(disabled, p, ServiceClass::Economy))
        .await
        .unwrap();
    assert!(matches!(
        store.open_session(a, open(p, d, disabled)).await,
        Err(FleetError::Disabled)
    ));
    let (x, y) = (open(p, d, v), open(p, d, v2));
    let (x, y) = tokio::join!(store.open_session(a, x), store.open_session(a, y));
    let winning = match (x, y) {
        (Ok(w), Err(FleetError::Conflict)) | (Err(FleetError::Conflict), Ok(w)) => w.item,
        other => panic!("driver exclusivity failed: {other:?}"),
    };
    let active = winning.identity;
    assert!(matches!(
        store.open_session(a, open(p, d2, active.vehicle_id)).await,
        Err(FleetError::Conflict)
    ));
    assert!(!store.open_session(a, active).await.unwrap().created);
    assert!(matches!(
        store.session_get(b, active.id).await,
        Err(FleetError::NotFound)
    ));
    assert!(store
        .candidates(a, query())
        .await
        .unwrap()
        .candidates
        .is_empty());
    fix(&store, a, active.vehicle_id, 100, 5.).await;
    let before = store.candidates(a, query()).await.unwrap();
    assert_eq!(before.candidates.len(), 1);
    assert_eq!(before.candidates[0].vehicle_id, active.vehicle_id);
    assert!(store
        .candidates(b, query())
        .await
        .unwrap()
        .candidates
        .is_empty());
    let mut q = query();
    q.provider_kind = Some(ProviderKind::Partner);
    assert!(store.candidates(a, q).await.unwrap().candidates.is_empty());
    let mut q = query();
    q.min_seats = 5;
    assert!(store.candidates(a, q).await.unwrap().candidates.is_empty());
    let paused = store
        .session_transition(a, active.id, command(1, SessionAction::Pause))
        .await
        .unwrap();
    assert!(store
        .candidates(a, query())
        .await
        .unwrap()
        .candidates
        .is_empty());
    assert!(matches!(
        store
            .session_transition(a, active.id, command(1, SessionAction::Resume))
            .await,
        Err(FleetError::Conflict)
    ));
    let beat = store
        .session_transition(
            a,
            active.id,
            command(paused.revision, SessionAction::Heartbeat),
        )
        .await
        .unwrap();
    assert_eq!(beat.state, SessionState::Paused);
    let resumed = store
        .session_transition(a, active.id, command(beat.revision, SessionAction::Resume))
        .await
        .unwrap();
    assert_eq!(
        store.candidates(a, query()).await.unwrap().candidates[0].session_revision,
        resumed.revision
    );
    // Expire without sleeping, using disposable DB fixture only.
    let pool = sqlx::PgPool::connect(&url).await.unwrap();
    let old = now_ms() - LEASE_MS - 1000;
    sqlx::query("UPDATE spector_fleet_sessions SET opened_at_ms=$3,updated_at_ms=$3,lease_until_ms=$4 WHERE tenant_id=$1 AND id=$2")
        .bind(a.as_uuid()).bind(active.id).bind(old).bind(old+LEASE_MS).execute(&pool).await.unwrap();
    assert!(store
        .candidates(a, query())
        .await
        .unwrap()
        .candidates
        .is_empty());
    assert!(matches!(
        store
            .session_transition(
                a,
                active.id,
                command(resumed.revision, SessionAction::Heartbeat)
            )
            .await,
        Err(FleetError::Inactive)
    ));
    // A second driver and the expired driver's attempts to occupy the same vehicle race.
    let (x, y) = (
        open(p, d, active.vehicle_id),
        open(p, d2, active.vehicle_id),
    );
    let (x, y) = tokio::join!(store.open_session(a, x), store.open_session(a, y));
    let current = match (x, y) {
        (Ok(w), Err(FleetError::Conflict)) | (Err(FleetError::Conflict), Ok(w)) => w.item,
        other => panic!("vehicle exclusivity failed: {other:?}"),
    };
    assert_eq!(
        store.session_get(a, active.id).await.unwrap().close_reason,
        Some(CloseReason::LeaseExpired)
    );
    let other_vehicle = if active.vehicle_id == v { v2 } else { v };
    let other_driver = if current.identity.driver_id == d {
        d2
    } else {
        d
    };
    let extra = store
        .open_session(a, open(p, other_driver, other_vehicle))
        .await
        .unwrap()
        .item;
    fix(&store, a, other_vehicle, 40_000, 5.).await;
    assert_eq!(
        store.candidates(a, query()).await.unwrap().candidates.len(),
        1
    );
    fix(&store, a, other_vehicle, 100, 35.).await;
    assert_eq!(
        store.candidates(a, query()).await.unwrap().candidates.len(),
        1
    );
    let disabled_provider = store
        .set_status(
            a,
            RegistryKind::Provider,
            p,
            StatusChange {
                expected_revision: 2,
                enabled: false,
            },
        )
        .await
        .unwrap();
    for s in [current, extra] {
        let closed = store.session_get(a, s.identity.id).await.unwrap();
        assert_eq!(closed.close_reason, Some(CloseReason::ProviderDisabled));
    }
    assert!(store
        .candidates(a, query())
        .await
        .unwrap()
        .candidates
        .is_empty());
    assert!(store
        .session_list(
            a,
            SessionQuery {
                fleet_id: Some(p),
                after_id: None,
                open_only: true,
                limit: 100
            }
        )
        .await
        .unwrap()
        .items
        .is_empty());
    assert!(matches!(
        store
            .set_status(
                a,
                RegistryKind::Provider,
                p,
                StatusChange {
                    expected_revision: 2,
                    enabled: true
                }
            )
            .await,
        Err(FleetError::Conflict)
    ));
    store
        .set_status(
            a,
            RegistryKind::Provider,
            p,
            StatusChange {
                expected_revision: disabled_provider.revision,
                enabled: true,
            },
        )
        .await
        .unwrap();
    assert!(store
        .candidates(a, query())
        .await
        .unwrap()
        .candidates
        .is_empty());
    let s = store.open_session(a, open(p, d, v)).await.unwrap().item;
    store
        .set_status(
            a,
            RegistryKind::Driver,
            d,
            StatusChange {
                expected_revision: 2,
                enabled: false,
            },
        )
        .await
        .unwrap();
    assert_eq!(
        store
            .session_get(a, s.identity.id)
            .await
            .unwrap()
            .close_reason,
        Some(CloseReason::DriverDisabled)
    );
    let s = store.open_session(a, open(p, d2, v)).await.unwrap().item;
    store
        .set_status(
            a,
            RegistryKind::Vehicle,
            v,
            StatusChange {
                expected_revision: 2,
                enabled: false,
            },
        )
        .await
        .unwrap();
    assert_eq!(
        store
            .session_get(a, s.identity.id)
            .await
            .unwrap()
            .close_reason,
        Some(CloseReason::VehicleDisabled)
    );
    assert!(
        store
            .registry_get(b, RegistryKind::Provider, p)
            .await
            .unwrap()
            .enabled
    );
}

#[tokio::test]
#[ignore = "requires disposable PostgreSQL in TEST_DATABASE_URL"]
async fn mixed_supply_same_tenant_and_disable_open_race() {
    let url = std::env::var("TEST_DATABASE_URL").expect("disposable database required");
    let store = PostgresStore::connect(&url, 12).await.unwrap();
    store.migrate().await.unwrap();
    let t = tenant();
    let mut suppliers = Vec::new();
    for kind in [
        ProviderKind::Owned,
        ProviderKind::Partner,
        ProviderKind::Independent,
    ] {
        let (p, d, v) = (id(), id(), id());
        enable(&store, t, provider(p, kind)).await;
        enable(&store, t, driver(d, p)).await;
        enable(&store, t, vehicle(v, p, ServiceClass::Comfort)).await;
        let shift = open(p, d, v);
        // Concurrent exact retries converge to one persisted session.
        let (x, y) = tokio::join!(store.open_session(t, shift), store.open_session(t, shift));
        let (x, y) = (x.unwrap(), y.unwrap());
        assert_ne!(x.created, y.created);
        assert_eq!(x.item, y.item);
        fix(&store, t, v, 100, 5.).await;
        suppliers.push((kind, shift));
    }
    assert_eq!(
        store.candidates(t, query()).await.unwrap().candidates.len(),
        3
    );
    for (kind, shift) in suppliers {
        let mut q = query();
        q.provider_kind = Some(kind);
        let candidates = store.candidates(t, q).await.unwrap().candidates;
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].vehicle_id, shift.vehicle_id);
        let (x, y) = tokio::join!(
            store.session_transition(t, shift.id, command(1, SessionAction::Pause)),
            store.session_transition(t, shift.id, command(1, SessionAction::Heartbeat)),
        );
        let current = match (x, y) {
            (Ok(s), Err(FleetError::Conflict)) | (Err(FleetError::Conflict), Ok(s)) => s,
            other => panic!("CAS race failed: {other:?}"),
        };
        store
            .session_transition(t, shift.id, command(current.revision, SessionAction::Close))
            .await
            .unwrap();
        let new = open(shift.fleet_id, shift.driver_id, shift.vehicle_id);
        let (disabled, started) = tokio::join!(
            store.set_status(
                t,
                RegistryKind::Provider,
                shift.fleet_id,
                StatusChange {
                    expected_revision: 2,
                    enabled: false
                }
            ),
            store.open_session(t, new),
        );
        assert!(!disabled.unwrap().enabled);
        match started {
            Ok(_) => assert_eq!(
                store.session_get(t, new.id).await.unwrap().close_reason,
                Some(CloseReason::ProviderDisabled)
            ),
            Err(FleetError::Disabled) => (),
            other => panic!("disable race failed: {other:?}"),
        }
        assert!(store.candidates(t, q).await.unwrap().candidates.is_empty());
    }
    assert!(store
        .candidates(t, query())
        .await
        .unwrap()
        .candidates
        .is_empty());
}

fn external(rev: i64, ts: i64, action: ChannelAction) -> ChannelEvent {
    ChannelEvent {
        schema_version: HYBRID_SCHEMA,
        event_id: id(),
        expected_revision: rev,
        source: ChannelSource::Synthetic,
        source_id: "fixture-taxi-meter".into(),
        observed_at_ms: ts,
        action,
    }
}

#[tokio::test]
#[ignore = "requires disposable PostgreSQL in TEST_DATABASE_URL"]
async fn hybrid_external_claim_replay_restart_rebind_and_expiry() {
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    let s = PostgresStore::connect(&url, 8).await.unwrap();
    s.migrate().await.unwrap();
    let t = tenant();
    let (p, d, v) = (id(), id(), id());
    enable(&s, t, provider(p, ProviderKind::Partner)).await;
    enable(&s, t, driver(d, p)).await;
    enable(&s, t, vehicle(v, p, ServiceClass::Comfort)).await;
    let shift = open(p, d, v);
    s.open_session(t, shift).await.unwrap();
    fix(&s, t, v, 10, 3.).await;
    assert_eq!(
        s.availability(t, shift.id).await.unwrap().reason,
        AvailabilityReason::Available
    );
    let base = now_ms() - 2000;
    let e = external(0, base, ChannelAction::Available);
    let (a, b) = tokio::join!(
        s.channel_event(t, shift.id, e.clone()),
        s.channel_event(t, shift.id, e.clone())
    );
    assert_ne!(a.unwrap().created, b.unwrap().created);
    assert!(s
        .channel_event(tenant(), shift.id, e.clone())
        .await
        .is_err());
    let mut changed = e.clone();
    changed.action = ChannelAction::Unknown;
    assert!(matches!(
        s.channel_event(t, shift.id, changed).await,
        Err(FleetError::Conflict)
    ));
    let claim = id();
    let c = external(
        1,
        base + 1,
        ChannelAction::Claim {
            claim_id: claim,
            channel: ExternalChannel::StreetHail,
        },
    );
    s.channel_event(t, shift.id, c.clone()).await.unwrap();
    assert!(s
        .candidates(t, query())
        .await
        .unwrap()
        .candidates
        .is_empty());
    assert_eq!(
        s.availability(t, shift.id).await.unwrap().reason,
        AvailabilityReason::ExternalClaim
    );
    s.session_transition(t, shift.id, command(1, SessionAction::Close))
        .await
        .unwrap();
    let next = open(p, d, v);
    s.open_session(t, next).await.unwrap();
    // Simulate a separate backend process using a new connection pool.
    drop(s);
    let s = PostgresStore::connect(&url, 8).await.unwrap();
    assert!(
        !s.channel_event(t, shift.id, c.clone())
            .await
            .unwrap()
            .created
    );
    assert_eq!(
        s.availability(t, next.id).await.unwrap().reason,
        AvailabilityReason::ExternalClaim
    );
    assert!(s
        .channel_event(t, next.id, external(2, base + 2, ChannelAction::Available))
        .await
        .is_err());
    s.channel_event(t, shift.id, external(2, base + 2, ChannelAction::Unknown))
        .await
        .unwrap();
    assert!(s
        .channel_event(
            t,
            shift.id,
            external(3, base + 3, ChannelAction::Release { claim_id: id() })
        )
        .await
        .is_err());
    let released = s
        .channel_event(
            t,
            shift.id,
            external(3, base + 3, ChannelAction::Release { claim_id: claim }),
        )
        .await
        .unwrap();
    assert_eq!(released.item.state, ChannelState::Unknown);
    assert!(s
        .candidates(t, query())
        .await
        .unwrap()
        .candidates
        .is_empty());
    s.channel_event(t, shift.id, external(4, base + 4, ChannelAction::Available))
        .await
        .unwrap();
    assert_eq!(
        s.availability(t, next.id).await.unwrap().reason,
        AvailabilityReason::BindingChanged
    );
    s.channel_event(t, next.id, external(5, base + 5, ChannelAction::Available))
        .await
        .unwrap();
    assert_eq!(s.candidates(t, query()).await.unwrap().candidates.len(), 1);
    // Reusing a historical claim ID with a new event must roll back the state.
    assert!(s
        .channel_event(
            t,
            next.id,
            external(
                6,
                base + 6,
                ChannelAction::Claim {
                    claim_id: claim,
                    channel: ExternalChannel::PartnerDispatch
                }
            )
        )
        .await
        .is_err());
    assert_eq!(
        s.availability(t, next.id)
            .await
            .unwrap()
            .external
            .unwrap()
            .revision,
        6
    );

    // A fresh GPS fix cannot resurrect a stale external availability signal.
    let (d2, v2) = (id(), id());
    enable(&s, t, driver(d2, p)).await;
    enable(&s, t, vehicle(v2, p, ServiceClass::Comfort)).await;
    let a2 = open(p, d2, v2);
    s.open_session(t, a2).await.unwrap();
    fix(&s, t, v2, 10, 3.).await;
    s.channel_event(
        t,
        a2.id,
        external(0, now_ms() - 29_000, ChannelAction::Available),
    )
    .await
    .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
    assert_eq!(
        s.availability(t, a2.id).await.unwrap().reason,
        AvailabilityReason::SignalExpired
    );
    assert!(!s
        .candidates(t, query())
        .await
        .unwrap()
        .candidates
        .iter()
        .any(|c| c.vehicle_id == v2));
}
