use anyhow::{Context, Result};
use spector_api::{grpc::GrpcCore, http, App};
use spector_config::Config;
use spector_core::{EventStore, RuntimeMode, TenantId};
use spector_eta::EtaEngine;
use spector_storage::PostgresStore;
use spector_traffic::TrafficGraph;
use std::path::Path;
use std::sync::Arc;
use tokio::{net::TcpListener, task::JoinSet};
use tokio_stream::wrappers::TcpListenerStream;
use tokio_util::sync::CancellationToken;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("info,tower_http=warn")),
        )
        .json()
        .init();
    let runtime_mode: RuntimeMode = match std::env::var("SPECTOR_RUNTIME_MODE") {
        Ok(value) => value.parse()?,
        Err(std::env::VarError::NotPresent) => RuntimeMode::Sandbox,
        Err(_) => anyhow::bail!("invalid SPECTOR_RUNTIME_MODE"),
    };
    let args: Vec<_> = std::env::args().skip(1).collect();
    if let [mode, tenant, graph] = args.as_slice() {
        if mode == "--build-traffic" {
            let tenant = TenantId::new(tenant.parse().context("invalid tenant UUID")?)?;
            let graph = TrafficGraph::load(Path::new(graph))?;
            let url = std::env::var("DATABASE_URL").context("DATABASE_URL required")?;
            let store = PostgresStore::connect(&url, 2).await?;
            store
                .bind_runtime_mode(runtime_mode)
                .await
                .context("database runtime identity mismatch or unavailable")?;
            let as_of = spector_telemetry::now_ms();
            let records = store.traffic_records(tenant, as_of).await?;
            let snapshot =
                tokio::task::spawn_blocking(move || graph.build(tenant, as_of, records)).await??;
            anyhow::ensure!(
                spector_telemetry::now_ms() < snapshot.meta().expires_at_ms,
                "traffic computation exceeded freshness budget; refusing publication"
            );
            let published = store.publish_traffic(&snapshot).await?;
            tracing::info!(published, graph_sha256=%snapshot.meta().graph_sha256,
                as_of_ms=snapshot.meta().as_of_ms, observed_edges=snapshot.meta().observed_edges,
                "traffic window computed");
            store.close().await;
            return Ok(());
        }
    }
    let mode = args.first().map(String::as_str);
    let prune = match args.as_slice() {
        [] => None,
        [mode] if mode == "--migrate-only" => None,
        [mode, days, limit] if mode == "--prune-telemetry" => {
            let days: u32 = days.parse().context("invalid retention days")?;
            let limit: u32 = limit.parse().context("invalid prune limit")?;
            anyhow::ensure!(
                (2..=90).contains(&days) && (1..=10000).contains(&limit),
                "retention 2..90 days, batch 1..10000"
            );
            Some((days, limit))
        }
        _ => {
            anyhow::bail!("usage: spector-backend [--migrate-only | --prune-telemetry DAYS LIMIT | --build-traffic TENANT_UUID GRAPH_PATH]")
        }
    };
    let config = Config::from_env()?;
    let store =
        Arc::new(PostgresStore::connect(&config.database_url, config.db_max_connections).await?);
    let auto_migrate = match std::env::var("SPECTOR_AUTO_MIGRATE") {
        Ok(value) => value
            .parse::<bool>()
            .context("invalid SPECTOR_AUTO_MIGRATE")?,
        Err(std::env::VarError::NotPresent) => true,
        Err(_) => anyhow::bail!("invalid SPECTOR_AUTO_MIGRATE"),
    };
    if mode == Some("--migrate-only") || (auto_migrate && prune.is_none()) {
        store.migrate().await?;
    }
    store.ready().await?;
    store.bind_runtime_mode(runtime_mode).await.context(
        "database runtime identity mismatch, nonempty unmarked production database or unavailable",
    )?;
    if let Some((days, limit)) = prune {
        let result = store.prune_telemetry(days, limit).await?;
        tracing::info!(
            cutoff_ms = result.cutoff_ms,
            cleared_locations = result.cleared_locations,
            deleted_samples = result.deleted_samples,
            "telemetry retention batch completed"
        );
        store.close().await;
        return Ok(());
    }
    if mode == Some("--migrate-only") {
        tracing::info!("database migrations applied");
        store.close().await;
        return Ok(());
    }
    // Bind both before spawning listeners, fail atomically if either is unavailable.
    let http_listener = TcpListener::bind(config.http_addr)
        .await
        .context("HTTP bind failed")?;
    let grpc_listener = TcpListener::bind(config.grpc_addr)
        .await
        .context("gRPC bind failed")?;
    let cancel = CancellationToken::new();
    let mut app = App::new(
        store.clone(),
        config.auth,
        config.concurrency_limit,
        config.request_timeout,
    )
    .with_telemetry(store.clone())
    .with_fleet(store.clone())
    .with_trip(store.clone())
    .with_dispatch(store.clone())
    .with_runtime_mode(runtime_mode);
    if let Some(path) = std::env::var_os("SPECTOR_TRAFFIC_GRAPH_PATH") {
        let graph =
            Arc::new(TrafficGraph::load(Path::new(&path)).context("load pinned traffic graph")?);
        tracing::info!(graph_sha256=%graph.sha(), "traffic graph enabled");
        let eta = Arc::new(EtaEngine::new(graph.clone()).context("prepare pinned ETA engine")?);
        app = app.with_traffic(graph, store.clone()).with_eta(eta);
    }
    app.ready().await?;
    let router = http::router(app.clone(), config.request_timeout);
    let grpc = GrpcCore::new(app);
    let (mut reporter, health) = tonic_health::server::health_reporter();
    reporter
        .set_serving::<spector_api::proto::core_service_server::CoreServiceServer<GrpcCore>>()
        .await;
    let mut servers: JoinSet<Result<()>> = JoinSet::new();
    let http_stop = cancel.clone();
    servers.spawn(async move {
        axum::serve(http_listener, router)
            .with_graceful_shutdown(http_stop.cancelled_owned())
            .await
            .context("HTTP server failed")
    });
    let grpc_stop = cancel.clone();
    let grpc_timeout = config.request_timeout + std::time::Duration::from_secs(1);
    servers.spawn(async move {
        tonic::transport::Server::builder()
            .timeout(grpc_timeout)
            .concurrency_limit_per_connection(64)
            .add_service(health)
            .add_service(grpc.service())
            .serve_with_incoming_shutdown(
                TcpListenerStream::new(grpc_listener),
                grpc_stop.cancelled_owned(),
            )
            .await
            .context("gRPC server failed")
    });
    tracing::info!(http=%config.http_addr, grpc=%config.grpc_addr, "Spector Core online");
    let mut failure = None;
    tokio::select! {
        signal = shutdown_signal() => {
            if let Err(err) = signal { failure = Some(err); }
        },
        ended = servers.join_next() => {
            failure = Some(match ended {
                Some(Ok(Err(err))) => err,
                Some(Err(err)) => anyhow::Error::new(err),
                _ => anyhow::anyhow!("server exited unexpectedly"),
            });
        }
    }
    cancel.cancel();
    reporter
        .set_not_serving::<spector_api::proto::core_service_server::CoreServiceServer<GrpcCore>>()
        .await;
    let drain = async {
        while let Some(result) = servers.join_next().await {
            match result {
                Ok(Ok(())) => {}
                Ok(Err(err)) => {
                    if failure.is_none() {
                        failure = Some(err);
                    }
                }
                Err(err) => {
                    if failure.is_none() {
                        failure = Some(err.into());
                    }
                }
            }
        }
    };
    if tokio::time::timeout(config.shutdown_timeout, drain)
        .await
        .is_err()
    {
        tracing::warn!("graceful shutdown deadline exceeded");
        servers.abort_all();
        while servers.join_next().await.is_some() {}
    }
    if tokio::time::timeout(config.shutdown_timeout, store.close())
        .await
        .is_err()
    {
        tracing::warn!("database pool shutdown deadline exceeded");
    }
    tracing::info!("Spector Core stopped");
    failure.map_or(Ok(()), Err)
}

async fn shutdown_signal() -> Result<()> {
    #[cfg(unix)]
    {
        let mut terminate =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
        tokio::select! {
            result = tokio::signal::ctrl_c() => result?,
            _ = terminate.recv() => {}
        }
    }
    #[cfg(not(unix))]
    tokio::signal::ctrl_c().await?;
    Ok(())
}
