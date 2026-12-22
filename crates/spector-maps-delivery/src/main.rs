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
        #[arg(long, default_value_t = 8)]
        min_zoom: u8,
        #[arg(long, default_value_t = 17)]
        max_zoom: u8,
        #[arg(long, default_value_t = 50_000)]
        max_tiles: usize,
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
            min_zoom,
            max_zoom,
            max_tiles,
        } => {
            let snapshot = Catalog::new(map_root).open(&region, Some(&release))?;
            let graph = spector_road_graph::storage::load(&graph)?;
            let gazetteer = spector_geocoding::storage::load(&gazetteer)?;
            let (manifest, sha256) = pack::build(
                &snapshot,
                &graph,
                &gazetteer,
                &output,
                Options {
                    min_zoom,
                    max_zoom,
                    max_tiles,
                },
            )?;
            println!(
                "{}",
                serde_json::to_string_pretty(
                    &serde_json::json!({"sha256":sha256,"manifest":manifest})
                )?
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
            concurrent_reads,
        } => {
            let app = service::router(
                Pack::open(&archive, &sha256)?,
                &base_url,
                glyphs_url,
                concurrent_reads,
            )?;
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
