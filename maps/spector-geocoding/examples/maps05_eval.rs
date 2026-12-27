use anyhow::Result;
use serde::Deserialize;
use serde_json::json;
use spector_geocoding::{model::SearchRequest, storage, Engine};
use std::{fs::File, path::Path, time::Instant};
#[derive(Deserialize)]
struct Case {
    id: String,
    stratum: String,
    request: SearchRequest,
    expected_ids: Vec<String>,
}
fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let cases: Vec<Case> = serde_json::from_reader(File::open(&args[3])?)?;
    let start = Instant::now();
    let graph = spector_road_graph::storage::load(Path::new(&args[1]))?;
    let artifact = storage::load(Path::new(&args[2]))?;
    let engine = if args.len() == 6 {
        let overlay = spector_geocoding::overlay::load(Path::new(&args[4]), &args[5], &artifact)?;
        Engine::new_with_overlay(artifact, &graph, overlay)?
    } else {
        Engine::new(artifact, &graph)?
    };
    let startup_ms = start.elapsed().as_millis();
    let mut rows = Vec::new();
    for c in cases {
        let begin = Instant::now();
        let response = engine.search(c.request)?;
        let ids: Vec<_> = response.hits.iter().map(|h| &h.place.id).collect();
        let rank = ids
            .iter()
            .position(|id| c.expected_ids.contains(id))
            .map(|i| i + 1);
        rows.push(json!({"id":c.id,"stratum":c.stratum,"rank":rank,"empty":ids.is_empty(),"negative":c.expected_ids.is_empty(),"latency_us":begin.elapsed().as_micros(),"returned_ids":ids,"ambiguous":response.ambiguous,"status":response.status,"shortlist_truncated":response.shortlist_truncated}));
    }
    println!(
        "{}",
        serde_json::to_string(&json!({"startup_ms":startup_ms,"rows":rows}))?
    );
    Ok(())
}
