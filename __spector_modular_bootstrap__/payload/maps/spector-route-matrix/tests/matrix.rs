use anyhow::Result;
use spector_map_data::Catalog;
use spector_road_graph::{
    build,
    model::{BuildLimits, Coordinate},
    RoadGraph,
};
use spector_route_matrix::{MatrixEngine, MatrixError, MatrixLimits, MatrixRequest, TargetCell};
use spector_routing::{
    model::{Objective, RouteOptions, RouteRequest, SearchLimits},
    RouteError, Router,
};
use std::path::PathBuf;

fn c(lon: f64, lat: f64) -> Coordinate {
    Coordinate::new(lon, lat).unwrap()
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
fn options() -> RouteOptions {
    RouteOptions {
        snap_radius_m: 1.0,
        ..RouteOptions::default()
    }
}
fn example() -> MatrixRequest {
    let a = c(46.6702, 24.700);
    let b = c(46.6718, 24.700);
    let absent = c(47., 25.);
    MatrixRequest {
        origins: vec![a, b, a, absent],
        destinations: vec![b, a, b, absent, c(46.671, 24.6997)],
        options: options(),
    }
}

#[test]
fn all_fixture_nodes_and_partial_edges_match_individual_astar() -> Result<()> {
    let graph = fixture()?;
    let engine = MatrixEngine::new(&graph)?;
    let router = Router::new(&graph)?;
    let mut points: Vec<_> = graph
        .artifact()
        .nodes
        .iter()
        .map(|n| n.coordinate)
        .collect();
    points.extend([
        c(46.6702, 24.700),
        c(46.6718, 24.700),
        c(46.6702, 24.70004),
        c(47., 25.),
    ]);
    let mut cases = 0;
    for objective in [Objective::Fastest, Objective::Shortest] {
        for avoid_tolls in [false, true] {
            for allow_immediate_u_turns in [false, true] {
                let options = RouteOptions {
                    objective,
                    avoid_tolls,
                    allow_immediate_u_turns,
                    snap_radius_m: 8.,
                    ..options()
                };
                let result = engine.matrix(MatrixRequest {
                    origins: points.clone(),
                    destinations: points.clone(),
                    options,
                })?;
                for (i, &origin) in points.iter().enumerate() {
                    for (j, &destination) in points.iter().enumerate() {
                        let route = router.route(RouteRequest {
                            origin,
                            destination,
                            options,
                        });
                        match (&result.rows[i][j], route) {
                            (TargetCell::Reachable { metrics }, Ok(route)) => {
                                assert_eq!(
                                    metrics.score.total, route.score.total,
                                    "pair {i}→{j}, {options:?}"
                                );
                                assert_eq!(
                                    metrics.score.total,
                                    metrics.score.road_cost + metrics.score.snap_penalty
                                );
                                assert!(metrics.distance_m.is_finite() && metrics.distance_m >= 0.);
                                assert!(
                                    metrics.baseline_duration_s.is_finite()
                                        && metrics.baseline_duration_s >= 0.
                                );
                                let quantized = match objective {
                                    Objective::Fastest => metrics.baseline_duration_s * 1000.,
                                    Objective::Shortest => metrics.distance_m * 1000.,
                                };
                                assert!(
                                    (metrics.score.road_cost as f64 - quantized).abs()
                                        <= metrics.segment_count as f64 + 1e-6
                                );
                                assert!(metrics.origin_snap.distance_m <= options.snap_radius_m);
                                assert!(
                                    metrics.destination_snap.distance_m <= options.snap_radius_m
                                );
                                assert!(!avoid_tolls || !metrics.uses_toll_road);
                            }
                            (TargetCell::NoOriginSnap, Err(RouteError::NoSnap("origin")))
                            | (
                                TargetCell::NoDestinationSnap,
                                Err(RouteError::NoSnap("destination")),
                            )
                            | (TargetCell::Unreachable, Err(RouteError::NoRoute)) => {}
                            (cell, other) => {
                                panic!("matrix disagrees with A*: {cell:?} vs {other:?}")
                            }
                        }
                        cases += 1;
                    }
                }
                assert_eq!(
                    result.stats.reachable_cells
                        + result.stats.no_origin_snap_cells
                        + result.stats.no_destination_snap_cells
                        + result.stats.unreachable_cells,
                    points.len().pow(2)
                );
            }
        }
    }
    assert_eq!(cases, 5408);
    Ok(())
}
#[test]
fn duplicates_rectangular_order_directed_and_null_statuses() -> Result<()> {
    let graph = fixture()?;
    let matrix = MatrixEngine::new(&graph)?.matrix(example())?;
    assert_eq!(matrix.rows.len(), 4);
    assert!(matrix.rows.iter().all(|r| r.len() == 5));
    assert_eq!(matrix.origin_row_indices, vec![0, 1, 0, 2]);
    assert_eq!(matrix.stats.unique_origins, 3);
    assert_eq!(matrix.stats.unique_destinations, 4);
    assert_eq!(matrix.stats.searches, 2);
    assert_eq!(
        serde_json::to_value(&matrix.rows[0])?,
        serde_json::to_value(&matrix.rows[2])?
    );
    assert_eq!(
        serde_json::to_value(&matrix.rows[0][0])?,
        serde_json::to_value(&matrix.rows[0][2])?
    );
    assert!(matches!(&matrix.rows[0][0],TargetCell::Reachable{metrics} if metrics.distance_m>0.));
    assert!(matches!(&matrix.rows[0][1],TargetCell::Reachable{metrics} if metrics.distance_m==0.));
    assert!(matches!(matrix.rows[0][3], TargetCell::NoDestinationSnap));
    assert!(matches!(matrix.rows[0][4], TargetCell::Unreachable));
    assert!(matrix.rows[3]
        .iter()
        .all(|c| matches!(c, TargetCell::NoOriginSnap)));
    let direct = Router::new(&graph)?.route(RouteRequest {
        origin: matrix.origins[0],
        destination: matrix.destinations[0],
        options: matrix.options,
    })?;
    assert_eq!(matrix.graph_sha256, direct.graph_sha256);
    Ok(())
}
#[test]
fn request_and_compute_limits_fail_closed() -> Result<()> {
    let graph = fixture()?;
    let engine = MatrixEngine::new(&graph)?;
    let request = example();
    for per_origin in [
        SearchLimits {
            max_expanded: 1,
            ..SearchLimits::default()
        },
        SearchLimits {
            max_examined: 1,
            ..SearchLimits::default()
        },
        SearchLimits {
            max_segments: 1,
            ..SearchLimits::default()
        },
    ] {
        assert!(matches!(
            engine.matrix_with_limits(
                request.clone(),
                MatrixLimits {
                    per_origin,
                    ..MatrixLimits::default()
                }
            ),
            Err(MatrixError::Row { .. })
        ));
    }
    let normal = engine.matrix(request.clone())?;
    let first = normal.unique_rows[0].search.expanded_states;
    assert!(engine
        .matrix_with_limits(
            request.clone(),
            MatrixLimits {
                max_total_expanded: first,
                ..MatrixLimits::default()
            }
        )
        .is_err());
    assert!(engine
        .matrix_with_limits(
            request.clone(),
            MatrixLimits {
                max_total_examined: 1,
                ..MatrixLimits::default()
            }
        )
        .is_err());
    let mut invalid = request.clone();
    invalid.origins.clear();
    assert!(matches!(
        engine.matrix(invalid),
        Err(MatrixError::Invalid(_))
    ));
    let mut invalid = request.clone();
    invalid.origins = vec![request.origins[0]; 128];
    invalid.destinations = vec![request.destinations[0]; 65];
    assert!(matches!(
        engine.matrix(invalid),
        Err(MatrixError::Invalid(_))
    ));
    let mut invalid = request.clone();
    invalid.origins[0].lon = f64::NAN;
    assert!(matches!(
        engine.matrix(invalid),
        Err(MatrixError::Invalid(_))
    ));
    let mut invalid = request.clone();
    invalid.options.snap_candidates = 33;
    assert!(matches!(
        engine.matrix(invalid),
        Err(MatrixError::Prepare(_))
    ));
    Ok(())
}
#[test]
fn all_missing_destinations_skip_graph_search() -> Result<()> {
    let graph = fixture()?;
    let matrix = MatrixEngine::new(&graph)?.matrix(MatrixRequest {
        origins: vec![c(46.6702, 24.700), c(47., 25.)],
        destinations: vec![c(48., 25.)],
        options: options(),
    })?;
    assert_eq!(matrix.stats.searches, 0);
    assert_eq!(matrix.stats.expanded_states, 0);
    assert!(matches!(matrix.rows[0][0], TargetCell::NoDestinationSnap));
    assert!(matches!(matrix.rows[1][0], TargetCell::NoOriginSnap));
    Ok(())
}
#[test]
fn repeated_maximum_size_matrix_counts_output_not_work() -> Result<()> {
    let graph = fixture()?;
    let engine = MatrixEngine::new(&graph)?;
    let a = c(46.6702, 24.700);
    let b = c(46.6718, 24.700);
    let matrix = engine.matrix(MatrixRequest {
        origins: vec![a; 128],
        destinations: vec![b; 64],
        options: options(),
    })?;
    assert_eq!(matrix.stats.reachable_cells, 8192);
    assert_eq!(matrix.stats.unique_origins, 1);
    assert_eq!(matrix.stats.unique_destinations, 1);
    assert_eq!(matrix.stats.searches, 1);
    Ok(())
}
