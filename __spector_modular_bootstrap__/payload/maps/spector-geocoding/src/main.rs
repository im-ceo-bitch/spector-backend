use anyhow::{ensure, Context, Result};
use clap::{Parser, Subcommand};
use serde::{de::DeserializeOwned, Serialize};
use spector_geocoding::{
    build,
    model::{PickupRequest, ReverseRequest, SearchRequest},
    storage, Engine,
};
use spector_map_data::Catalog;
use spector_road_graph::storage as graph_storage;
use std::{
    fs::File,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};
#[derive(Parser)]
#[command(
    version,
    about = "Regional geocoding and pickup intelligence (operator CLI)"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}
#[derive(Subcommand)]
enum Command {
    /// Compile a checksummed immutable gazetteer from the exact graph snapshot.
    Build {
        #[arg(long)]
        map_root: PathBuf,
        #[arg(long)]
        region: String,
        #[arg(long)]
        release: String,
        #[arg(long)]
        dataset: String,
        #[arg(long)]
        graph: PathBuf,
        #[arg(long)]
        output: PathBuf,
    },
    /// Build separate CDLA search layer pinned to the exact OSM graph and fusion release.
    BuildOverlay {
        #[arg(long)]
        map_root: PathBuf,
        #[arg(long)]
        region: String,
        #[arg(long)]
        release: String,
        #[arg(long)]
        gazetteer: PathBuf,
        #[arg(long)]
        fusion: PathBuf,
        #[arg(long)]
        fusion_sha256: String,
        #[arg(long, num_args = 4, allow_hyphen_values = true)]
        bounds: Vec<f64>,
        #[arg(long)]
        output: PathBuf,
    },
    /// Compile immutable ground-level pedestrian topology and pickup evidence.
    BuildAccess {
        #[arg(long)]
        map_root: PathBuf,
        #[arg(long)]
        region: String,
        #[arg(long)]
        release: String,
        #[arg(long)]
        gazetteer: PathBuf,
        #[arg(long)]
        graph: PathBuf,
        #[arg(long, num_args = 4, allow_hyphen_values = true)]
        bounds: Vec<f64>,
        #[arg(long)]
        output: PathBuf,
    },
    /// Inspect source and artifact counts, without opening the search indexes.
    Inspect { gazetteer: PathBuf },
    Search {
        gazetteer: PathBuf,
        #[arg(long)]
        graph: PathBuf,
        #[arg(long)]
        request: PathBuf,
    },
    Reverse {
        gazetteer: PathBuf,
        #[arg(long)]
        graph: PathBuf,
        #[arg(long)]
        request: PathBuf,
    },
    Pickup {
        gazetteer: PathBuf,
        #[arg(long, requires = "access_sha256")]
        access: Option<PathBuf>,
        #[arg(long, requires = "access")]
        access_sha256: Option<String>,
        #[arg(long)]
        graph: PathBuf,
        #[arg(long)]
        request: PathBuf,
    },
}
fn read<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let mut bytes = Vec::new();
    File::open(path)?.take(65_537).read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= 65_536, "request exceeds 64 KiB");
    serde_json::from_slice(&bytes).context("decode operator request")
}
fn output(value: &impl Serialize) -> Result<()> {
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
            graph,
            output: path,
        } => {
            let g = graph_storage::load(&graph)?;
            let snapshot = Catalog::new(map_root).open(&region, Some(&release))?;
            let artifact = build(&snapshot, &dataset, &g)?;
            let hash = storage::save(&artifact, &path)?;
            output(
                &serde_json::json!({"sha256":hash,"graph_sha256":artifact.graph_sha256,"source":artifact.source,"stats":artifact.stats}),
            )
        }
        Command::BuildOverlay {
            map_root,
            region,
            release,
            gazetteer,
            fusion,
            fusion_sha256,
            bounds,
            output: path,
        } => {
            let a = storage::load(&gazetteer)?;
            let snapshot = Catalog::new(map_root).open(&region, Some(&release))?;
            let selection =
                spector_geocoding::fusion::Selection::open(&snapshot, &fusion, &fusion_sha256)?;
            let b: [f64; 4] = bounds
                .try_into()
                .map_err(|_| anyhow::anyhow!("bounds require west south east north"))?;
            let o = spector_geocoding::overlay::build(&snapshot, &a, &selection, b)?;
            let sha = spector_geocoding::overlay::save(&o, &a, &path)?;
            output(
                &serde_json::json!({"sha256":sha,"entries":o.entries.len(),"fusion":o.fusion,"bounds":o.bounds}),
            )?;
            Ok(())
        }
        Command::BuildAccess {
            map_root,
            region,
            release,
            gazetteer,
            graph,
            bounds,
            output: path,
        } => {
            let a = storage::load(&gazetteer)?;
            let g = graph_storage::load(&graph)?;
            let snapshot = Catalog::new(map_root).open(&region, Some(&release))?;
            let b: [f64; 4] = bounds
                .try_into()
                .map_err(|_| anyhow::anyhow!("bounds require west south east north"))?;
            let data = spector_geocoding::access::build(&snapshot, &a, &g, b)?;
            let sha = spector_geocoding::access::save(&data, &a, &g, &path)?;
            output(
                &serde_json::json!({"sha256":sha,"graph_sha256":data.graph_sha256,"gazetteer_sha256":data.gazetteer_sha256,"bounds":data.bounds,"stats":data.stats}),
            )
        }
        Command::Inspect { gazetteer } => {
            let a = storage::load(&gazetteer)?;
            output(
                &serde_json::json!({"sha256":storage::fingerprint(&a)?,"graph_sha256":a.graph_sha256,"source":a.source,"stats":a.stats}),
            )
        }
        Command::Search {
            gazetteer,
            graph,
            request,
        } => {
            let r: SearchRequest = read(&request)?;
            let g = graph_storage::load(&graph)?;
            output(&Engine::new(storage::load(&gazetteer)?, &g)?.search(r)?)
        }
        Command::Reverse {
            gazetteer,
            graph,
            request,
        } => {
            let r: ReverseRequest = read(&request)?;
            let g = graph_storage::load(&graph)?;
            output(&Engine::new(storage::load(&gazetteer)?, &g)?.reverse(r)?)
        }
        Command::Pickup {
            gazetteer,
            access,
            access_sha256,
            graph,
            request,
        } => {
            let r: PickupRequest = read(&request)?;
            let g = graph_storage::load(&graph)?;
            let a = storage::load(&gazetteer)?;
            let overlay = access
                .as_ref()
                .zip(access_sha256.as_deref())
                .map(|(p, h)| spector_geocoding::access::load(p, h, &a, &g))
                .transpose()?;
            let mut engine = Engine::new(a, &g)?;
            if let Some(index) = overlay {
                engine = engine.with_access(index)?;
            }
            output(&engine.pickup(r)?)
        }
    }
}
