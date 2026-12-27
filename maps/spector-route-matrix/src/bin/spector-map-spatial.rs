//! Local operator/replay interface. Never expose directly as an unauthenticated service.
use anyhow::{ensure, Result};
use clap::Parser;
use serde::Deserialize;
use spector_road_graph::{model::Coordinate, storage};
use spector_route_matrix::spatial::{
    ReleasePin, RoadTimeRequest, SpatialEngine, ZoneMatrixRequest, MAX_CATALOG_BYTES,
};
use std::{
    fs::File,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};
#[derive(Parser)]
struct Cli {
    #[arg(long)]
    graph: PathBuf,
    #[arg(long)]
    catalog: PathBuf,
    #[arg(long)]
    catalog_sha256: String,
    #[arg(long, num_args = 4, allow_hyphen_values = true)]
    bounds: Vec<f64>,
    #[arg(long)]
    request: PathBuf,
}
#[derive(Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
enum Request {
    Inspect,
    Lookup {
        pin: ReleasePin,
        coordinate: Coordinate,
    },
    ZoneMatrix {
        request: ZoneMatrixRequest,
    },
    RoadTime {
        request: RoadTimeRequest,
    },
}
fn read(path: &Path, limit: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)?
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= limit, "input exceeds budget");
    Ok(bytes)
}
fn main() -> Result<()> {
    let cli = Cli::parse();
    let bounds: [f64; 4] = cli
        .bounds
        .try_into()
        .map_err(|_| anyhow::anyhow!("four bounds required"))?;
    let bytes = read(&cli.catalog, MAX_CATALOG_BYTES)?;
    let req: Request = serde_json::from_slice(&read(&cli.request, 128 * 1024)?)?;
    let graph = storage::load(&cli.graph)?;
    let engine = SpatialEngine::load(&graph, &bytes, &cli.catalog_sha256, bounds)?;
    let mut stdout = io::stdout().lock();
    match req {
        Request::Inspect => serde_json::to_writer(&mut stdout, engine.pin())?,
        Request::Lookup { pin, coordinate } => {
            ensure!(&pin == engine.pin(), "release pin mismatch");
            serde_json::to_writer(
                &mut stdout,
                &serde_json::json!({"pin":pin,"lookup":engine.lookup(coordinate)?}),
            )?;
        }
        Request::ZoneMatrix { request } => {
            serde_json::to_writer(&mut stdout, &engine.zone_matrix(request)?)?
        }
        Request::RoadTime { request } => {
            serde_json::to_writer(&mut stdout, &engine.road_time(request)?)?
        }
    }
    writeln!(stdout)?;
    Ok(())
}
