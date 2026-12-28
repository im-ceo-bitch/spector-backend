//! Operator tool for the two regional pilots. See MAPS_07_08.md.
use anyhow::{ensure, Result};
use clap::{Parser, Subcommand};
use serde::Deserialize;
use spector_geocoding::journey::{
    navigation::{
        replay::{generate, Pack},
        Position, Request,
    },
    Router,
};
use spector_road_graph::storage;
use std::{
    collections::BTreeMap,
    fs::{File, OpenOptions},
    io::BufReader,
    path::{Path, PathBuf},
    sync::Arc,
};
mod server;

type Catalog = BTreeMap<String, Router<'static>>;
#[derive(Parser)]
struct Cli {
    #[arg(long)]
    cities: PathBuf,
    #[command(subcommand)]
    command: Command,
}
#[derive(Subcommand)]
enum Command {
    /// Write the synthetic replay contract for both renderers.
    Build { output: PathBuf },
    /// Serve a trusted offline map at the IPv4 loopback address.
    Serve {
        viewer: PathBuf,
        #[arg(long, default_value_t = 38730)]
        port: u16,
    },
}

#[derive(Deserialize)]
struct City {
    bounds: [f64; 4],
    pin: Pin,
}
#[derive(Deserialize)]
struct Pin {
    region_id: String,
    graph_sha256: String,
    graph_profile: String,
    map_release: String,
}
fn load(root: &Path) -> Result<Catalog> {
    let mut routers = BTreeMap::new();
    for id in ["uz-tashkent", "sa-riyadh-ruh"] {
        let path = root.join(id);
        let city: City =
            serde_json::from_reader(BufReader::new(File::open(path.join("city.json"))?))?;
        let g = storage::load(&path.join("objects/graph.zst"))?.with_snap_bounds(city.bounds)?;
        ensure!(
            g.fingerprint() == city.pin.graph_sha256
                && g.artifact().profile == city.pin.graph_profile
                && g.artifact().source.region == id
                && city.pin.region_id == id
                && g.artifact().source.map_release == city.pin.map_release,
            "region pin mismatch"
        );
        routers.insert(id.to_owned(), Router::from_shared(Arc::new(g))?);
    }
    Ok(routers)
}

fn build(routers: &Catalog, output: PathBuf) -> Result<()> {
    let anchors: BTreeMap<String, BTreeMap<String, Position>> =
        serde_json::from_str(include_str!("../../../regions/maps18/route-anchors.json"))?;
    let mut scenarios = Vec::new();
    for (region, router) in routers {
        let a = &anchors[region];
        let (center, approach, start, end, via) = match region.as_str() {
            "uz-tashkent" => (
                a["oybek"],
                [69.2658485, 41.2642196],
                [69.3619801, 41.2415535],
                a["oybek"],
                [69.2658485, 41.2642196],
            ),
            "sa-riyadh-ruh" => (
                a["olaya"],
                [46.7005984, 24.9628409],
                [46.6239402, 24.6770077],
                a["olaya"],
                [46.7005984, 24.9628409],
            ),
            _ => anyhow::bail!("unsupported city"),
        };
        for (id, origin, destination, excursion) in [
            ("airport", center, approach, None),
            ("city", start, end, None),
            ("detour", end, start, Some(via)),
        ] {
            eprintln!("calculating {region} {id}");
            let req = Request {
                region: region.to_owned(),
                graph_sha256: router.graph_sha256().to_owned(),
                origin,
                destination,
            };
            let s = generate(router, &req, id, excursion, id == "city")?;
            eprintln!(
                "{region} {id} {:.0} m, {} frames, {} plans",
                s.routes[0].distance_m,
                s.frames.len(),
                s.routes.len()
            );
            scenarios.push(s);
        }
    }
    let mut out = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(output)?;
    let bytes = serde_json::to_vec(&Pack {
        schema: 1,
        scenarios,
    })?;
    std::io::Write::write_all(&mut out, &bytes)?;
    Ok(())
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let routers = load(&cli.cities)?;
    match cli.command {
        Command::Build { output } => build(&routers, output),
        Command::Serve { viewer, port } => server::serve(routers, viewer, port),
    }
}
