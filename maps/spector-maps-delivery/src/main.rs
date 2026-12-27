use anyhow::Result;
use clap::{Parser, Subcommand};
use spector_map_data::Catalog;
use spector_maps_delivery::{
    model::Options,
    pack::{self, Pack},
    service,
};
use std::{net::SocketAddr, path::PathBuf};
#[derive(Parser)]
#[command(
    version,
    about = "Spector regional vector map publisher and read-only HTTP origin"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}
#[derive(Subcommand)]
enum Command {
    Build {
        #[arg(long)]
        map_root: PathBuf,
        #[arg(long)]
        region: String,
        #[arg(long)]
        release: String,
        #[arg(long)]
        graph: PathBuf,
        #[arg(long)]
        gazetteer: PathBuf,
        #[arg(long)]
        output: PathBuf,
        #[arg(long, requires = "fusion_sha256")]
        fusion: Option<PathBuf>,
        #[arg(long, requires = "fusion")]
        fusion_sha256: Option<String>,
        /// W,S,E,N operator-approved tile coverage inside observed source extent.
        #[arg(long, allow_hyphen_values = true)]
        bounds: Option<String>,
        #[arg(long, default_value_t = 8)]
        min_zoom: u8,
        #[arg(long, default_value_t = 17)]
        max_zoom: u8,
        #[arg(long, default_value_t = 50_000)]
        max_tiles: usize,
    },
    Audit {
        /// Include per-language label glyph requirements using the display fallback chain.
        #[arg(long)]
        display_labels: bool,
        #[arg(long)]
        archive: PathBuf,
        #[arg(long)]
        sha256: String,
    },
    Inspect {
        #[arg(long)]
        archive: PathBuf,
        #[arg(long)]
        sha256: String,
    },
    Serve {
        #[arg(long)]
        archive: PathBuf,
        #[arg(long)]
        sha256: String,
        #[arg(long, default_value = "127.0.0.1:8081")]
        listen: SocketAddr,
        #[arg(long, default_value = "http://127.0.0.1:8081")]
        base_url: String,
        #[arg(long, env = "SPECTOR_MAP_GLYPHS_URL")]
        glyphs_url: Option<String>,
        #[arg(long, requires = "assets_sha256")]
        assets: Option<PathBuf>,
        #[arg(long, requires = "assets")]
        assets_sha256: Option<String>,
        #[arg(long, default_value_t = 16)]
        concurrent_reads: usize,
    },
}
#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();
    match Cli::parse().command {
        Command::Build {
            map_root,
            region,
            release,
            graph,
            gazetteer,
            output,
            fusion,
            fusion_sha256,
            bounds,
            min_zoom,
            max_zoom,
            max_tiles,
        } => {
            let snapshot = Catalog::new(map_root).open(&region, Some(&release))?;
            let graph = spector_road_graph::storage::load(&graph)?;
            let gazetteer = spector_geocoding::storage::load(&gazetteer)?;
            let fusion = fusion
                .as_ref()
                .zip(fusion_sha256.as_deref())
                .map(|(p, h)| spector_maps_delivery::fusion::Selection::open(&snapshot, p, h))
                .transpose()?;
            let bounds = bounds
                .as_deref()
                .map(|s| -> Result<[f64; 4]> {
                    let v = s
                        .split(',')
                        .map(str::parse::<f64>)
                        .collect::<std::result::Result<Vec<_>, _>>()?;
                    v.try_into()
                        .map_err(|_| anyhow::anyhow!("bounds requires W,S,E,N"))
                })
                .transpose()?;
            let (manifest, sha256) = pack::build_with_coverage(
                &snapshot,
                &graph,
                &gazetteer,
                &output,
                Options {
                    min_zoom,
                    max_zoom,
                    max_tiles,
                },
                fusion.as_ref(),
                bounds,
            )?;
            println!(
                "{}",
                serde_json::to_string_pretty(
                    &serde_json::json!({"sha256":sha256,"manifest":manifest})
                )?
            );
        }
        Command::Audit {
            archive,
            sha256,
            display_labels,
        } => {
            let pack = Pack::open(&archive, &sha256)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&spector_maps_delivery::audit::scan(
                    &pack,
                    display_labels
                )?)?
            );
        }
        Command::Inspect { archive, sha256 } => {
            let pack = Pack::open(&archive, &sha256)?;
            println!(
                "{}",
                serde_json::to_string_pretty(
                    &serde_json::json!({"sha256":sha256,"manifest":pack.manifest})
                )?
            );
        }
        Command::Serve {
            archive,
            sha256,
            listen,
            base_url,
            glyphs_url,
            assets,
            assets_sha256,
            concurrent_reads,
        } => {
            let assets = assets
                .as_ref()
                .zip(assets_sha256.as_deref())
                .map(|(p, h)| spector_maps_delivery::assets::Assets::open(p, h))
                .transpose()?;
            let app = service::content_router_with_assets(
                Pack::open(&archive, &sha256)?,
                &base_url,
                glyphs_url,
                concurrent_reads,
                assets,
            )?
            .route(
                "/health/live",
                axum::routing::get(|| async { axum::http::StatusCode::NO_CONTENT }),
            );
            let listener = tokio::net::TcpListener::bind(listen).await?;
            tracing::info!(%listen,"map origin ready");
            axum::serve(listener, app)
                .with_graceful_shutdown(async {
                    let _ = tokio::signal::ctrl_c().await;
                })
                .await?;
        }
    }
    Ok(())
}
