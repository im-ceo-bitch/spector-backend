//! Internal no-generation acceptance check. Prints only fixed-schema
//! aggregate fields; no GPS, trip, sample or tenant identifier is emitted.
use anyhow::{ensure, Context, Result};
use spector_core::TenantId;
use spector_eta::{
    calibration::{evaluate, Basis, Gate, Origin},
    EtaEngine, EtaError, RouteEtaRequest,
};
use spector_road_graph::{model::Coordinate, storage};
use spector_traffic::TrafficGraph;
use std::{env, path::Path, sync::Arc};
use uuid::Uuid;

fn main() -> Result<()> {
    let args = env::args().skip(1).collect::<Vec<_>>();
    ensure!(
        args.len() == 4,
        "usage: eta_readiness GRAPH REGION GRAPH_SHA256 EVALUATION_UTC_MS"
    );
    let graph = storage::load(Path::new(&args[0]))?;
    let region = graph.region().policy().context("no region policy")?;
    ensure!(
        graph.fingerprint() == args[2] && region.region_id == args[1],
        "wrong graph"
    );
    let at = args[3].parse::<i64>()?;
    let (a, b) = match args[1].as_str() {
        "uz-tashkent" => ([69.2744, 41.2983], [69.2658485, 41.2642196]),
        "sa-riyadh-ruh" => ([46.6744, 24.7118], [46.6239402, 24.6770077]),
        _ => anyhow::bail!("no controlled route for this region"),
    };
    let req = RouteEtaRequest {
        graph_sha256: args[2].clone(),
        origin: Coordinate::new(a[0], a[1])?,
        destination: Coordinate::new(b[0], b[1])?,
        avoid_tolls: false,
    };
    let engine = EtaEngine::new(Arc::new(TrafficGraph::new(graph)?))?;
    let scope = engine.calibration_scope(TenantId::new(Uuid::new_v4())?, Origin::Field)?;
    // Separately exercise the longer airport case with the existing ETA budget.
    let airport = if args[1] == "sa-riyadh-ruh" {
        let long = RouteEtaRequest {
            destination: Coordinate::new(46.7005984, 24.9628409)?,
            ..req.clone()
        };
        match engine.forecast(&scope, long, None, at) {
            Ok(f) if f.basis() == Basis::NoProbes => "static",
            Err(EtaError::Budget) => "budget_exhausted",
            _ => anyhow::bail!("unexpected airport forecast"),
        }
    } else {
        "static"
    };
    let result = engine.forecast(&scope, req.clone(), None, at)?;
    let empty = engine.matched_window(&scope, at, &[])?;
    let second = engine.forecast(&scope, req, Some(&empty), at)?;
    ensure!(
        result.basis() == Basis::NoProbes
            && second.basis() == result.basis()
            && result.static_seconds() > 0
            && result.preview_seconds() == result.static_seconds()
            && second.preview_seconds() == result.static_seconds()
            && result.coverage() == 0.
            && second.coverage() == 0.,
        "fallback check failed"
    );
    let report = evaluate(&scope, &[], &[], at - 1, at)?;
    ensure!(
        report.gate == Gate::NoOutcomes && report.ten_to_forty_five_minutes.is_none(),
        "invalid empty study"
    );
    // Strings are the matched pilot ID, canonical graph digest and enum constants.
    println!(
        r#"{{"region":"{}","graph_sha256":"{}","checked_at_ms":{},"time_model":"static","reason":"{}","supplied_probes":0,"supplied_field_outcomes":0,"example_static_seconds":{},"airport_request":"{}","coverage":0,"empty_generation_checked":true,"mae_seconds":null,"promotion":false}}"#,
        args[1],
        engine.graph_sha(),
        at,
        result.basis().label(),
        result.static_seconds(),
        airport
    );
    Ok(())
}
