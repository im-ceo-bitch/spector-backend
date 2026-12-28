use anyhow::{Context, Result};
use spector_lab::{api, model::BUILD_ID, spatial, store::Store, worker};
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use std::{env, net::SocketAddr, time::Duration};
use tokio_util::sync::CancellationToken;

#[tokio::main]
async fn main() -> Result<()> {
    // Refuse accidental production use even if other Spector services run nearby.
    anyhow::ensure!(
        matches!(env::var("SPECTOR_LAB_MODE").as_deref(), Ok("sandbox")),
        "SPECTOR_LAB_MODE must be sandbox"
    );
    worker::validate_performance_config()?;
    tracing_subscriber::fmt()
        .with_target(false)
        .with_max_level(tracing::Level::INFO)
        .init();
    let url = env::var("SPECTOR_LAB_DATABASE_URL").context(
        "SPECTOR_LAB_DATABASE_URL is required; use a dedicated non-production database/role",
    )?;
    let options: PgConnectOptions = url
        .parse()
        .map_err(|_| anyhow::anyhow!("invalid Lab database URL"))?;
    // No fallback to DATABASE_URL.
    let token =
        env::var("SPECTOR_LAB_TOKEN").context("SPECTOR_LAB_TOKEN required (64 hex chars)")?;
    let auth = api::Auth::new(&token).context("invalid Lab token")?;
    drop(token);
    let bind: SocketAddr = env::var("SPECTOR_LAB_BIND")
        .unwrap_or_else(|_| "127.0.0.1:8092".to_string())
        .parse()
        .context("invalid Lab bind")?;
    anyhow::ensure!(
        bind.ip().is_loopback(),
        "Lab-01 listener must be loopback-only"
    );
    let pool = PgPoolOptions::new()
        .max_connections(5)
        .acquire_timeout(Duration::from_secs(4))
        .after_connect(|conn, _| {
            Box::pin(async move {
                sqlx::query("SET statement_timeout = '5s'")
                    .execute(&mut *conn)
                    .await?;
                sqlx::query("SET lock_timeout = '3s'")
                    .execute(&mut *conn)
                    .await?;
                Ok(())
            })
        })
        .connect_with(options.clone())
        .await
        .map_err(|_| anyhow::anyhow!("cannot connect to dedicated Lab database"))?;
    let (database, privileged): (String, bool) = sqlx::query_as(
        "SELECT current_database(), rolsuper OR rolcreaterole OR rolcreatedb OR rolbypassrls FROM pg_roles WHERE rolname=current_user"
    ).fetch_one(&pool).await.map_err(|_| anyhow::anyhow!("cannot verify Lab database identity"))?;
    anyhow::ensure!(
        (database == "spector_lab" || database.starts_with("spector_lab_")) && !privileged,
        "Lab requires a dedicated spector_lab database and an unprivileged role"
    );
    let store = Store(pool);
    store.verify_schema().await.map_err(|_| anyhow::anyhow!("Lab schema unavailable: apply db/001-foundation.sql then db/002-scenario-provenance.sql then db/003-hybrid-twin.sql then db/004-spatial-network.sql then db/005-paired-benchmark.sql then db/006-commercial.sql"))?;
    let network = match env::var_os("SPECTOR_LAB_GRAPH_FILE") {
        None => None,
        Some(path) => Some(std::sync::Arc::new(
            tokio::task::spawn_blocking(move || spatial::load(std::path::Path::new(&path)))
                .await
                .context("spatial startup task failed")?
                .context("configured MAPS-03 graph unavailable or invalid")?,
        )),
    };
    if let Some(n) = &network {
        tracing::info!(network_sha256=%n.network_sha256,"Pinned Riyadh/RUH network prepared");
    }
    let listener = tokio::net::TcpListener::bind(bind).await?;
    let stop = CancellationToken::new();
    let background = tokio::spawn(worker::serve_with_spatial(
        options,
        stop.clone(),
        network.clone(),
    ));
    let signal = stop.clone();
    tracing::info!(%bind, build=BUILD_ID, "Spector Mobility Lab sandbox listening");
    let result = axum::serve(
        listener,
        api::router_with_spatial(store.clone(), auth, network),
    )
    .with_graceful_shutdown(async move {
        shutdown_signal().await;
        signal.cancel();
    })
    .await;
    stop.cancel();
    background.await.context("Lab worker supervisor failed")?;
    store.0.close().await;
    result.context("Lab HTTP service ended")
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        if let Ok(mut terminate) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            tokio::select! { _ = tokio::signal::ctrl_c() => {}, _ = terminate.recv() => {} }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}
