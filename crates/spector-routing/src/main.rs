mod audit;
use anyhow::{ensure, Context, Result};
use clap::{Parser, Subcommand};
use spector_road_graph::storage;
use spector_routing::{
    model::{RouteRequest, SearchLimits},
    Router,
};
use std::{
    fs::File,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

#[derive(Parser)]
#[command(
    name = "spector-routing",
    version,
    about = "Spector Saudi taxi route engine (operator CLI)"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}
#[derive(Subcommand)]
enum Command {
    /// Route a JSON request against one immutable road graph.
    Route {
        graph: PathBuf,
        #[arg(long)]
        request: PathBuf,
        #[arg(long, default_value_t = 250_000)]
        max_expanded: usize,
        #[arg(long, default_value_t = 2_000_000)]
        max_examined: usize,
        #[arg(long, default_value_t = 100_000)]
        max_segments: usize,
    },
    /// Generate bounded, distinct alternatives with fixed road endpoints.
    Alternatives {
        graph: PathBuf,
        #[arg(long)]
        request: PathBuf,
        #[arg(long, default_value_t = 2)]
        count: usize,
    },
    /// Audit A* against one-target Dijkstra on a seeded real-graph corpus.
    Audit {
        graph: PathBuf,
        #[arg(long, default_value_t = 200)]
        count: usize,
        #[arg(long, default_value_t = 20261224)]
        seed: u64,
    },
    /// Compare static fastest and shortest objectives; flag identical road paths.
    Compare {
        graph: PathBuf,
        #[arg(long)]
        request: PathBuf,
    },
}
fn read_request(path: &Path) -> Result<RouteRequest> {
    let f = File::open(path).context("open route request")?;
    let mut data = Vec::new();
    f.take(65_537).read_to_end(&mut data)?;
    ensure!(data.len() <= 65_536, "route request exceeds 64 KiB");
    serde_json::from_slice(&data).context("decode route request")
}
fn output(value: &impl serde::Serialize) -> Result<()> {
    let mut stdout = io::stdout().lock();
    serde_json::to_writer_pretty(&mut stdout, value)?;
    writeln!(stdout)?;
    Ok(())
}
fn main() -> Result<()> {
    match Cli::parse().command {
        Command::Route {
            graph,
            request,
            max_expanded,
            max_examined,
            max_segments,
        } => {
            let req = read_request(&request)?;
            let graph = storage::load(&graph)?;
            let router = Router::new(&graph)?;
            output(&router.route_with_limits(
                req,
                SearchLimits {
                    max_expanded,
                    max_examined,
                    max_segments,
                },
            )?)
        }
        Command::Alternatives {
            graph,
            request,
            count,
        } => {
            let req = read_request(&request)?;
            let graph = storage::load(&graph)?;
            let router = Router::new(&graph)?;
            output(&router.alternatives(req, SearchLimits::default(), count)?)
        }
        Command::Audit { graph, count, seed } => {
            let graph = storage::load(&graph)?;
            let report = audit::run(&graph, count, seed)?;
            output(&report)
        }
        Command::Compare { graph, request } => {
            let req = read_request(&request)?;
            let graph = storage::load(&graph)?;
            let router = Router::new(&graph)?;
            output(&router.compare(req)?)
        }
    }
}
