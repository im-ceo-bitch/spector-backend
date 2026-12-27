use spector_core::TenantId;
use spector_map_data::Catalog;
use spector_road_graph::{build, model::BuildLimits, RoadGraph};
use spector_storage::PostgresStore;
use spector_telemetry::{now_ms, Batch, Coordinate, Fix, TelemetryStore};
use spector_traffic::{SnapshotStatus, SpeedSource, TrafficGraph, TrafficStore};
use std::path::PathBuf;
use uuid::Uuid;

fn tenant() -> TenantId {
    TenantId::new(Uuid::new_v4()).unwrap()
}
fn graph() -> TrafficGraph {
    let temp = tempfile::tempdir().unwrap();
    let c = Catalog::new(temp.path());
    c.sync(
        &PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../maps/examples/road-graph/manifest.json"),
        true,
    )
    .unwrap();
    let a = build(
        &c.open("saudi-synthetic", Some("v1")).unwrap(),
        "osm",
        BuildLimits::default(),
    )
    .unwrap();
    TrafficGraph::new(RoadGraph::new(a).unwrap()).unwrap()
}
fn fix(t: i64, lon: f64) -> Fix {
    Fix {
        sample_id: Uuid::new_v4(),
        recorded_at_ms: t,
        coordinate: Coordinate { lon, lat: 24.7 },
        accuracy_m: 3.,
        speed_mps: None,
        heading_deg: None,
    }
}
#[tokio::test]
#[ignore = "requires disposable PostgreSQL in TEST_DATABASE_URL"]
async fn tenant_window_atomic_replacement_and_no_rollback() {
    let store = PostgresStore::connect(&std::env::var("TEST_DATABASE_URL").unwrap(), 8)
        .await
        .unwrap();
    store.migrate().await.unwrap();
    store.traffic_ready().await.unwrap();
    let g = graph();
    let id = g
        .graph()
        .artifact()
        .edges
        .iter()
        .position(|e| e.osm_way == 100)
        .unwrap() as u32;
    let a = tenant();
    let b = tenant();
    let now = now_ms();
    for i in 0..3 {
        let vehicle_id = Uuid::new_v4();
        let batch = Batch {
            vehicle_id,
            fixes: vec![fix(now - 20_000, 46.6702), fix(now - 10_000, 46.6708)],
        };
        store.ingest(a, batch.clone(), now - 1).await.unwrap();
        if i < 2 {
            store.ingest(b, batch, now - 1).await.unwrap();
        }
    }
    // Future receipt and outside-window rows must not enter the cut.
    store
        .ingest(
            a,
            Batch {
                vehicle_id: Uuid::new_v4(),
                fixes: vec![fix(now - 30_000, 46.6702)],
            },
            now + 1,
        )
        .await
        .unwrap();
    store
        .ingest(
            a,
            Batch {
                vehicle_id: Uuid::new_v4(),
                fixes: vec![fix(now - 400_000, 46.6702)],
            },
            now - 1,
        )
        .await
        .unwrap();
    let rows = store.traffic_records(a, now).await.unwrap();
    assert_eq!(rows.len(), 6);
    let s = g.build(a, now, rows).unwrap();
    let other = g
        .build(b, now, store.traffic_records(b, now).await.unwrap())
        .unwrap();
    assert_eq!(other.meta().input_records, 4);
    assert!(store.publish_traffic(&s).await.unwrap());
    assert!(!store.publish_traffic(&s).await.unwrap());
    assert!(store.publish_traffic(&other).await.unwrap());
    let read = store
        .traffic_read(a, g.sha(), &[id])
        .await
        .unwrap()
        .unwrap();
    assert_eq!(read.meta, s.meta().clone());
    assert_eq!(read.observations[&id], s.observations()[&id]);
    let report = g.report(&[id], now, Some(read)).unwrap();
    assert_eq!(report.edges[0].speed_source, SpeedSource::FleetProbes);
    assert!(store
        .traffic_read(b, g.sha(), &[id])
        .await
        .unwrap()
        .unwrap()
        .observations
        .is_empty());
    assert!(store
        .traffic_read(tenant(), g.sha(), &[id])
        .await
        .unwrap()
        .is_none());
    assert!(store
        .traffic_read(a, &"0".repeat(64), &[id])
        .await
        .unwrap()
        .is_none());
    assert!(store
        .traffic_read(a, g.sha(), &[])
        .await
        .unwrap()
        .unwrap()
        .observations
        .is_empty());
    // Complete graph generation for ETA, in the same tenant-specific read.
    let generation = store.traffic_generation(a, g.sha()).await.unwrap().unwrap();
    assert_eq!(generation.meta, s.meta().clone());
    assert_eq!(generation.observations.len(), s.observations().len());
    assert!(
        (generation.observations[&id].speed_kmh - s.observations()[&id].speed_kmh).abs() < 1e-9
    );
    assert!(store
        .traffic_generation(b, g.sha())
        .await
        .unwrap()
        .unwrap()
        .observations
        .is_empty());
    assert!(store
        .traffic_generation(tenant(), g.sha())
        .await
        .unwrap()
        .is_none());
    assert!(store
        .traffic_generation(a, &"0".repeat(64))
        .await
        .unwrap()
        .is_none());
    // New empty window explicitly clears prior edge rows, old builder cannot roll it back.
    let new = g.build(a, now + 301_000, vec![]).unwrap();
    assert!(store.publish_traffic(&new).await.unwrap());
    assert!(!store.publish_traffic(&s).await.unwrap());
    let read = store
        .traffic_read(a, g.sha(), &[id])
        .await
        .unwrap()
        .unwrap();
    assert_eq!(read.meta.as_of_ms, now + 301_000);
    assert!(read.observations.is_empty());
    assert_eq!(
        g.report(&[id], now + 301_000, Some(read))
            .unwrap()
            .snapshot_status,
        SnapshotStatus::Fresh
    );
    // Parallel writers must converge on monotonically newest window.
    let next = g.build(a, now + 301_001, vec![]).unwrap();
    let newest = g.build(a, now + 301_002, vec![]).unwrap();
    let (x, y) = tokio::join!(store.publish_traffic(&next), store.publish_traffic(&newest));
    assert!(y.unwrap());
    let _ = x.unwrap();
    assert_eq!(
        store
            .traffic_read(a, g.sha(), &[])
            .await
            .unwrap()
            .unwrap()
            .meta
            .as_of_ms,
        now + 301_002
    );
    store.close().await;
}
