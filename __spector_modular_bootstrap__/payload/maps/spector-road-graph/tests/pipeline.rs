use anyhow::{Context, Result};
use spector_map_data::Catalog;
use spector_road_graph::{
    build,
    model::{Artifact, BuildLimits, Coordinate, Direction},
    storage, RoadGraph,
};
use std::path::PathBuf;
fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../maps/examples/road-graph/manifest.json")
}
fn create() -> Result<(tempfile::TempDir, Catalog, Artifact)> {
    let temp = tempfile::tempdir()?;
    let c = Catalog::new(temp.path().join("maps"));
    c.sync(&fixture(), true)?;
    let a = build(
        &c.open("saudi-synthetic", Some("v1"))?,
        "osm",
        BuildLimits::default(),
    )?;
    Ok((temp, c, a))
}
fn find(a: &Artifact, way: i64, segment: u32, direction: Direction) -> u32 {
    a.edges
        .iter()
        .position(|e| e.osm_way == way && e.segment == segment && e.direction == direction)
        .unwrap_or_else(|| panic!("missing {way}/{segment}/{direction:?}")) as u32
}
#[test]
fn direction_access_speed_and_topology() -> Result<()> {
    let (_temp, _, a) = create()?;
    use Direction::{Forward, Reverse};
    let g = RoadGraph::new(a.clone())?;
    assert_eq!(a.edges.iter().filter(|e| e.osm_way == 100).count(), 1);
    assert_eq!(a.edges.iter().filter(|e| e.osm_way == 103).count(), 1);
    assert_eq!(
        a.edges.iter().find(|e| e.osm_way == 103).unwrap().direction,
        Reverse
    );
    assert_eq!(a.edges.iter().filter(|e| e.osm_way == 104).count(), 1);
    assert_eq!(
        a.edges.iter().find(|e| e.osm_way == 104).unwrap().direction,
        Forward
    );
    assert!(a
        .edges
        .iter()
        .all(|e| ![105, 106, 107, 109, 110, 114, 115, 125, 126, 140].contains(&e.osm_way)));
    assert_eq!(a.edges.iter().filter(|e| e.osm_way == 111).count(), 3);
    assert!(a
        .edges
        .iter()
        .filter(|e| e.osm_way == 111)
        .all(|e| e.direction == Forward && e.roundabout));
    assert_eq!(a.edges.iter().filter(|e| e.osm_way == 112).count(), 1);
    assert_eq!(a.edges.iter().filter(|e| e.osm_way == 113).count(), 2);
    let e = &a.edges[find(&a, 100, 0, Forward) as usize];
    assert_eq!(e.name_ar.as_deref(), Some("طريق تجريبي"));
    assert_eq!(e.lanes, Some(2));
    assert_eq!(e.posted_speed_kmh, Some(80.0));
    assert_eq!(e.baseline_speed_kmh, 55.0);
    assert!((100.0..=102.0).contains(&e.length_m));
    let e = &a.edges[find(&a, 101, 0, Reverse) as usize];
    assert!((e.posted_speed_kmh.unwrap() - 48.28032).abs() < 0.0001);
    assert!(a.nodes[g.node_index(2).unwrap() as usize].traffic_signal);
    // Same geographic crossing but not the same OSM node; grade-separated roads cannot connect.
    assert!(g
        .outgoing(g.node_index(2).unwrap())?
        .all(|(_, e)| e.osm_way != 108));
    assert!(a
        .edges
        .iter()
        .filter(|e| e.osm_way == 108)
        .all(|e| e.bridge));
    assert!(a.stats.weak_components > 1);
    assert_eq!(a.stats.quarantined_restrictions, 1);
    assert_eq!(a.stats.unresolved_restrictions, 1);
    assert_eq!(a.stats.quarantined_ways, 3);
    assert_eq!(a.stats.excluded_missing_nodes, 1);
    assert_eq!(a.stats.blocked_segments, 2);
    assert_eq!(a.stats.compiled_via_way_relations, 1);
    let path = &a.path_restrictions[0];
    assert_eq!(
        path.edges
            .iter()
            .map(|i| a.edges[*i as usize].osm_way)
            .collect::<Vec<_>>(),
        vec![120, 121, 122]
    );
    let history = g.advance_restrictions(0, path.edges[0]).unwrap();
    let history = g.advance_restrictions(history, path.edges[1]).unwrap();
    assert!(g.advance_restrictions(history, path.edges[2]).is_none());
    assert!(g.advance_restrictions(0, path.edges[2]).is_some());
    Ok(())
}
#[test]
fn explicit_turn_restrictions_and_modes() -> Result<()> {
    let (_temp, _, a) = create()?;
    use Direction::{Forward, Reverse};
    let g = RoadGraph::new(a.clone())?;
    let in100 = find(&a, 100, 0, Forward);
    let out101 = find(&a, 101, 0, Forward);
    let out102 = find(&a, 102, 0, Forward);
    assert!(g.turn_allowed(in100, out101)); // taxi exception
    assert!(!g.turn_allowed(in100, out102)); // no_left_turn
    let in103 = find(&a, 103, 0, Reverse);
    assert!(g.turn_allowed(in103, out101));
    assert!(!g.turn_allowed(in103, out102)); // only_right_turn
    assert!(!g.turn_allowed(out101, find(&a, 101, 0, Reverse))); // true same-segment U-turn
    assert!(g.turn_allowed(out101, find(&a, 104, 0, Forward)));
    assert!(!g.turn_allowed(find(&a, 130, 0, Forward), find(&a, 132, 0, Forward)));
    assert!(!g.turn_allowed(find(&a, 131, 0, Forward), find(&a, 132, 0, Forward)));
    assert!(g.turn_allowed(find(&a, 133, 0, Reverse), find(&a, 132, 0, Forward))); // hgv-only ignored
                                                                                   // The only target way is reversible and excluded, so the reverse alternative is blocked.
    assert!(!g.turn_allowed(find(&a, 113, 0, Forward), find(&a, 113, 0, Reverse)));
    assert!(!g.turn_allowed(in100, 999_999));
    assert!(!g.turn_allowed(in100, find(&a, 108, 0, Forward)));
    Ok(())
}
#[test]
fn nearest_directed_road_and_bounded_query() -> Result<()> {
    let (_temp, _, a) = create()?;
    let g = RoadGraph::new(a)?;
    let candidates = g.snap(Coordinate::new(46.6705, 24.70005)?, 50.0, 5)?;
    let p = candidates.first().context("expected snap")?;
    assert_eq!(p.osm_way, 100);
    assert!((4.0..7.0).contains(&p.distance_m));
    assert!((0.49..0.51).contains(&p.fraction));
    assert_eq!(p.direction, Direction::Forward);
    assert!(g.snap(Coordinate::new(47.0, 25.0)?, 10.0, 5)?.is_empty());
    assert!(g.snap(Coordinate::new(46.67, 24.7)?, 5001.0, 5).is_err());
    assert!(g.snap(Coordinate::new(0.0, 0.0)?, 50.0, 5).is_err());
    assert!(Coordinate::new(f64::NAN, 24.7).is_err());
    Ok(())
}
#[test]
fn immutable_artifact_checksum_determinism_and_validation() -> Result<()> {
    let (temp, c, a) = create()?;
    let next = build(
        &c.open("saudi-synthetic", Some("v1"))?,
        "osm",
        BuildLimits::default(),
    )?;
    assert_eq!(a, next);
    let path = temp.path().join("graph.json");
    let checksum = storage::save(&a, &path)?;
    assert_eq!(checksum.len(), 64);
    assert_eq!(&a, storage::load(&path)?.artifact());
    let z = temp.path().join("graph.zst");
    assert_eq!(checksum, storage::save(&a, &z)?);
    assert_eq!(&a, storage::load(&z)?.artifact());
    assert!(storage::save(&a, &z).is_err());
    let mut corrupt = std::fs::read(&z)?;
    corrupt.truncate(corrupt.len() / 2);
    std::fs::write(&z, corrupt)?;
    assert!(storage::load(&z).is_err());
    assert!(storage::save(&a, &path).is_err());
    let mut invalid = a.clone();
    invalid.edges[0].to = u32::MAX;
    assert!(RoadGraph::new(invalid).is_err());
    let mut v: serde_json::Value = serde_json::from_slice(&std::fs::read(&path)?)?;
    v["graph"]["edges"][0]["length_m"] = serde_json::json!(999.0);
    std::fs::write(&path, serde_json::to_vec(&v)?)?;
    assert!(storage::load(&path).is_err());
    Ok(())
}
#[test]
fn resource_budgets_and_unknown_dataset() -> Result<()> {
    let (_temp, c, _) = create()?;
    let s = c.open("saudi-synthetic", Some("v1"))?;
    let tiny = BuildLimits {
        max_source_nodes: 2,
        ..BuildLimits::default()
    };
    assert!(build(&s, "osm", tiny).is_err());
    let tiny = BuildLimits {
        max_edges: 2,
        ..BuildLimits::default()
    };
    assert!(build(&s, "osm", tiny).is_err());
    let tiny = BuildLimits {
        max_turns: 0,
        ..BuildLimits::default()
    };
    assert!(build(&s, "osm", tiny).is_err());
    assert!(build(&s, "other", BuildLimits::default()).is_err());
    Ok(())
}
