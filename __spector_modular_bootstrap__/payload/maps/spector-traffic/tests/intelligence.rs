use anyhow::Result;
use spector_core::TenantId;
use spector_map_data::Catalog;
use spector_road_graph::{
    build,
    model::{BuildLimits, Direction},
    RoadGraph,
};
use spector_telemetry::{classify, Coordinate, Disposition, Fix, Record};
use spector_traffic::*;
use std::path::PathBuf;
use uuid::Uuid;

const NOW: i64 = 1_800_000_000_000;
fn graph() -> Result<TrafficGraph> {
    let temp = tempfile::tempdir()?;
    let c = Catalog::new(temp.path());
    c.sync(
        &PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../maps/examples/road-graph/manifest.json"),
        true,
    )?;
    let a = build(
        &c.open("saudi-synthetic", Some("v1"))?,
        "osm",
        BuildLimits::default(),
    )?;
    TrafficGraph::new(RoadGraph::new(a)?)
}
fn tenant() -> TenantId {
    TenantId::new(Uuid::new_v4()).unwrap()
}
fn edge(g: &TrafficGraph, way: i64, dir: Direction) -> u32 {
    g.graph()
        .artifact()
        .edges
        .iter()
        .position(|e| e.osm_way == way && e.direction == dir)
        .unwrap() as u32
}
fn record(v: Uuid, t: i64, lon: f64, lat: f64) -> Record {
    classify(
        v,
        Fix {
            sample_id: Uuid::new_v4(),
            recorded_at_ms: t,
            coordinate: Coordinate { lon, lat },
            accuracy_m: 3.,
            speed_mps: Some(99.),
            heading_deg: None,
        },
        t + 100,
        None,
    )
}
fn pair(v: Uuid, dt_ms: i64, a: f64, b: f64) -> Vec<Record> {
    vec![
        record(v, NOW - 100_000, a, 24.7),
        record(v, NOW - 100_000 + dt_ms, b, 24.7),
    ]
}
fn slice(s: &Snapshot) -> SnapshotSlice {
    SnapshotSlice {
        meta: s.meta().clone(),
        observations: s.observations().clone(),
    }
}
#[test]
fn median_per_vehicle_not_per_fix_and_no_raw_identifiers() -> Result<()> {
    let g = graph()?;
    let id = edge(&g, 100, Direction::Forward);
    let noisy = Uuid::new_v4();
    let mut rows = Vec::new();
    // One chatty vehicle contributes four slow pairs; it does NOT outvote others.
    for i in 0..=4 {
        rows.push(record(
            noisy,
            NOW - 100_000 + 15_000 * i,
            46.67016 + i as f64 * 0.00016,
            24.7,
        ));
    }
    rows.extend(pair(Uuid::new_v4(), 10_000, 46.6702, 46.6708));
    rows.extend(pair(Uuid::new_v4(), 8_000, 46.6702, 46.6708));
    let tenant = tenant();
    let s = g.build(tenant, NOW, rows.clone())?;
    rows.reverse();
    let reverse = g.build(tenant, NOW, rows)?;
    assert_eq!(s.meta(), reverse.meta());
    assert_eq!(s.observations(), reverse.observations());
    let o = &s.observations()[&id];
    assert_eq!(o.distinct_vehicles, 3);
    assert_eq!(o.sample_pairs, 6);
    assert!((21. ..23.).contains(&o.speed_kmh));
    let report = g.report(&[id], NOW, Some(slice(&s)))?;
    assert_eq!(report.edges[0].condition, Condition::Slow);
    assert_eq!(report.edges[0].speed_source, SpeedSource::FleetProbes);
    assert!(report.edges[0].full_edge_seconds > 15.);
    let json = serde_json::to_string(&report)?;
    assert!(
        !json.contains(&noisy.to_string())
            && !json.contains("vehicle_id")
            && !json.contains("coordinate")
    );
    Ok(())
}
#[test]
fn min_vehicles_direction_and_no_wrong_way() -> Result<()> {
    let g = graph()?;
    let f = edge(&g, 101, Direction::Forward);
    let r = edge(&g, 101, Direction::Reverse);
    let mut rows = Vec::new();
    for _ in 0..3 {
        rows.extend(pair(Uuid::new_v4(), 20_000, 46.6718, 46.6712));
    }
    for _ in 0..2 {
        rows.extend(pair(Uuid::new_v4(), 10_000, 46.6712, 46.6718));
    }
    for _ in 0..3 {
        rows.extend(pair(Uuid::new_v4(), 10_000, 46.6708, 46.6702));
    }
    let s = g.build(tenant(), NOW, rows)?;
    assert_eq!(s.observations().len(), 1);
    assert!(s.observations().contains_key(&r));
    let result = g.report(&[f, r], NOW, Some(slice(&s)))?;
    assert_eq!(result.edges[0].condition, Condition::Unknown);
    assert_eq!(result.edges[0].speed_source, SpeedSource::StaticBaseline);
    assert!(result.edges[1].observation.is_some());
    Ok(())
}
#[test]
fn ambiguous_bridge_crossing_and_multiedge_are_not_guessed() -> Result<()> {
    let g = graph()?;
    let mut rows = Vec::new();
    for _ in 0..3 {
        let v = Uuid::new_v4();
        rows.extend(pair(v, 20_000, 46.6708, 46.6712)); // different graph segments
        let b = Uuid::new_v4();
        // Bridge and surface roads overlap at crossing.
        rows.push(record(b, NOW - 70_000, 46.671, 24.6998));
        rows.push(record(b, NOW - 60_000, 46.671, 24.7002));
        rows.extend(pair(Uuid::new_v4(), 10_000, 46.6707, 46.67099)); // junction endpoint
    }
    let s = g.build(tenant(), NOW, rows)?;
    assert_eq!(s.meta().eligible_pairs, 0);
    assert!(s.observations().is_empty());
    Ok(())
}
#[test]
fn rejected_fixes_duplicate_times_jitter_and_late_receipts_break_continuity() -> Result<()> {
    let g = graph()?;
    let mut rows = Vec::new();
    for _ in 0..3 {
        let v = Uuid::new_v4();
        let mut p = pair(v, 20_000, 46.6702, 46.6708);
        let mut bad = record(v, NOW - 90_000, 46.6705, 24.7);
        bad.disposition = Disposition::ImplausibleJump;
        p.push(bad);
        rows.extend(p);
        let v = Uuid::new_v4();
        let mut p = pair(v, 20_000, 46.6702, 46.6708);
        p.push(record(v, NOW - 100_000, 46.67021, 24.7));
        rows.extend(p);
        rows.extend(pair(Uuid::new_v4(), 2_000, 46.6702, 46.67021));
        rows.extend(pair(Uuid::new_v4(), 1_000, 46.6702, 46.6708));
        let v = Uuid::new_v4();
        let mut p = pair(v, 20_000, 46.6702, 46.6708);
        p[0].fix.recorded_at_ms = NOW - 200_000;
        rows.extend(p);
        let v = Uuid::new_v4();
        let mut p = pair(v, 20_000, 46.6702, 46.6708);
        p[0].fix.recorded_at_ms = NOW - 145_000;
        p[0].received_at_ms = NOW; // 145 s delayed; pair interval otherwise valid
        rows.extend(p);
    }
    let s = g.build(tenant(), NOW, rows)?;
    assert_eq!(s.meta().eligible_pairs, 0);
    Ok(())
}
#[test]
fn fallback_expiry_future_hash_bounds_and_speed_cap() -> Result<()> {
    let g = graph()?;
    let id = edge(&g, 100, Direction::Forward);
    let rows = (0..3)
        .flat_map(|_| pair(Uuid::new_v4(), 2_000, 46.6702, 46.6708))
        .collect();
    let s = g.build(tenant(), NOW, rows)?;
    let fresh = g.report(&[id], NOW, Some(slice(&s)))?;
    assert_eq!(fresh.snapshot_status, SnapshotStatus::Fresh);
    let e = &fresh.edges[0];
    assert_eq!(e.condition, Condition::NearBaseline);
    assert!(e.observation.as_ref().unwrap().speed_kmh > e.baseline_speed_kmh);
    assert_eq!(e.effective_speed_kmh, e.baseline_speed_kmh);
    for (now, status) in [
        (NOW - 1, SnapshotStatus::NotYetValid),
        (NOW + TTL_MS, SnapshotStatus::Expired),
    ] {
        let report = g.report(&[id], now, Some(slice(&s)))?;
        assert_eq!(report.snapshot_status, status);
        let e = &report.edges[0];
        assert!(e.observation.is_none());
        assert_eq!(e.speed_source, SpeedSource::StaticBaseline);
        assert_eq!(e.condition, Condition::Unknown);
    }
    assert_eq!(
        g.report(&[id], NOW, None)?.snapshot_status,
        SnapshotStatus::Missing
    );
    let mut corrupt = slice(&s);
    corrupt.meta.graph_sha256 = "0".repeat(64);
    assert!(g.report(&[id], NOW, Some(corrupt)).is_err());
    let mut corrupt = slice(&s);
    corrupt.observations.get_mut(&id).unwrap().distinct_vehicles = 2;
    assert!(g.report(&[id], NOW, Some(corrupt)).is_err());
    assert!(g.report(&[id, id], NOW, None).is_err());
    assert!(g.report(&[u32::MAX], NOW, None).is_err());
    assert!(g.report(&[id; 101], NOW, None).is_err());
    Ok(())
}
#[test]
fn window_and_budget_fail_closed() -> Result<()> {
    let g = graph()?;
    let v = Uuid::new_v4();
    let r = record(v, NOW - WINDOW_MS, 46.6702, 24.7);
    assert!(g.build(tenant(), NOW, vec![r.clone()]).is_ok());
    assert!(g
        .build(tenant(), NOW, vec![r.clone(); MAX_INPUT + 1])
        .is_err());
    let mut late = r.clone();
    late.received_at_ms = NOW + 1;
    assert!(g.build(tenant(), NOW, vec![late]).is_err());
    let mut old = r;
    old.fix.recorded_at_ms -= 1;
    assert!(g.build(tenant(), NOW, vec![old]).is_err());
    assert!(g.build(tenant(), i64::MAX, vec![]).is_err());
    Ok(())
}
