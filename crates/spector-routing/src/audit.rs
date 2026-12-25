//! Deterministic real-graph regression corpus. Not a field-truth benchmark.
use anyhow::{ensure, Result};
use serde::Serialize;
use spector_road_graph::{model::Coordinate, RoadGraph};
use spector_routing::{
    model::{Objective, RouteOptions, RouteRequest, SearchLimits},
    RouteError, Router, TargetCell,
};
use std::time::Instant;
#[derive(Serialize)]
struct Case {
    case: usize,
    origin_osm_node: i64,
    destination_osm_node: Option<i64>,
    origin: Coordinate,
    destination: Coordinate,
    objective: Objective,
    straight_distance_m: f64,
    astar_status: &'static str,
    dijkstra_status: &'static str,
    agreement: Option<bool>,
    route_distance_m: Option<f64>,
    route_duration_s: Option<f64>,
    astar_score: Option<u64>,
    dijkstra_score: Option<u64>,
    astar_elapsed_ms: f64,
    dijkstra_elapsed_ms: f64,
    astar_expanded: Option<usize>,
}
#[derive(Serialize)]
pub struct Audit {
    graph_sha256: String,
    region: String,
    release: String,
    seed: u64,
    corpus_description: &'static str,
    requested: usize,
    compared: usize,
    matched: usize,
    mismatches: usize,
    route_found: usize,
    unreachable: usize,
    budget_or_unsnapped: usize,
    astar_p50_ms: Option<f64>,
    astar_p95_ms: Option<f64>,
    dijkstra_p50_ms: Option<f64>,
    dijkstra_p95_ms: Option<f64>,
    cases: Vec<Case>,
}
fn status(e: &RouteError) -> &'static str {
    match e {
        RouteError::NoRoute => "unreachable",
        RouteError::NoSnap(_) => "no_snap",
        RouteError::SearchBudget => "search_budget",
        RouteError::OutputBudget => "output_budget",
        _ => "error",
    }
}
fn random(seed: &mut u64) -> u64 {
    *seed = seed
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    *seed
}
fn percentile(mut x: Vec<f64>, f: f64) -> Option<f64> {
    x.sort_by(f64::total_cmp);
    if x.is_empty() {
        None
    } else {
        Some(
            x[((x.len() as f64 * f).ceil() as usize)
                .saturating_sub(1)
                .min(x.len() - 1)],
        )
    }
}
pub fn run(graph: &RoadGraph, count: usize, seed: u64) -> Result<Audit> {
    ensure!((1..=1000).contains(&count), "audit count must be 1..1000");
    let router = Router::new(graph)?;
    let a = graph.artifact();
    let mut rng = seed;
    let limits = SearchLimits {
        max_expanded: 100_000,
        max_examined: 900_000,
        max_segments: 100_000,
    };
    let mut cases = Vec::new();
    for i in 0..count {
        let origin = &a.nodes[(random(&mut rng) % (a.nodes.len() as u64)) as usize];
        let theta = (random(&mut rng) % 3600) as f64 * std::f64::consts::TAU / 3600.0;
        let radius = if i % 5 == 0 {
            2000.0 + (random(&mut rng) % 3000) as f64
        } else {
            300.0 + (random(&mut rng) % 1700) as f64
        };
        let proposed = Coordinate::new(
            origin.coordinate.lon
                + radius * theta.cos() / (111_000.0 * origin.coordinate.lat.to_radians().cos()),
            origin.coordinate.lat + radius * theta.sin() / 111_000.0,
        )?;
        let target = if proposed.in_saudi_envelope() {
            graph.snap(proposed, 300.0, 1)?.first().map(|s| {
                let e = &a.edges[s.edge_id as usize];
                &a.nodes[if s.fraction < 0.5 { e.from } else { e.to } as usize]
            })
        } else {
            None
        };
        let destination = target.map_or(proposed, |n| n.coordinate);
        let options = RouteOptions {
            objective: if i % 2 == 0 {
                Objective::Fastest
            } else {
                Objective::Shortest
            },
            snap_radius_m: 2.0,
            snap_slack_m: Some(0.20),
            ..RouteOptions::default()
        };
        let request = RouteRequest {
            origin: origin.coordinate,
            destination,
            options,
        };
        let start = Instant::now();
        let route = router.route_with_limits(request, limits);
        let astar_ms = start.elapsed().as_secs_f64() * 1000.;
        let start = Instant::now();
        let matrix = router
            .prepare_targets(&[destination], options)
            .and_then(|p| p.search(origin.coordinate, limits));
        let dijkstra_ms = start.elapsed().as_secs_f64() * 1000.;
        let (ast, ac, dist, dur, expanded) = match &route {
            Ok(r) => {
                // Re-check mapped turn and via-way history on returned edges.
                let mut history = 0;
                let mut prior = None;
                for s in &r.segments {
                    ensure!(
                        prior.is_none_or(|p| graph.turn_allowed(p, s.edge_id)),
                        "forbidden pair in returned route"
                    );
                    history = graph
                        .advance_restrictions(history, s.edge_id)
                        .ok_or_else(|| anyhow::anyhow!("forbidden via-way path"))?;
                    prior = Some(s.edge_id);
                }
                (
                    "reachable",
                    Some(r.score.total),
                    Some(r.distance_m),
                    Some(r.baseline_duration_s),
                    Some(r.search.expanded_states),
                )
            }
            Err(e) => (status(e), None, None, None, None),
        };
        let (dij, dc) = match &matrix {
            Ok(row) => match &row.cells[0] {
                TargetCell::Reachable { metrics } => ("reachable", Some(metrics.score.total)),
                TargetCell::Unreachable => ("unreachable", None),
                _ => ("no_snap", None),
            },
            Err(e) => (status(e), None),
        };
        let definitive = |s: &str| matches!(s, "reachable" | "unreachable" | "no_snap");
        let agreement = if definitive(ast) && definitive(dij) {
            Some(ast == dij && ac == dc)
        } else {
            None
        };
        cases.push(Case {
            case: i + 1,
            origin_osm_node: origin.osm_id,
            destination_osm_node: target.map(|n| n.osm_id),
            origin: origin.coordinate,
            destination,
            objective: options.objective,
            straight_distance_m: origin.coordinate.distance_m(destination),
            astar_status: ast,
            dijkstra_status: dij,
            agreement,
            route_distance_m: dist,
            route_duration_s: dur,
            astar_score: ac,
            dijkstra_score: dc,
            astar_elapsed_ms: astar_ms,
            dijkstra_elapsed_ms: dijkstra_ms,
            astar_expanded: expanded,
        });
    }
    let matched = cases.iter().filter(|c| c.agreement == Some(true)).count();
    let mismatches = cases.iter().filter(|c| c.agreement == Some(false)).count();
    let successful = cases
        .iter()
        .filter(|c| c.astar_status == "reachable")
        .count();
    let unreachable = cases
        .iter()
        .filter(|c| c.astar_status == "unreachable")
        .count();
    let matched_routes = || {
        cases
            .iter()
            .filter(|c| c.agreement == Some(true) && c.astar_status == "reachable")
    };
    Ok(Audit{graph_sha256:router.graph_sha256().into(),region:a.source.region.clone(),release:a.source.map_release.clone(),seed,
        corpus_description:"seeded graph-node origins and nearby displaced targets (300m–5km), snapped to an actual node if found; static fastest/shortest alternating; A* vs one-target Dijkstra; not manually field-verified",
        requested:count,compared:matched+mismatches,matched,mismatches,route_found:successful,unreachable,
        budget_or_unsnapped:cases.iter().filter(|c|c.agreement.is_none()||c.astar_status=="no_snap").count(),
        astar_p50_ms:percentile(matched_routes().map(|c|c.astar_elapsed_ms).collect(),0.50),
        astar_p95_ms:percentile(matched_routes().map(|c|c.astar_elapsed_ms).collect(),0.95),
        dijkstra_p50_ms:percentile(matched_routes().map(|c|c.dijkstra_elapsed_ms).collect(),0.50),
        dijkstra_p95_ms:percentile(matched_routes().map(|c|c.dijkstra_elapsed_ms).collect(),0.95),cases})
}
