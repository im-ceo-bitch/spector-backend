use anyhow::Result;
use clap::{Parser, Subcommand};
use serde_json::json;
use spector_map_data::Catalog;
use spector_road_graph::{
    build, build_regional,
    model::{BuildLimits, Coordinate},
    region::RegionPolicy,
    storage, WAY_POLICY_VERSION,
};
use std::{
    io::{self, Write},
    path::PathBuf,
};
#[derive(Parser)]
#[command(
    name = "spector-road-graph",
    version,
    about = "Pinned regional road graph administration"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}
#[derive(Subcommand)]
enum Command {
    /// Build a new immutable graph from a pinned Map Data Engine release.
    Build {
        #[arg(long, default_value = "data/maps")]
        map_root: PathBuf,
        #[arg(long)]
        region: String,
        #[arg(long)]
        release: String,
        #[arg(long)]
        dataset: String,
        #[arg(long)]
        output: PathBuf,
        /// Optional regional policy. Absent preserves legacy graph schema 1.
        #[arg(long)]
        region_policy: Option<PathBuf>,
    },
    /// Validate checksum, graph topology and report.
    Inspect { graph: PathBuf },
    /// Locate nearby directed road segments (not full map matching).
    Snap {
        graph: PathBuf,
        #[arg(long, allow_hyphen_values = true)]
        lon: f64,
        #[arg(long, allow_hyphen_values = true)]
        lat: f64,
        #[arg(long, default_value_t = 100.0)]
        radius_m: f64,
        #[arg(long, default_value_t = 5)]
        limit: usize,
    },
    /// Query one explicit turn transition (not a full legal driving decision).
    Turn {
        graph: PathBuf,
        incoming: u32,
        outgoing: u32,
    },
}
fn output(value: &impl serde::Serialize) -> Result<()> {
    let mut w = io::stdout().lock();
    serde_json::to_writer_pretty(&mut w, value)?;
    writeln!(w)?;
    Ok(())
}
fn main() -> Result<()> {
    match Cli::parse().command {
        Command::Build {
            map_root,
            region,
            release,
            dataset,
            output: path,
            region_policy,
        } => {
            let snapshot = Catalog::new(map_root).open(&region, Some(&release))?;
            let a = match region_policy {
                Some(path) => build_regional(
                    &snapshot,
                    &dataset,
                    BuildLimits {
                        max_source_nodes: spector_road_graph::region::REGIONAL_SOURCE_NODES,
                        ..BuildLimits::default()
                    },
                    RegionPolicy::read(&path)?,
                )?,
                None => build(&snapshot, &dataset, BuildLimits::default())?,
            };
            let checksum = storage::save(&a, &path)?;
            output(&json!({
                "sha256":checksum, "profile":a.profile,
                "way_policy_version": WAY_POLICY_VERSION,
                "source":a.source, "stats":a.stats
            }))
        }
        Command::Inspect { graph } => {
            let g = storage::load(&graph)?;
            let a = g.artifact();
            output(&json!({"profile":a.profile,"source":a.source,"stats":a.stats}))
        }
        Command::Snap {
            graph,
            lon,
            lat,
            radius_m,
            limit,
        } => {
            let g = storage::load(&graph)?;
            output(&g.snap(Coordinate::new(lon, lat)?, radius_m, limit)?)
        }
        Command::Turn {
            graph,
            incoming,
            outgoing,
        } => {
            let g = storage::load(&graph)?;
            output(&json!({"explicit_turn_allowed":g.turn_allowed(incoming,outgoing)}))
        }
    }
}
