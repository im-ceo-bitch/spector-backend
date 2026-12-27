use anyhow::{ensure, Context, Result};
use clap::Parser;
use spector_road_graph::storage;
use spector_route_matrix::{fleet::FleetRequest, MatrixEngine, MatrixLimits, MatrixRequest};
use spector_routing::model::SearchLimits;
use std::{
    fs::File,
    io::{self, Read, Write},
    path::PathBuf,
};

#[derive(Parser)]
#[command(version, about = "Bounded regional route matrix (operator CLI)")]
struct Cli {
    /// Immutable road graph artifact.
    graph: PathBuf,
    #[arg(long)]
    request: PathBuf,
    /// Replay directed vehicle → pickup → drop-off candidates without live traffic.
    #[arg(long)]
    fleet: bool,
    #[arg(long, default_value_t = 250_000)]
    max_expanded_per_origin: usize,
    #[arg(long, default_value_t = 2_000_000)]
    max_examined_per_origin: usize,
    #[arg(long, default_value_t = 1_000_000)]
    max_total_expanded: usize,
    #[arg(long, default_value_t = 8_000_000)]
    max_total_examined: usize,
    #[arg(long, default_value_t = 100_000)]
    max_segments: usize,
}
enum Request {
    Matrix(MatrixRequest),
    Fleet(FleetRequest),
}
fn main() -> Result<()> {
    let a = Cli::parse();
    let max_bytes = if a.fleet { 8 * 1024 * 1024 } else { 65_536 };
    let mut bytes = Vec::new();
    File::open(&a.request)
        .context("open matrix request")?
        .take(max_bytes as u64 + 1)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() <= max_bytes,
        "matrix request exceeds {} KiB",
        max_bytes / 1024
    );
    let request = if a.fleet {
        Request::Fleet(serde_json::from_slice(&bytes).context("decode fleet request")?)
    } else {
        Request::Matrix(serde_json::from_slice(&bytes).context("decode matrix request")?)
    };
    let graph = storage::load(&a.graph)?;
    let engine = MatrixEngine::new(&graph)?;
    let limits = MatrixLimits {
        per_origin: SearchLimits {
            max_expanded: a.max_expanded_per_origin,
            max_examined: a.max_examined_per_origin,
            max_segments: a.max_segments,
        },
        max_total_expanded: a.max_total_expanded,
        max_total_examined: a.max_total_examined,
    };
    let mut stdout = io::stdout().lock();
    match request {
        Request::Matrix(req) => {
            serde_json::to_writer(&mut stdout, &engine.matrix_with_limits(req, limits)?)?
        }
        Request::Fleet(req) => {
            serde_json::to_writer(&mut stdout, &engine.fleet_matrix(&req, limits)?)?
        }
    }
    writeln!(stdout)?;
    Ok(())
}
