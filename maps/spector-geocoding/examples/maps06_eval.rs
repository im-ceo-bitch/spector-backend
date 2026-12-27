use anyhow::Result;
use serde::Deserialize;
use serde_json::{json, Value};
use spector_geocoding::{
    access,
    endpoint::{EndpointRequest, EndpointRole},
    model::PickupRequest,
    storage, Engine,
};
use std::{fs::File, path::Path, time::Instant};
#[derive(Deserialize, Clone)]
struct Case {
    id: String,
    stratum: String,
    request: PickupRequest,
    role: Option<EndpointRole>,
    horizontal_accuracy_m: Option<f64>,
}
fn run(engine: &Engine<'_>, cases: &[Case]) -> Result<Vec<Value>> {
    let mut rows = Vec::new();
    for c in cases {
        let start = Instant::now();
        let r = engine.pickup(c.request.clone())?;
        let us = start.elapsed().as_micros();
        rows.push(json!({"id":c.id,"stratum":c.stratum,"latency_us":us,"response":r}));
    }
    Ok(rows)
}
// Existing MAPS06 cases are pickups. A drop-off case must explicitly specify
// its role. Its legacy row is a diagnostic of the old pickup-only behaviour.
fn endpoints(engine: &Engine<'_>, cases: &[Case]) -> Result<Vec<Value>> {
    let mut rows = Vec::with_capacity(cases.len());
    for case in cases {
        let p = &case.request;
        let req = EndpointRequest {
            role: case.role.unwrap_or(EndpointRole::Pickup),
            coordinate: p.coordinate,
            radius_m: p.radius_m,
            limit: p.limit,
            site_id: p.site_id.clone(),
            approach_origin: p.driver_origin,
            horizontal_accuracy_m: case.horizontal_accuracy_m,
        };
        let start = Instant::now();
        let r = engine.resolve_endpoint(req)?;
        let us = start.elapsed().as_micros();
        rows.push(json!({"id":case.id,"stratum":case.stratum,"latency_us":us,"response":r}));
    }
    Ok(rows)
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let directed = args.len() == 7 && args[6] == "--directed";
    anyhow::ensure!(
        args.len() == 6 || directed,
        "graph gazetteer cases access sha [--directed]"
    );
    let cases: Vec<Case> = serde_json::from_reader(File::open(&args[3])?)?;
    if directed {
        let mut seen = std::collections::HashSet::new();
        anyhow::ensure!(
            !cases.is_empty()
                && cases
                    .iter()
                    .all(|c| !c.id.trim().is_empty() && seen.insert(&c.id)),
            "provide nonempty cases with unique IDs"
        );
    }
    let start = Instant::now();
    let graph = spector_road_graph::storage::load(Path::new(&args[1]))?;
    let artifact = storage::load(Path::new(&args[2]))?;
    let index = access::load(Path::new(&args[4]), &args[5], &artifact, &graph)?;
    let engine = Engine::new(artifact, &graph)?;
    let startup_ms = start.elapsed().as_millis();
    let baseline = run(&engine, &cases)?;
    let engine = engine.with_access(index)?;
    let updated = run(&engine, &cases)?;
    let mut report = json!({"startup_ms":startup_ms,"no_layer":baseline,"access_layer":updated});
    if directed {
        report["directed_endpoints"] = Value::Array(endpoints(&engine, &cases)?);
    }
    serde_json::to_writer(std::io::stdout().lock(), &report)?;
    println!();
    Ok(())
}
