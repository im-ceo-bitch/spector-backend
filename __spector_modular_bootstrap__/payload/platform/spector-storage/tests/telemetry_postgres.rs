//! Disposable DB only: CI provisions a dedicated PostgreSQL 17 server.
use spector_core::{DomainError, TenantId};
use spector_storage::PostgresStore;
use spector_telemetry::*;
use uuid::Uuid;

fn tenant() -> TenantId {
    TenantId::new(Uuid::new_v4()).unwrap()
}
fn fix(t: i64, lon: f64) -> Fix {
    Fix {
        sample_id: Uuid::new_v4(),
        recorded_at_ms: t,
        coordinate: Coordinate { lon, lat: 24.7 },
        accuracy_m: 5.,
        speed_mps: None,
        heading_deg: None,
    }
}
fn batch(v: Uuid, f: Vec<Fix>) -> Batch {
    Batch {
        vehicle_id: v,
        fixes: f,
    }
}
#[tokio::test]
#[ignore = "requires disposable PostgreSQL in TEST_DATABASE_URL"]
async fn durable_quality_replay_isolation_ordering_spatial_and_retention() {
    let url = std::env::var("TEST_DATABASE_URL").expect("disposable database required");
    let store = PostgresStore::connect(&url, 8).await.unwrap();
    store.migrate().await.unwrap();
    store.telemetry_ready().await.unwrap();
    let (a, b) = (tenant(), tenant());
    let v = Uuid::new_v4();
    let now = now_ms();
    let f1 = fix(now - 10_000, 46.67);
    let f2 = fix(now - 9000, 46.67001);
    let result = store
        .ingest(a, batch(v, vec![f2.clone(), f1.clone()]), now)
        .await
        .unwrap();
    assert_eq!(result.latest.unwrap().record.fix.sample_id, f2.sample_id);
    assert_eq!(result.receipts[0].record.fix.sample_id, f2.sample_id);
    assert!(result
        .receipts
        .iter()
        .all(|r| r.created && r.record.disposition == Disposition::Published));
    let replay = store
        .ingest(a, batch(v, vec![f1.clone()]), now + 2 * MAX_REPORTED_AGE_MS)
        .await
        .unwrap();
    assert!(!replay.receipts[0].created);
    assert_eq!(replay.receipts[0].record.received_at_ms, now);
    // A conflict anywhere rolls back otherwise valid new records and the latest pointer.
    let f3 = fix(now - 8000, 46.67002);
    let mut conflict = f2.clone();
    conflict.accuracy_m = 6.;
    assert!(matches!(
        store
            .ingest(a, batch(v, vec![f3.clone(), conflict]), now)
            .await,
        Err(DomainError::Conflict)
    ));
    let mut conflict_later = f3.clone();
    conflict_later.recorded_at_ms = now - 6000;
    store
        .ingest(a, batch(v, vec![f3.clone()]), now)
        .await
        .unwrap();
    let f4 = fix(now - 7000, 46.67003);
    assert!(matches!(
        store
            .ingest(a, batch(v, vec![f4.clone(), conflict_later]), now)
            .await,
        Err(DomainError::Conflict)
    ));
    let latest = store.latest(a, v, now).await.unwrap().unwrap();
    assert_eq!(latest.record.fix, f3);
    assert!(store.latest(b, v, now).await.unwrap().is_none());
    assert!(
        store
            .ingest(b, batch(v, vec![f1.clone()]), now)
            .await
            .unwrap()
            .receipts[0]
            .created
    );
    let late = fix(now - 9500, 46.67001);
    let jump = fix(now - 5000, 47.0);
    let mut low = fix(now - 4000, 46.67003);
    low.accuracy_m = 200.;
    let result = store
        .ingest(a, batch(v, vec![jump, low, late]), now)
        .await
        .unwrap();
    assert_eq!(
        result
            .receipts
            .iter()
            .map(|r| r.record.disposition)
            .collect::<Vec<_>>(),
        vec![
            Disposition::ImplausibleJump,
            Disposition::LowAccuracy,
            Disposition::Historical
        ]
    );
    assert_eq!(result.latest.unwrap().record.fix, f3);
    // Parallel out-of-order inserts plus exact duplicate retries, all through the same DB.
    let fixes: Vec<_> = (0..20)
        .map(|i| fix(now - 3900 + i * 100, 46.67002))
        .collect();
    let newest = fixes.last().unwrap().clone();
    let mut tasks = tokio::task::JoinSet::new();
    for f in fixes.into_iter().rev() {
        let store = store.clone();
        tasks.spawn(async move { store.ingest(a, batch(v, vec![f]), now).await.unwrap() });
    }
    while let Some(r) = tasks.join_next().await {
        assert!(r.unwrap().receipts[0].created);
    }
    let shared = fix(now - 1000, 46.67002);
    let mut tasks = tokio::task::JoinSet::new();
    for _ in 0..8 {
        let store = store.clone();
        let f = shared.clone();
        tasks.spawn(async move { store.ingest(a, batch(v, vec![f]), now).await.unwrap() });
    }
    let mut created = 0;
    while let Some(r) = tasks.join_next().await {
        created += usize::from(r.unwrap().receipts[0].created);
    }
    assert_eq!(created, 1);
    assert_eq!(
        store.latest(a, v, now).await.unwrap().unwrap().record.fix,
        shared
    );
    assert!(newest.recorded_at_ms < shared.recorded_at_ms);
    // Paginate deterministic tuple cursor across all immutable arrival classifications.
    let mut q = HistoryQuery {
        from_ms: now - 20_000,
        to_ms: now + 1,
        limit: 3,
        after_sample_id: None,
        after_recorded_at_ms: None,
    };
    let mut seen = std::collections::HashSet::new();
    loop {
        let page = store.history(a, v, q).await.unwrap();
        for r in page.records {
            assert!(seen.insert(r.fix.sample_id));
        }
        if !page.has_more {
            break;
        }
        let c = page.next_after.unwrap();
        q.after_sample_id = Some(c.sample_id);
        q.after_recorded_at_ms = Some(c.recorded_at_ms);
    }
    assert_eq!(seen.len(), 27);
    assert!(!seen.contains(&f4.sample_id));
    let n = NearbyQuery {
        lon: 46.67002,
        lat: 24.7,
        radius_m: 50.,
        max_age_seconds: 30,
        limit: 10,
    };
    let result = store.nearby(a, n, now).await.unwrap();
    assert_eq!(result.locations.len(), 1);
    assert_eq!(result.locations[0].location.record.fix, shared);
    assert_eq!(
        store
            .nearby(tenant(), n, now)
            .await
            .unwrap()
            .locations
            .len(),
        0
    );
    assert_eq!(
        store
            .nearby(a, n, now + 31_000)
            .await
            .unwrap()
            .locations
            .len(),
        0
    );
    // Persistence across independently opened connection pools.
    let reopened = PostgresStore::connect(&url, 2).await.unwrap();
    assert_eq!(
        reopened
            .latest(a, v, now)
            .await
            .unwrap()
            .unwrap()
            .record
            .fix,
        shared
    );
    // Exercise bounded operator retention using an independent old fixture.
    let old_vehicle = Uuid::new_v4();
    let old_time = now - 8 * 86_400_000;
    store
        .ingest(a, batch(old_vehicle, vec![fix(old_time, 46.67)]), old_time)
        .await
        .unwrap();
    let pruned = store.prune_telemetry(7, 10_000).await.unwrap();
    assert!(pruned.deleted_samples >= 1 && pruned.cleared_locations >= 1);
    assert!(store.latest(a, old_vehicle, now).await.unwrap().is_none());
    assert!(store
        .history(
            a,
            old_vehicle,
            HistoryQuery {
                from_ms: old_time - 1,
                to_ms: old_time + 1,
                limit: 10,
                after_sample_id: None,
                after_recorded_at_ms: None
            }
        )
        .await
        .unwrap()
        .records
        .is_empty());
    assert_eq!(
        store.latest(a, v, now).await.unwrap().unwrap().record.fix,
        shared
    );
    reopened.close().await;
    store.close().await;
}
