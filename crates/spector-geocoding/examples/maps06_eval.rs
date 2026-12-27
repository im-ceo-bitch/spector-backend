use anyhow::Result;
use serde::Deserialize;
use serde_json::{json, Value};
use spector_geocoding::{access, model::PickupRequest, storage, Engine};
use std::{fs::File, path::Path, time::Instant};
#[derive(Deserialize, Clone)]
struct Case {
    id: String,
    stratum: String,
    request: PickupRequest,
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
fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    anyhow::ensure!(args.len() == 6, "graph gazetteer cases access sha");
    let cases: Vec<Case> = serde_json::from_reader(File::open(&args[3])?)?;
    let start = Instant::now();
    let graph = spector_road_graph::storage::load(Path::new(&args[1]))?;
    let artifact = storage::load(Path::new(&args[2]))?;
    let index = access::load(Path::new(&args[4]), &args[5], &artifact, &graph)?;
    let engine = Engine::new(artifact, &graph)?;
    let startup_ms = start.elapsed().as_millis();
    let baseline = run(&engine, &cases)?;
    let engine = engine.with_access(index)?;
    let updated = run(&engine, &cases)?;
    println!(
        "{}",
        serde_json::to_string(
            &json!({"startup_ms":startup_ms,"no_layer":baseline,"access_layer":updated})
        )?
    );
    Ok(())
}
