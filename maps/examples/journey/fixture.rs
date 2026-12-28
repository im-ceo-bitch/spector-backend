//! Bind the synthetic request to the graph and access layer built for this replay.
use anyhow::{ensure, Context, Result};
use serde_json::Value;
use spector_geocoding::Engine;

pub fn request(engine: &Engine<'_>, graph_sha: &str) -> Result<Value> {
    let mut input: Value = serde_json::from_str(include_str!("request.json"))?;
    // Graphs include floating-point edge lengths. A rebuild can have a
    // different digest, which also changes both directed selection IDs.
    input["graph_sha256"] = graph_sha.into();
    for (role, entrance, way) in [("pickup", "node:41", 102), ("dropoff", "node:51", 103)] {
        let response =
            engine.resolve_endpoint(serde_json::from_value(input[role]["request"].clone())?)?;
        ensure!(response.graph_sha256 == graph_sha, "wrong fixture graph");
        let choice = response.candidates().first().context("missing entrance")?;
        ensure!(
            choice.candidate.source_place_id.as_deref() == Some(entrance)
                && choice.candidate.road.osm_way == way
                && choice.fallback_reasons.is_empty(),
            "unexpected {role} in journey fixture"
        );
        input[role]["selection_id"] = choice.selection_id.clone().into();
    }
    Ok(input)
}
