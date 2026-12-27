use serde_json::json;
use spector_core::{DomainError, EventQuery, EventStore, NewEvent, TenantId};
use spector_storage::PostgresStore;
use std::sync::Arc;
use uuid::Uuid;

fn event(key: &str, payload: serde_json::Value) -> NewEvent {
    NewEvent {
        kind: "core.probe".into(),
        idempotency_key: key.into(),
        payload,
    }
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL test database in TEST_DATABASE_URL"]
async fn transactional_idempotency_ordering_and_tenant_isolation() {
    let url = std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL required");
    let store = Arc::new(PostgresStore::connect(&url, 12).await.unwrap());
    store.migrate().await.unwrap();
    let a = TenantId::new(Uuid::new_v4()).unwrap();
    let b = TenantId::new(Uuid::new_v4()).unwrap();
    let mut tasks = tokio::task::JoinSet::new();
    for _ in 0..24 {
        let store = store.clone();
        tasks.spawn(async move {
            store
                .append(a, event("same", json!({"value":1})))
                .await
                .unwrap()
        });
    }
    let mut created = 0;
    let mut ids = std::collections::HashSet::new();
    while let Some(result) = tasks.join_next().await {
        let outcome = result.unwrap();
        created += usize::from(outcome.created);
        ids.insert(outcome.event.event_id);
        assert_eq!(outcome.event.sequence, 1);
    }
    assert_eq!(created, 1);
    assert_eq!(ids.len(), 1);
    assert!(matches!(
        store.append(a, event("same", json!({"value":2}))).await,
        Err(DomainError::Conflict)
    ));
    assert!(
        store
            .append(b, event("same", json!({"value":2})))
            .await
            .unwrap()
            .created
    );
    for i in 0..20 {
        let store = store.clone();
        tasks.spawn(async move {
            store
                .append(a, event(&format!("unique-{i}"), json!({"i":i})))
                .await
                .unwrap()
        });
    }
    while let Some(result) = tasks.join_next().await {
        assert!(result.unwrap().created);
    }
    let first = store
        .list(
            a,
            EventQuery {
                after: 0,
                limit: 10,
            },
        )
        .await
        .unwrap();
    assert_eq!(first.events.len(), 10);
    assert_eq!(first.next_after, 10);
    assert!(first.has_more);
    let second = store
        .list(
            a,
            EventQuery {
                after: first.next_after,
                limit: 100,
            },
        )
        .await
        .unwrap();
    assert_eq!(
        second.events.iter().map(|e| e.sequence).collect::<Vec<_>>(),
        (11..=21).collect::<Vec<_>>()
    );
    assert!(!second.has_more);
    assert!(second.events.iter().all(|e| e.tenant_id == a));
    let other = store.list(b, EventQuery::default()).await.unwrap();
    assert_eq!(other.events.len(), 1);
    assert_eq!(other.events[0].tenant_id, b);
    assert_eq!(other.events[0].sequence, 1);
    store.close().await;
    let reopened = PostgresStore::connect(&url, 2).await.unwrap();
    assert_eq!(
        reopened
            .list(a, EventQuery::default())
            .await
            .unwrap()
            .events
            .len(),
        21
    );
    reopened.close().await;
}
