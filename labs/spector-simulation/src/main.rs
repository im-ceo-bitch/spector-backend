use anyhow::{ensure, Context, Result};
use clap::Parser;
use spector_road_graph::storage;
use spector_simulation::{run, Control, RouteInput, Scenario, MAX_SCENARIO_BYTES};
use std::{
    fs::File,
    io::{self, Read, Write},
    path::PathBuf,
};

#[derive(Parser)]
#[command(
    version,
    about = "Spector Saudi mobility sandbox (local operator CLI; never writes live DB)"
)]
struct Cli {
    #[arg(long)]
    scenario: PathBuf,
    /// Required for pinned_graph scenarios. Not used for assumed scenarios.
    #[arg(long)]
    graph: Option<PathBuf>,
    /// Create a new JSON file instead of printing stdout. Never overwrite an existing report.
    #[arg(long)]
    output: Option<PathBuf>,
}
fn main() -> Result<()> {
    let args = Cli::parse();
    let mut bytes = Vec::new();
    File::open(&args.scenario)?
        .take((MAX_SCENARIO_BYTES + 1) as u64)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() <= MAX_SCENARIO_BYTES,
        "scenario exceeds 128 KiB"
    );
    let s: Scenario = serde_json::from_slice(&bytes).context("decode scenario")?;
    s.validate()?;
    ensure!(
        matches!(s.routes, RouteInput::PinnedGraph) == args.graph.is_some(),
        "graph argument must match scenario route kind"
    );
    let graph = args.graph.as_deref().map(storage::load).transpose()?;
    let report = run(&s, graph.as_ref(), &Control::default())?;
    let mut output: Box<dyn Write> = match args.output {
        Some(p) => Box::new(File::options().create_new(true).write(true).open(p)?),
        None => Box::new(io::stdout().lock()),
    };
    serde_json::to_writer_pretty(&mut output, &report)?;
    writeln!(output)?;
    Ok(())
}
