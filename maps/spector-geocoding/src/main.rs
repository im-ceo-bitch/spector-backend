use anyhow::{ensure, Context, Result};
use clap::{Parser, Subcommand};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use spector_geocoding::{
    build,
    endpoint::EndpointRequest,
    journey::{StopCheck, StopSelection},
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
        /// Accept EndpointRequest JSON for directed pickup or drop-off.
        #[arg(long)]
        directed: bool,
        #[command(flatten)]
        files: StopFiles,
    },
    /// Check selected stops and compute a directed route on the pinned graph.
    Journey(StopFiles),
}

#[derive(clap::Args)]
struct StopFiles {
    gazetteer: PathBuf,
    #[arg(long, requires = "access_sha256")]
    access: Option<PathBuf>,
    #[arg(long, requires = "access")]
    access_sha256: Option<String>,
    #[arg(long)]
    graph: PathBuf,
    #[arg(long)]
    request: PathBuf,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct JourneyInput {
    graph_sha256: String,
    pickup: StopSelection,
    dropoff: StopSelection,
    driver: Option<spector_routing::model::DirectedPoint>,
    #[serde(default)]
    preceding_edges: Vec<u32>,
    #[serde(default)]
    avoid_tolls: bool,
    #[serde(default)]
    objective: spector_routing::model::Objective,
    #[serde(default)]
    priority: spector_routing::model::JourneyPriority,
    #[serde(default)]
    permitted_reversals: Vec<(u32, u32)>,
}

impl StopFiles {
    fn engine<'a>(&self, graph: &'a spector_road_graph::RoadGraph) -> Result<Engine<'a>> {
        let a = storage::load(&self.gazetteer)?;
        let layer = self
            .access
            .as_ref()
            .zip(self.access_sha256.as_deref())
            .map(|(p, h)| spector_geocoding::access::load(p, h, &a, graph))
            .transpose()?;
        let engine = Engine::new(a, graph)?;
        match layer {
            Some(index) => engine.with_access(index),
            None => Ok(engine),
        }
    }
}

fn journey(files: StopFiles) -> Result<()> {
    use spector_routing::{model::JourneyPolicy, RouteError, Router};
    let input: JourneyInput = read(&files.request)?;
    let graph = graph_storage::load(&files.graph)?;
    ensure!(
        graph.fingerprint() == input.graph_sha256,
        "journey graph mismatch"
    );
    let engine = files.engine(&graph)?;
    let selection = engine.validate_stops(input.pickup, input.dropoff, |_, _, _| true)?;
    let StopCheck::Ready { stops } = selection else {
        return output(&selection);
    };
    let router = Router::new(&graph)?;
    let request = stops.journey_request(input.driver, &input.preceding_edges);
    let policy = JourneyPolicy {
        priority: input.priority,
        objective: input.objective,
        avoid_tolls: input.avoid_tolls,
        permitted_reversals: &input.permitted_reversals,
    };
    let result = router.directed_journey(request, policy, Default::default(), None);
    match result {
        Ok(route) => {
            let route = route.with_requested_points(
                input.driver.map(|p| p.coordinate),
                stops.pickup().requested,
                stops.dropoff().requested,
            )?;
            output(&serde_json::json!({
                "status": "routed", "stops": stops, "journey": route,
                "operator_stop_policy_checked": false, "driver_gps_verified": false
            }))
        }
        Err(RouteError::NoRoute) => output(&serde_json::json!({"status": "no_route"})),
        Err(RouteError::NoSnap(role)) => {
            output(&serde_json::json!({"status":"no_snap", "role": role}))
        }
        Err(error) => Err(error.into()),
    }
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
        Command::Journey(files) => journey(files),
        Command::Pickup { directed, files } => {
            let graph = graph_storage::load(&files.graph)?;
            let engine = files.engine(&graph)?;
            if directed {
                output(&engine.resolve_endpoint(read::<EndpointRequest>(&files.request)?)?)
            } else {
                output(&engine.pickup(read::<PickupRequest>(&files.request)?)?)
            }
        }
    }
}
