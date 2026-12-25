use spector_core::{RuntimeMode, TenantId};
use spector_enterprise::*;
use spector_fleet::ServiceClass;
use spector_storage::PostgresStore;
use spector_telemetry::Coordinate;
use spector_trip::TripState;
use uuid::Uuid;
fn tenant() -> TenantId {
    TenantId::new(Uuid::new_v4()).unwrap()
}
fn credential() -> (CredentialDigest, String) {
    let raw = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
    let key = CredentialDigest::from_authorization(Some(&format!("Bearer {raw}"))).unwrap();
    let digest = key.as_bytes().iter().map(|b| format!("{b:02x}")).collect();
    (key, digest)
}
fn config(
    visibility: Visibility,
    intake: bool,
    start_at: StartAt,
    digest: String,
) -> ProvisionRequest {
    ProvisionRequest {
        config: ConnectorConfig {
            id: Uuid::new_v4(),
            label: "Riyadh synthetic".into(),
            topics: vec![Topic::Trip],
            visibility,
            trip_intake: intake,
            start_at,
        },
        secret_sha256: digest,
    }
}
fn import() -> ImportRequest {
    ImportRequest {
        external_id: "booking-ksa-1".into(),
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
        wheelchair_accessible: false,
    }
}
#[tokio::test]
#[ignore = "requires disposable PostgreSQL in TEST_DATABASE_URL"]
async fn owned_intake_delivery_rotation_and_retries() {
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    let s = PostgresStore::connect(&url, 12).await.unwrap();
    s.migrate().await.unwrap();
    s.bind_runtime_mode(RuntimeMode::Sandbox).await.unwrap();
    let (t, other) = (tenant(), tenant());
    let (a, ad) = credential();
    let (b, bd) = credential();
    let (c, cd) = credential();
    let pa = config(Visibility::OwnTrips, true, StartAt::Earliest, ad);
    let pb = config(Visibility::OwnTrips, true, StartAt::Earliest, bd);
    let pc = config(Visibility::Tenant, false, StartAt::Earliest, cd);
    let id = pa.config.id;
    assert!(
        !s.enterprise_provision(t, pa.clone())
            .await
            .unwrap()
            .replayed
    );
    assert!(
        s.enterprise_provision(t, pa.clone())
            .await
            .unwrap()
            .replayed
    );
    assert!(matches!(
        s.enterprise_provision(other, pa).await,
        Err(EnterpriseError::Conflict)
    ));
    assert!(matches!(
        s.enterprise_connector(other, id).await,
        Err(EnterpriseError::NotFound)
    ));
    s.enterprise_provision(t, pb).await.unwrap();
    s.enterprise_provision(t, pc).await.unwrap();
    assert_eq!(
        s.enterprise_connectors(t, None, 2)
            .await
            .unwrap()
            .items
            .len(),
        2
    );
    let req = import();
    let first = s.enterprise_import(a, req.clone()).await.unwrap();
    let second = s.enterprise_import(b, req.clone()).await.unwrap();
    assert_ne!(first.item.trip_id, second.item.trip_id);
    let mut changed = req.clone();
    changed.passenger_count = 3;
    assert!(matches!(
        s.enterprise_import(a, changed).await,
        Err(EnterpriseError::Conflict)
    ));
    assert!(matches!(
        s.enterprise_import(c, req.clone()).await,
        Err(EnterpriseError::Forbidden)
    ));
    let batch = s
        .enterprise_pull(a, PullRequest { limit: 1 })
        .await
        .unwrap();
    assert_eq!(batch.events.len(), 1);
    assert_eq!(batch.events[0].entity_id, first.item.trip_id);
    assert!(!batch.events[0].snapshot);
    assert!(batch.events[0].payload.get("external_ref").is_none());
    let delivery = batch.delivery.unwrap();
    let retry = s
        .enterprise_pull(a, PullRequest { limit: 100 })
        .await
        .unwrap();
    assert!(retry.replayed);
    assert_eq!(retry.delivery, Some(delivery.clone()));
    assert_eq!(retry.events, batch.events);
    let ack = AckRequest {
        delivery_id: delivery.id,
        through_sequence: delivery.through_sequence,
    };
    assert!(matches!(
        s.enterprise_ack(b, ack).await,
        Err(EnterpriseError::NotFound)
    ));
    assert!(matches!(
        s.enterprise_ack(
            a,
            AckRequest {
                through_sequence: delivery.through_sequence + 1,
                ..ack
            }
        )
        .await,
        Err(EnterpriseError::Conflict)
    ));
    let (new, nd) = credential();
    let rotation = RotateRequest {
        expected_revision: 1,
        secret_sha256: nd,
    };
    assert_eq!(
        s.enterprise_rotate(t, id, rotation.clone())
            .await
            .unwrap()
            .item
            .revision,
        2
    );
    assert!(s.enterprise_rotate(t, id, rotation).await.unwrap().replayed);
    assert!(matches!(
        s.enterprise_pull(a, PullRequest { limit: 1 }).await,
        Err(EnterpriseError::Unauthenticated)
    ));
    assert_eq!(
        s.enterprise_pull(new, PullRequest { limit: 1 })
            .await
            .unwrap()
            .delivery,
        Some(delivery)
    );
    assert!(!s.enterprise_ack(new, ack).await.unwrap().replayed);
    assert!(s.enterprise_ack(new, ack).await.unwrap().replayed);
    assert!(s
        .enterprise_pull(new, PullRequest { limit: 100 })
        .await
        .unwrap()
        .events
        .is_empty());
    let cancel = CancelRequest {
        command_id: Uuid::new_v4(),
        expected_revision: 1,
    };
    let result = s
        .enterprise_cancel(new, req.external_id.clone(), cancel)
        .await
        .unwrap();
    assert_eq!(result.item.state, TripState::Cancelled);
    assert!(
        s.enterprise_cancel(new, req.external_id.clone(), cancel)
            .await
            .unwrap()
            .replayed
    );
    assert_eq!(
        s.enterprise_status(new, req.external_id.clone())
            .await
            .unwrap()
            .state,
        TripState::Cancelled
    );
    assert_eq!(
        s.enterprise_import(new, req).await.unwrap().item,
        first.item
    );
    let all = s
        .enterprise_pull(c, PullRequest { limit: 100 })
        .await
        .unwrap();
    assert_eq!(all.events.len(), 3);
    assert!(all.events.windows(2).all(|v| v[0].sequence < v[1].sequence));
    let own = s
        .enterprise_pull(new, PullRequest { limit: 100 })
        .await
        .unwrap();
    assert_eq!(own.events.len(), 1);
    assert_eq!(own.events[0].entity_id, first.item.trip_id);
    let later = own.delivery.unwrap();
    s.enterprise_ack(
        new,
        AckRequest {
            delivery_id: later.id,
            through_sequence: later.through_sequence,
        },
    )
    .await
    .unwrap();
    assert_eq!(
        s.enterprise_ack(new, ack)
            .await
            .unwrap()
            .acknowledged_through,
        later.through_sequence
    );
    assert!(
        !s.enterprise_revoke(
            t,
            id,
            RevokeRequest {
                expected_revision: 2
            }
        )
        .await
        .unwrap()
        .replayed
    );
    assert!(
        s.enterprise_revoke(
            t,
            id,
            RevokeRequest {
                expected_revision: 2
            }
        )
        .await
        .unwrap()
        .replayed
    );
    assert!(matches!(
        s.enterprise_pull(new, PullRequest { limit: 1 }).await,
        Err(EnterpriseError::Unauthenticated)
    ));
}

#[tokio::test]
#[ignore = "requires disposable PostgreSQL in TEST_DATABASE_URL"]
async fn committed_feed_order_and_rollback() {
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    let s = PostgresStore::connect(&url, 8).await.unwrap();
    s.migrate().await.unwrap();
    s.bind_runtime_mode(RuntimeMode::Sandbox).await.unwrap();
    let t = tenant();
    let (key, digest) = credential();
    s.enterprise_provision(
        t,
        config(Visibility::Tenant, false, StartAt::Earliest, digest),
    )
    .await
    .unwrap();
    let pool = sqlx::PgPool::connect(&url).await.unwrap();
    let mut a = pool.begin().await.unwrap();
    let mut b = pool.begin().await.unwrap();
    let aid = Uuid::new_v4();
    let bid = Uuid::new_v4();
    let rolled = Uuid::new_v4();
    async fn insert(conn: &mut sqlx::PgConnection, t: TenantId, id: Uuid) {
        let r = import().trip_request(id).unwrap();
        sqlx::query("INSERT INTO spector_trips(tenant_id,id,external_ref,request,state,revision,created_at_ms,updated_at_ms) VALUES($1,$2,$3,$4,'requested',1,1700000000000,1700000000000)")
        .bind(t.as_uuid()).bind(id).bind(&r.external_ref).bind(sqlx::types::Json(&r)).execute(conn).await.unwrap();
    }
    insert(&mut a, t, aid).await;
    insert(&mut b, t, bid).await;
    b.commit().await.unwrap();
    let first = s
        .enterprise_pull(key, PullRequest { limit: 100 })
        .await
        .unwrap();
    assert_eq!(first.events.len(), 1);
    assert_eq!(first.events[0].entity_id, bid);
    let delivery = first.delivery.unwrap();
    s.enterprise_ack(
        key,
        AckRequest {
            delivery_id: delivery.id,
            through_sequence: delivery.through_sequence,
        },
    )
    .await
    .unwrap();
    a.commit().await.unwrap();
    let mut r = pool.begin().await.unwrap();
    insert(&mut r, t, rolled).await;
    r.rollback().await.unwrap();
    let second = s
        .enterprise_pull(key, PullRequest { limit: 100 })
        .await
        .unwrap();
    assert_eq!(second.events.len(), 1);
    assert_eq!(second.events[0].entity_id, aid);
    assert_eq!(second.events[0].sequence, first.events[0].sequence + 1);
    let (latest, ld) = credential();
    s.enterprise_provision(t, config(Visibility::Tenant, false, StartAt::Latest, ld))
        .await
        .unwrap();
    assert!(s
        .enterprise_pull(latest, PullRequest { limit: 100 })
        .await
        .unwrap()
        .events
        .is_empty());
}
