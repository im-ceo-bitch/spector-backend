use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use spector_map_data::{model::Manifest, Catalog};
use std::{
    io::{self, Write},
    path::PathBuf,
};

#[derive(Parser)]
#[command(
    name = "spector-map-data",
    version,
    about = "Spector private map dataset administration"
)]
struct Cli {
    #[arg(long, default_value = "data/maps")]
    root: PathBuf,
    #[command(subcommand)]
    command: Command,
}
#[derive(Subcommand)]
enum Command {
    /// Verify a trusted release manifest without importing.
    Validate { manifest: PathBuf },
    /// Import, verify and optionally activate a complete immutable release.
    Sync {
        manifest: PathBuf,
        #[arg(long)]
        activate: bool,
    },
    /// Activate an existing validated release (including rollback).
    Activate { region: String, release: String },
    /// List published versions for a region.
    List { region: String },
    /// Show active or selected release metadata and quality report.
    Inspect {
        region: String,
        #[arg(long)]
        release: Option<String>,
    },
    /// Select upstream OSM IDs with sparse, regional memory use.
    SelectOsm {
        pbf: PathBuf,
        output: PathBuf,
        #[arg(long, allow_hyphen_values = true)]
        bbox: spector_map_data::regional::Bounds,
        #[arg(long, default_value_t = 4_000_000)]
        max_ids: usize,
    },
    /// Compute stable content hash and regional inventory for a pinned release.
    Audit {
        region: String,
        #[arg(long)]
        release: String,
        #[arg(long, allow_hyphen_values = true)]
        bbox: spector_map_data::regional::Bounds,
    },
    /// Build an immutable cross-source place identity and review overlay.
    Fuse {
        region: String,
        #[arg(long)]
        release: String,
        #[arg(long)]
        output: PathBuf,
        /// Use the same regional policy JSON as the road graph builder.
        #[arg(long)]
        region_policy: Option<PathBuf>,
    },
    /// Read a normalized map record by stable identity.
    Get {
        region: String,
        dataset: String,
        kind: String,
        id: String,
        #[arg(long)]
        release: Option<String>,
    },
    /// Read a bounded page for downstream consumers.
    Scan {
        region: String,
        #[arg(long)]
        release: Option<String>,
        #[arg(long)]
        after: Option<String>,
        #[arg(long, default_value_t = 100)]
        limit: usize,
    },
}
fn output(v: &impl serde::Serialize) -> Result<()> {
    let mut out = io::stdout().lock();
    serde_json::to_writer_pretty(&mut out, v)?;
    out.write_all(b"\n")?;
    Ok(())
}
fn main() -> Result<()> {
    let cli = Cli::parse();
    let catalog = Catalog::new(cli.root);
    match cli.command {
        Command::Validate { manifest } => {
            let m = Manifest::load(&manifest)?;
            output(&m)
        }
        Command::Sync { manifest, activate } => output(&catalog.sync(&manifest, activate)?),
        Command::Activate { region, release } => output(&catalog.activate(&region, &release)?),
        Command::List { region } => output(&catalog.list(&region)?),
        Command::Inspect { region, release } => {
            output(&catalog.open(&region, release.as_deref())?.meta)
        }
        Command::SelectOsm {
            pbf,
            output: path,
            bbox,
            max_ids,
        } => output(&spector_map_data::selection::select(
            &pbf, bbox, &path, max_ids,
        )?),
        Command::Audit {
            region,
            release,
            bbox,
        } => {
            let snapshot = catalog.open(&region, Some(&release))?;
            output(&spector_map_data::regional::audit(&snapshot, bbox)?)
        }
        Command::Fuse {
            region,
            release,
            output: path,
            region_policy,
        } => {
            let snapshot = catalog.open(&region, Some(&release))?;
            if let Some(policy) = region_policy {
                output(&spector_map_data::fusion::fuse_with_policy(
                    &snapshot, &path, &policy,
                )?)
            } else {
                output(&spector_map_data::fusion::fuse(&snapshot, &path)?)
            }
        }
        Command::Get {
            region,
            dataset,
            kind,
            id,
            release,
        } => {
            let s = catalog.open(&region, release.as_deref())?;
            output(&s.get(&dataset, &kind, &id)?.context("record not found")?)
        }
        Command::Scan {
            region,
            release,
            after,
            limit,
        } => {
            let s = catalog.open(&region, release.as_deref())?;
            output(&s.scan(after.as_deref(), limit)?)
        }
    }
}
