use anyhow::Result;
use sha2::{Digest, Sha256};
use spector_map_data::Catalog;
use spector_road_graph::{
    build,
    model::{BuildLimits, Coordinate},
    storage, RoadGraph,
};
use spector_route_matrix::spatial::{
    Anchor, AnchorRef, DataMode, MembershipKind, RoadTimeRequest, Scope, SpatialEngine,
    SupplyStatus, VehicleFix, Zone, ZoneCatalog, ZoneCell, ZoneMatrixRequest,
};
use std::path::PathBuf;
use std::sync::Arc;

fn c(lon: f64, lat: f64) -> Coordinate {
    Coordinate { lon, lat }
}
const B: [f64; 4] = [46.66, 24.69, 46.69, 24.71];
fn rect(x: f64, y: f64, xx: f64, yy: f64) -> Vec<Coordinate> {
    vec![c(x, y), c(xx, y), c(xx, yy), c(x, yy), c(x, y)]
}
fn fixture() -> Result<RoadGraph> {
    let dir = tempfile::tempdir()?;
    let catalog = Catalog::new(dir.path().join("maps"));
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../maps/examples/road-graph/manifest.json");
    catalog.sync(&manifest, true)?;
    RoadGraph::new(build(
        &catalog.open("saudi-synthetic", Some("v1"))?,
        "osm",
        BuildLimits::default(),
    )?)
}
fn data(graph: &RoadGraph) -> Result<ZoneCatalog> {
    let zone = |id: &str, rings: Vec<Vec<Coordinate>>, node: i64| Zone {
        id: id.into(),
        layer: "synthetic-grid".into(),
        rings,
        anchors: vec![Anchor {
            id: "a".into(),
            osm_node_id: node,
        }],
    };
    Ok(ZoneCatalog {
        schema_version: 1,
        graph_sha256: storage::fingerprint(graph.artifact())?,
        region: graph.artifact().source.region.clone(),
        map_release: graph.artifact().source.map_release.clone(),
        zone_release: "test-v1".into(),
        bounds: B,
        zones: vec![
            zone("west", vec![rect(46.669, 24.698, 46.6715, 24.702)], 1),
            zone("east", vec![rect(46.6715, 24.698, 46.6735, 24.702)], 6),
            zone("island", vec![rect(46.6708, 24.6993, 46.6712, 24.6997)], 10),
            Zone {
                id: "overlay".into(),
                layer: "synthetic-operator".into(),
                rings: vec![
                    rect(46.669, 24.698, 46.674, 24.702),
                    rect(46.6723, 24.699, 46.6727, 24.701),
                ],
                anchors: vec![],
            },
        ],
    })
}
fn encoded(d: &ZoneCatalog) -> Result<(Vec<u8>, String)> {
    let bytes = serde_json::to_vec(d)?;
    let sha = format!("{:x}", Sha256::digest(&bytes));
    Ok((bytes, sha))
}
fn anchor(id: &str) -> AnchorRef {
    AnchorRef {
        zone_id: id.into(),
        anchor_id: "a".into(),
    }
}

#[test]
fn lookup_preserves_boundary_overlap_and_holes() -> Result<()> {
    let graph = fixture()?;
    let (bytes, sha) = encoded(&data(&graph)?)?;
    let engine = SpatialEngine::load(&graph, &bytes, &sha, B)?;
    let x = engine.lookup(c(46.6715, 24.700))?;
    assert_eq!(
        x.memberships
            .iter()
            .filter(|m| m.kind == MembershipKind::Boundary)
            .count(),
        2
    );
    assert_eq!(
        x.memberships
            .iter()
            .filter(|m| m.kind == MembershipKind::Interior)
            .count(),
        1
    );
    assert!(!engine
        .lookup(c(46.6725, 24.700))?
        .memberships
        .iter()
        .any(|m| m.zone_id == "overlay"));
    assert!(!engine.lookup(c(46.9, 24.7))?.within_bounds);
    assert!(engine.lookup(c(46.665, 24.7))?.memberships.is_empty());
    Ok(())
}

#[test]
fn invalid_release_geometry_anchor_and_hash_fail_closed() -> Result<()> {
    let graph = fixture()?;
    let mut d = data(&graph)?;
    let (bytes, sha) = encoded(&d)?;
    let mut altered = bytes.clone();
    altered.push(b' ');
    assert!(SpatialEngine::load(&graph, &altered, &sha, B).is_err());
    assert!(SpatialEngine::load(&graph, &bytes, &sha, [46.65, 24.69, 46.69, 24.71]).is_err());
    d.graph_sha256 = "0".repeat(64);
    let (bytes, sha) = encoded(&d)?;
    assert!(SpatialEngine::load(&graph, &bytes, &sha, B).is_err());
    d = data(&graph)?;
    d.zones[0].anchors[0].osm_node_id = 99999;
    let (bytes, sha) = encoded(&d)?;
    assert!(SpatialEngine::load(&graph, &bytes, &sha, B).is_err());
    d = data(&graph)?;
    d.zones[0].rings[0] = vec![
        c(46.669, 24.698),
        c(46.6715, 24.702),
        c(46.669, 24.702),
        c(46.6715, 24.698),
        c(46.669, 24.698),
    ];
    let (bytes, sha) = encoded(&d)?;
    assert!(SpatialEngine::load(&graph, &bytes, &sha, B).is_err());
    Ok(())
}

#[test]
fn directed_anchors_do_not_imply_zone_connectivity() -> Result<()> {
    let graph = fixture()?;
    let (bytes, sha) = encoded(&data(&graph)?)?;
    let engine = SpatialEngine::load(&graph, &bytes, &sha, B)?;
    let ids = vec![anchor("west"), anchor("east"), anchor("island")];
    let mut req = ZoneMatrixRequest {
        pin: engine.pin().clone(),
        origins: ids.clone(),
        destinations: ids,
        avoid_tolls: false,
    };
    let m = engine.zone_matrix(req.clone())?;
    assert!(matches!(&m.rows[0][1], ZoneCell::Reachable { .. }));
    assert!(matches!(&m.rows[1][0], ZoneCell::NoRouteUnderSnapPolicy));
    assert!(matches!(&m.rows[2][0], ZoneCell::NoRouteUnderSnapPolicy));
    assert!(!m.zone_wide_reachability_verified);
    req.pin.zone_release = "wrong".into();
    assert!(engine.zone_matrix(req).is_err());
    Ok(())
}

#[test]
fn spatial_pruning_skips_only_proven_disconnections_and_preserves_budget_errors() -> Result<()> {
    use spector_routing::{
        model::{RouteOptions, SearchLimits},
        RouteError, Router, TargetCell,
    };
    let graph = fixture()?;
    let router = Router::new(&graph)?;
    let mut catalog = data(&graph)?;
    catalog.zones.push(Zone {
        id: "roundabout".into(),
        layer: "synthetic-grid".into(),
        rings: vec![rect(46.6737, 24.7007, 46.6743, 24.7013)],
        anchors: vec![Anchor {
            id: "a".into(),
            osm_node_id: 12,
        }],
    });
    let (bytes, sha) = encoded(&catalog)?;
    let engine = SpatialEngine::load(&graph, &bytes, &sha, B)?;
    let isolated = engine.zone_matrix(ZoneMatrixRequest {
        pin: engine.pin().clone(),
        origins: vec![anchor("west")],
        destinations: vec![anchor("roundabout")],
        avoid_tolls: false,
    })?;
    assert_eq!(isolated.underlying_search_stats.searches, 0);
    assert!(matches!(
        isolated.rows[0][0],
        ZoneCell::NoRouteUnderSnapPolicy
    ));
    let matrix = engine.zone_matrix(ZoneMatrixRequest {
        pin: engine.pin().clone(),
        origins: vec![anchor("west")],
        destinations: vec![anchor("island")],
        avoid_tolls: false,
    })?;
    // This anchor aliases a surface road under the bridge. The directed
    // search still has to run since one retained candidate is connected.
    assert_eq!(matrix.underlying_search_stats.searches, 1);
    let options = RouteOptions {
        snap_radius_m: 1.,
        ..RouteOptions::default()
    };
    let tiny = SearchLimits {
        max_expanded: 1,
        ..SearchLimits::default()
    };
    let origin = c(46.6702, 24.7);
    let island = c(46.674, 24.701);
    let missing = c(47., 25.);
    let targets = router.prepare_targets(&[island, missing], options)?;
    assert!(matches!(
        targets.search(origin, tiny),
        Err(RouteError::SearchBudget)
    ));
    let row = targets.search_pruning_disconnected(origin, tiny)?;
    assert!(!row.searched);
    assert_eq!(row.search.expanded_states, 0);
    assert!(matches!(row.cells[0], TargetCell::Unreachable));
    assert!(matches!(row.cells[1], TargetCell::NoDestinationSnap));
    let row = targets.search_pruning_disconnected(missing, tiny)?;
    assert!(row
        .cells
        .iter()
        .all(|c| matches!(c, TargetCell::NoOriginSnap)));
    let targets = router.prepare_targets(&[island, c(46.6718, 24.7)], options)?;
    assert!(matches!(
        targets.search_pruning_disconnected(origin, tiny),
        Err(RouteError::SearchBudget)
    ));
    let row = targets.search_pruning_disconnected(origin, SearchLimits::default())?;
    assert!(matches!(row.cells[0], TargetCell::Unreachable));
    assert!(matches!(row.cells[1], TargetCell::Reachable { .. }));
    Ok(())
}

#[test]
fn weak_component_pruning_considers_every_retained_snap_at_both_ends() -> Result<()> {
    use spector_routing::{
        model::{RouteOptions, SearchLimits},
        Router, TargetCell,
    };
    let mut artifact = fixture()?.artifact().clone();
    // Synthetic bridge runs 30 cm beside the surface one-way. The closest
    // road is disconnected; a second retained candidate enables the route.
    for node in &mut artifact.nodes {
        if matches!(node.osm_id, 10 | 11) {
            node.coordinate.lon += 0.000003;
        }
    }
    let graph = RoadGraph::new(artifact)?;
    let router = Router::new(&graph)?;
    let mixed = c(46.671003, 24.6995);
    let near = graph.snap(mixed, 1., 16)?;
    assert_eq!(near[0].osm_way, 108);
    assert!(near.iter().any(|s| s.osm_way == 103));
    let opts = RouteOptions {
        snap_radius_m: 1.,
        snap_slack_m: Some(0.5),
        ..RouteOptions::default()
    };
    for (start, end, start_way, end_way) in [
        (mixed, c(46.673, 24.7), 103, 104),
        (c(46.671, 24.6992), mixed, 103, 103),
    ] {
        let targets = router.prepare_targets(&[end], opts)?;
        let reference = targets.search(start, SearchLimits::default())?;
        let result = targets.search_pruning_disconnected(start, SearchLimits::default())?;
        assert_eq!(
            serde_json::to_value(&reference.cells)?,
            serde_json::to_value(&result.cells)?
        );
        let TargetCell::Reachable { metrics } = &result.cells[0] else {
            panic!("alternative candidate lost")
        };
        assert_eq!(
            (
                metrics.origin_snap.osm_way,
                metrics.destination_snap.osm_way
            ),
            (start_way, end_way)
        );
    }
    Ok(())
}

#[test]
fn road_time_keeps_every_candidate_and_unknown_status() -> Result<()> {
    let graph = fixture()?;
    let (bytes, sha) = encoded(&data(&graph)?)?;
    let engine = SpatialEngine::load(&graph, &bytes, &sha, B)?;
    let v = |id: &str, p: Coordinate, t: i64, a: f64| VehicleFix {
        id: id.into(),
        coordinate: p,
        fix_at_ms: t,
        accuracy_m: a,
    };
    let now = 100_000;
    let mut req = RoadTimeRequest {
        pin: engine.pin().clone(),
        scope: Scope {
            id: "synthetic-case".into(),
            mode: DataMode::Synthetic,
        },
        as_of_ms: now,
        max_age_ms: 30_000,
        max_road_seconds: 1800,
        pickup: c(46.673, 24.7),
        avoid_tolls: false,
        vehicles: vec![
            v("west", c(46.6702, 24.7), now, 5.),
            v("stale", c(46.6702, 24.7), 1, 5.),
            v("inaccurate", c(46.6702, 24.7), now, 40.),
            v("outside", c(47.0, 25.0), now, 5.),
            v("island", c(46.671, 24.6995), now, 5.),
            v("roundabout", c(46.674, 24.701), now, 5.),
        ],
    };
    assert!(
        req.vehicles[4].coordinate.distance_m(req.pickup)
            < req.vehicles[0].coordinate.distance_m(req.pickup)
    );
    assert!(
        req.vehicles[5].coordinate.distance_m(req.pickup)
            < req.vehicles[0].coordinate.distance_m(req.pickup)
    );
    let r = engine.road_time(req.clone())?;
    assert_eq!(r.results.len(), 6);
    assert_eq!(r.evaluated_count, 2);
    assert_eq!(r.results[0].status, SupplyStatus::WithinModeledTime);
    assert!(r.results[0].road_seconds.unwrap() > 0.);
    assert_eq!(r.results[1].status, SupplyStatus::Stale);
    assert_eq!(r.results[2].status, SupplyStatus::LowAccuracy);
    assert_eq!(r.results[3].status, SupplyStatus::OutsideRegionExtent);
    assert_eq!(r.results[4].status, SupplyStatus::AmbiguousRoad);
    assert_eq!(r.results[5].status, SupplyStatus::NoRouteUnderSnapPolicy);
    assert!(r.results[1..].iter().all(|x| x.road_seconds.is_none()
        && x.distance_m.is_none()
        && x.origin_gap_m.is_none()
        && x.pickup_gap_m.is_none()
        && x.origin_edge_id.is_none()
        && x.pickup_edge_id.is_none()));
    assert!(!r.availability_verified && !r.candidate_set_complete && !r.matched_direction_verified);
    let mut ambiguous = req.clone();
    ambiguous.pickup = ambiguous.vehicles[4].coordinate;
    let blocked = engine.road_time(ambiguous)?;
    assert_eq!(blocked.evaluated_count, 0);
    assert_eq!(blocked.results[0].status, SupplyStatus::AmbiguousRoad);
    assert_eq!(blocked.results[1].status, SupplyStatus::Stale);
    assert_eq!(blocked.results[2].status, SupplyStatus::LowAccuracy);
    assert_eq!(blocked.results[3].status, SupplyStatus::OutsideRegionExtent);
    assert!(blocked
        .results
        .iter()
        .all(|r| r.road_seconds.is_none() && r.distance_m.is_none()));
    let value = serde_json::to_value(&blocked)?;
    assert_eq!(value["results"][0]["status"], "ambiguous_road");
    assert!(value["results"][0]["road_seconds"].is_null());
    let mut wrong_pin = req.clone();
    wrong_pin.pin.graph_sha256 = "0".repeat(64);
    assert!(engine.road_time(wrong_pin).is_err());
    req.vehicles.push(req.vehicles[0].clone());
    assert!(engine.road_time(req).is_err());
    Ok(())
}

#[test]
fn shared_engine_pins_catalog_and_releases_graph_on_drop() -> Result<()> {
    let graph = Arc::new(fixture()?);
    let weak = Arc::downgrade(&graph);
    let (bytes, sha) = encoded(&data(&graph)?)?;
    assert!(SpatialEngine::from_shared(graph.clone(), &bytes, &"0".repeat(64), B).is_err());
    assert!(
        SpatialEngine::from_shared(graph.clone(), &bytes, &sha, [46.65, 24.69, 46.69, 24.71])
            .is_err()
    );
    let borrowed_pin = SpatialEngine::load(&graph, &bytes, &sha, B)?.pin().clone();
    let engine = SpatialEngine::from_shared(graph, &bytes, &sha, B)?;
    assert_eq!(engine.pin(), &borrowed_pin);
    assert!(weak.upgrade().is_some());
    assert!(engine.lookup(c(46.6702, 24.7))?.within_bounds);
    let req = ZoneMatrixRequest {
        pin: borrowed_pin,
        origins: vec![anchor("west")],
        destinations: vec![anchor("east")],
        avoid_tolls: false,
    };
    let m = engine.zone_matrix(req)?;
    assert!(matches!(m.rows[0][0], ZoneCell::Reachable { .. }));
    let direct = engine
        .matrix_engine()
        .matrix(spector_route_matrix::MatrixRequest {
            origins: vec![c(46.6702, 24.7)],
            destinations: vec![c(46.673, 24.7)],
            options: Default::default(),
        })?;
    assert_eq!(direct.graph_sha256, engine.pin().graph_sha256);
    drop(engine);
    assert!(weak.upgrade().is_none());
    Ok(())
}

#[test]
fn ambiguous_levels_respect_slack_and_shared_junctions() -> Result<()> {
    let base = fixture()?;
    for (bridge, tunnel) in [(true, false), (false, true), (false, false)] {
        let mut snapshot = base.artifact().clone();
        for edge in &mut snapshot.edges {
            if edge.osm_way == 108 {
                edge.bridge = bridge;
                edge.tunnel = tunnel;
            }
            // A real shared node must remain usable where a bridge starts.
            if edge.osm_way == 101 {
                edge.bridge = true;
            }
        }
        let graph = RoadGraph::new(snapshot)?;
        let (bytes, sha) = encoded(&data(&graph)?)?;
        let engine = SpatialEngine::load(&graph, &bytes, &sha, B)?;
        let v = |id: &str, coordinate| VehicleFix {
            id: id.into(),
            coordinate,
            fix_at_ms: 100_000,
            accuracy_m: 5.,
        };
        let r = engine.road_time(RoadTimeRequest {
            pin: engine.pin().clone(),
            scope: Scope {
                id: "levels".into(),
                mode: DataMode::Synthetic,
            },
            as_of_ms: 100_000,
            max_age_ms: 30_000,
            max_road_seconds: 1800,
            pickup: c(46.673, 24.7),
            avoid_tolls: false,
            vehicles: vec![
                v("coincident", c(46.671, 24.6995)),
                v("within_slack", c(46.671, 24.69947)),
                v("outside_slack", c(46.671, 24.69938)),
                v("junction", c(46.672, 24.7)),
            ],
        })?;
        assert_eq!(r.results[0].status, SupplyStatus::AmbiguousRoad);
        if bridge || tunnel {
            assert_eq!(r.results[1].status, SupplyStatus::AmbiguousRoad);
        }
        assert_eq!(r.results[2].status, SupplyStatus::WithinModeledTime);
        assert_eq!(r.results[3].status, SupplyStatus::WithinModeledTime);
    }
    Ok(())
}
