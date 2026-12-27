use spector_telemetry::*;
use uuid::Uuid;
const NOW: i64 = 1_800_000_000_000;
fn fix(t: i64, lon: f64, lat: f64) -> Fix {
    Fix {
        sample_id: Uuid::new_v4(),
        recorded_at_ms: t,
        coordinate: Coordinate { lon, lat },
        accuracy_m: 5.,
        speed_mps: None,
        heading_deg: None,
    }
}
fn record(t: i64, lon: f64, lat: f64) -> Record {
    classify(Uuid::new_v4(), fix(t, lon, lat), NOW, None)
}
#[test]
fn validation_of_saudi_envelope_time_and_finite_numbers() {
    let mut f = fix(NOW, 46.67, 24.70);
    assert!(f.validate().is_ok());
    f.coordinate.lon = 60.;
    assert!(f.validate().is_err());
    f.coordinate.lon = 46.67;
    f.accuracy_m = f64::NAN;
    assert!(f.validate().is_err());
    f.accuracy_m = 4.;
    f.heading_deg = Some(360.);
    assert!(f.validate().is_err());
    f.heading_deg = Some(359.99);
    f.speed_mps = Some(f64::INFINITY);
    assert!(f.validate().is_err());
    f.speed_mps = None;
    f.recorded_at_ms = NOW + MAX_FUTURE_MS;
    assert!(f.validate_time(NOW).is_ok());
    f.recorded_at_ms += 1;
    assert!(f.validate_time(NOW).is_err());
    f.recorded_at_ms = NOW - MAX_REPORTED_AGE_MS;
    assert!(f.validate_time(NOW).is_ok());
    f.recorded_at_ms -= 1;
    assert!(f.validate_time(NOW).is_err());
}
#[test]
fn batch_order_and_duplicate_ids() {
    let a = fix(NOW - 2000, 46.67, 24.7);
    let b = fix(NOW - 1000, 46.67, 24.7);
    let mut batch = Batch {
        vehicle_id: Uuid::new_v4(),
        fixes: vec![b.clone(), a.clone()],
    };
    assert!(batch.validate().is_ok());
    assert_eq!(batch.chronological_order(), vec![1, 0]);
    batch.fixes.push(a);
    assert!(batch.validate().is_err());
    batch.fixes = vec![b; MAX_BATCH + 1];
    assert!(batch.validate().is_err());
}
#[test]
fn movement_filter_preserves_real_fix_and_recovers_after_disconnect() {
    let a = record(NOW - 2000, 46.67, 24.7);
    let b = classify(a.vehicle_id, fix(NOW - 1000, 46.6701, 24.7), NOW, Some(&a));
    assert_eq!(b.disposition, Disposition::Published);
    // At ~10m, accuracy radii may cover the entire change.
    let c = classify(a.vehicle_id, fix(NOW, 46.8, 24.7), NOW, Some(&b));
    assert_eq!(c.disposition, Disposition::ImplausibleJump);
    assert_eq!(c.fix.coordinate.lon, 46.8);
    let mut low = fix(NOW, 46.6701, 24.7);
    low.accuracy_m = 51.;
    assert_eq!(
        classify(a.vehicle_id, low, NOW, Some(&b)).disposition,
        Disposition::LowAccuracy
    );
    assert_eq!(
        classify(a.vehicle_id, fix(NOW - 1000, 46.67, 24.7), NOW, Some(&b)).disposition,
        Disposition::Historical
    );
    assert_eq!(
        classify(a.vehicle_id, fix(NOW - 2000, 46.67, 24.7), NOW, Some(&b)).disposition,
        Disposition::Historical
    );
    let resumed = classify(
        a.vehicle_id,
        fix(NOW + 601_000, 46.8, 24.7),
        NOW + 601_000,
        Some(&b),
    );
    assert_eq!(resumed.disposition, Disposition::Published);
    assert_eq!(resumed.inferred_speed_mps, None);
    let older = record(NOW - 4000, 46.67, 24.7);
    let moving = classify(older.vehicle_id, fix(NOW, 46.6709, 24.7), NOW, Some(&older));
    assert_eq!(moving.disposition, Disposition::Published);
    assert!((20. ..25.).contains(&moving.inferred_speed_mps.unwrap()));
}
#[test]
fn freshness_uses_device_time_not_receive_time() {
    for (age, expected) in [
        (0, Freshness::Fresh),
        (FRESH_MS, Freshness::Fresh),
        (FRESH_MS + 1, Freshness::Delayed),
        (STALE_MS, Freshness::Delayed),
        (STALE_MS + 1, Freshness::Stale),
    ] {
        let loc = Location::at(record(NOW - age, 46.67, 24.7), NOW);
        assert_eq!(loc.age_ms, age);
        assert_eq!(loc.freshness, expected);
    }
    assert_eq!(Location::at(record(NOW + 5000, 46.67, 24.7), NOW).age_ms, 0);
}
#[test]
fn nearby_exact_ranking_filters_rectangle_and_stale_and_overflow() {
    let q = NearbyQuery {
        lon: 46.67,
        lat: 24.7,
        radius_m: 1000.,
        max_age_seconds: 30,
        limit: 5,
    };
    let closest = record(NOW - 1000, 46.6701, 24.7);
    let farther = record(NOW - 1000, 46.674, 24.7);
    // Inside the conservative rectangle, outside the actual radius.
    let corner = record(NOW - 1000, 46.680, 24.709);
    let stale = record(NOW - 31_000, 46.67, 24.7);
    let invalid = classify(
        Uuid::new_v4(),
        {
            let mut f = fix(NOW - 100, 46.67, 24.7);
            f.accuracy_m = 100.;
            f
        },
        NOW,
        None,
    );
    let r = rank_nearby(
        q,
        NOW,
        vec![farther.clone(), corner, stale, closest.clone(), invalid],
    )
    .unwrap();
    assert_eq!(r.locations.len(), 2);
    assert_eq!(
        r.locations[0].location.record.vehicle_id,
        closest.vehicle_id
    );
    assert_eq!(
        r.locations[1].location.record.vehicle_id,
        farther.vehicle_id
    );
    assert!(rank_nearby(q, NOW, vec![closest; MAX_NEARBY_CANDIDATES + 1]).is_err());
}
#[test]
fn history_pagination_and_bounds() {
    let v = Uuid::new_v4();
    let mut q = HistoryQuery {
        from_ms: NOW - 1000,
        to_ms: NOW,
        limit: 1,
        after_recorded_at_ms: None,
        after_sample_id: None,
    };
    assert!(q.validate(v).is_ok());
    q.after_recorded_at_ms = Some(NOW - 500);
    assert!(q.validate(v).is_err());
    q.after_sample_id = Some(Uuid::new_v4());
    assert!(q.validate(v).is_ok());
    q.to_ms = NOW - MAX_REPORTED_AGE_MS;
    assert!(q.validate(v).is_err());
}
#[test]
fn existing_road_graph_supplies_candidates_with_release_hash() {
    let temp = tempfile::tempdir().unwrap();
    let c = spector_map_data::Catalog::new(temp.path());
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../maps/examples/road-graph/manifest.json");
    c.sync(&path, true).unwrap();
    let artifact = spector_road_graph::build(
        &c.open("saudi-synthetic", Some("v1")).unwrap(),
        "osm",
        spector_road_graph::model::BuildLimits::default(),
    )
    .unwrap();
    let graph = spector_road_graph::RoadGraph::new(artifact).unwrap();
    let look = RoadLookup::new(&graph).unwrap();
    let endpoint = graph.artifact().nodes[graph.artifact().edges[0].from as usize].coordinate;
    let r = record(NOW, endpoint.lon, endpoint.lat);
    let candidates = look.candidates(&r).unwrap();
    assert!(!candidates.candidates.is_empty());
    assert_eq!(candidates.sample_id, r.fix.sample_id);
    assert_eq!(
        candidates.graph_sha256,
        spector_road_graph::storage::fingerprint(graph.artifact()).unwrap()
    );
}
