//! Local operator CLI. Do not expose directly to the Internet.
use anyhow::Result;
use clap::Parser;
use spector_route_matrix::region::{read_bounded, Registry, Request, MAX_REQUEST_BYTES};
use std::{
    io::{self, Write},
    path::PathBuf,
};
#[derive(Parser)]
struct Cli {
    #[arg(long)]
    registry: PathBuf,
    #[arg(long)]
    registry_sha256: String,
    #[arg(long)]
    package_root: PathBuf,
    #[arg(long)]
    region: String,
    #[arg(long)]
    release: String,
    #[arg(long)]
    request: PathBuf,
}
fn main() -> Result<()> {
    let cli = Cli::parse();
    let registry = Registry::open(&cli.registry, &cli.registry_sha256)?;
    let request: Request = serde_json::from_slice(&read_bounded(&cli.request, MAX_REQUEST_BYTES)?)?;
    let active = registry.load(&cli.package_root, &cli.region, &cli.release)?;
    let mut stdout = io::stdout().lock();
    serde_json::to_writer(&mut stdout, &active.execute(request)?)?;
    writeln!(stdout)?;
    Ok(())
}
