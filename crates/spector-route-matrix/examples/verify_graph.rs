//! Operator validation against existing real regional graph artifacts.
//! No network calls or dataset downloads. Inputs are independently supplied.
use anyhow::{ensure, Result};
use spector_road_graph::storage;
use spector_route_matrix::{MatrixEngine, MatrixRequest, TargetCell};
use spector_routing::{
    model::{Objective, RouteOptions, RouteRequest},
    RouteError, Router,
};
use std::{path::PathBuf, time::Instant};

fn main() -> Result<()> {
    let paths: Vec<_> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    ensure!(!paths.is_empty(), "usage: verify_graph GRAPH [GRAPH...]");
    for path in paths {
        let graph = storage::load(&path)?;
        let nodes = &graph.artifact().nodes;
        ensure!(nodes.len() >= 8, "graph needs at least 8 nodes");
        let engine = MatrixEngine::new(&graph)?;
        let router = Router::new(&graph)?;
        let points: Vec<_> = (0..8)
            .map(|i| nodes[i * (nodes.len() - 1) / 7].coordinate)
            .collect();
        for objective in [Objective::Fastest, Objective::Shortest] {
            let options = RouteOptions {
                objective,
                snap_radius_m: 1.,
                ..RouteOptions::default()
            };
            let matrix = engine.matrix(MatrixRequest {
                origins: points.clone(),
                destinations: points.clone(),
                options,
            })?;
            let mut reachable = 0;
            let mut unreachable = 0;
            let mut no_snap = 0;
            for (i, &origin) in points.iter().enumerate() {
                for (j, &destination) in points.iter().enumerate() {
                    match (
                        &matrix.rows[i][j],
                        router.route(RouteRequest {
                            origin,
                            destination,
                            options,
                        }),
                    ) {
                        (TargetCell::Reachable { metrics }, Ok(route)) => {
                            ensure!(
                                metrics.score.total == route.score.total,
                                "cost mismatch {i}->{j}"
                            );
                            ensure!(matrix.graph_sha256 == route.graph_sha256, "graph mismatch");
                            reachable += 1;
                        }
                        (TargetCell::Unreachable, Err(RouteError::NoRoute)) => unreachable += 1,
                        (TargetCell::NoOriginSnap, Err(RouteError::NoSnap("origin")))
                        | (TargetCell::NoDestinationSnap, Err(RouteError::NoSnap("destination"))) => {
                            no_snap += 1
                        }
                        (cell, route) => {
                            anyhow::bail!("status mismatch {i}->{j}: {cell:?} vs {route:?}")
                        }
                    }
                }
            }
            println!("{} {:?}: {} pairs ({} reachable, {} unreachable, {} no snap), {} searches, {} expanded",
                graph.artifact().source.region, objective, reachable+unreachable+no_snap,
                reachable, unreachable, no_snap, matrix.stats.searches, matrix.stats.expanded_states);
        }
        let size = 64.min(nodes.len());
        let dense: Vec<_> = (0..size)
            .map(|i| nodes[i * (nodes.len() - 1) / (size - 1)].coordinate)
            .collect();
        let start = Instant::now();
        let matrix = engine.matrix(MatrixRequest {
            origins: dense.clone(),
            destinations: dense,
            options: RouteOptions {
                snap_radius_m: 1.,
                ..RouteOptions::default()
            },
        })?;
        println!("{} dense {}x{}: {} unique origins, {} searches, {} reachable, {} expanded, {} examined, {}ms (local smoke only)",
            graph.artifact().source.region, size,size,matrix.stats.unique_origins,matrix.stats.searches,matrix.stats.reachable_cells,
            matrix.stats.expanded_states,matrix.stats.examined_transitions,start.elapsed().as_millis());
    }
    Ok(())
}
