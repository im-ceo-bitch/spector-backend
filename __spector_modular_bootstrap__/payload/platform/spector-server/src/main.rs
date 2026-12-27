mod maps;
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
    if runtime_mode == RuntimeMode::Production {
        anyhow::ensure!(
            !std::env::vars_os()
                .any(|(key, _)| key.to_string_lossy().starts_with("SPECTOR_MOBILE_")),
            "production cannot contain sandbox mobile origin settings"
        );
    }
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args == ["--maps-v2"] {
        anyhow::ensure!(
            runtime_mode == RuntimeMode::Sandbox,
            "Maps V2 is sandbox-only"
        );
        return maps::run().await;
    }
    if let [mode, tenant, graph] = args.as_slice() {
        if mode == "--build-traffic" {
            let tenant = TenantId::new(tenant.parse().context("invalid tenant UUID")?)?;
            let graph = TrafficGraph::load(Path::new(graph))?;
            verify_graph_pin(&graph, runtime_mode)?;
            let url = std::env::var("DATABASE_URL").context("DATABASE_URL required")?;
            if runtime_mode == RuntimeMode::Production {
                PostgresStore::validate_production_url(&url)?;
            }
            let store = PostgresStore::connect(&url, 2).await?;
            store.verify_schema().await?;
            store
                .verify_runtime_mode(runtime_mode)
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
    let config = Config::from_env(runtime_mode)?;
    if runtime_mode == RuntimeMode::Production {
        PostgresStore::validate_production_url(&config.database_url)?;
    }
    let auto_migrate = match std::env::var("SPECTOR_AUTO_MIGRATE") {
        Ok(value) => value
            .parse::<bool>()
            .context("invalid SPECTOR_AUTO_MIGRATE")?,
        Err(std::env::VarError::NotPresent) => runtime_mode == RuntimeMode::Sandbox,
        Err(_) => anyhow::bail!("invalid SPECTOR_AUTO_MIGRATE"),
    };
    anyhow::ensure!(
        runtime_mode != RuntimeMode::Production || !auto_migrate || mode == Some("--migrate-only"),
        "production requires a separate explicit migration step"
    );
    let store =
        Arc::new(PostgresStore::connect(&config.database_url, config.db_max_connections).await?);
    let migrating = mode == Some("--migrate-only") || (auto_migrate && prune.is_none());
    if migrating {
        store
            .preflight_migration(runtime_mode)
            .await
            .context("database runtime marker preflight failed")?;
        store.migrate().await?;
        store
            .bind_runtime_mode(runtime_mode)
            .await
            .context("database runtime marker initialization failed")?;
    }
    store.verify_schema().await?;
    store
        .verify_runtime_mode(runtime_mode)
        .await
        .context("database runtime marker mismatch or missing")?;
    store.ready().await?;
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
    // Separate migration/maintenance pool from the serving pool.
    store.close().await;
    let store = Arc::new(
        PostgresStore::connect_serving(
            &config.database_url,
            config.db_max_connections,
            config.request_timeout,
        )
        .await?,
    );
    store.verify_schema().await?;
    store.verify_runtime_mode(runtime_mode).await?;
    if runtime_mode == RuntimeMode::Production {
        store.verify_production_role().await?;
    }
    // Bind all listeners before spawning any, fail atomically on conflict.
    let http_listener = TcpListener::bind(config.http_addr)
        .await
        .context("HTTP bind failed")?;
    let grpc_listener = TcpListener::bind(config.grpc_addr)
        .await
        .context("gRPC bind failed")?;
    let observability_listener = match config.observability_http_addr {
        Some(addr) => Some(
            TcpListener::bind(addr)
                .await
                .context("observability bind failed")?,
        ),
        None => None,
    };
    let cancel = CancellationToken::new();
    let mut app = App::new(
        store.clone(),
        config.auth,
        config.concurrency_limit,
        config.request_timeout,
    )
    .with_cpu_workers(config.cpu_workers.min(config.concurrency_limit))
    .with_telemetry(store.clone())
    .with_fleet(store.clone())
    .with_trip(store.clone())
    .with_dispatch(store.clone())
    .with_fare(store.clone())
    .with_demand(store.clone())
    .with_mobility(store.clone())
    .with_enterprise(store.clone())
    .with_runtime_mode(runtime_mode);
    if runtime_mode == RuntimeMode::Sandbox {
        app = app.with_simulation();
    }
    let mut mobile_map_routes = None;
    let access_path = std::env::var_os("SPECTOR_MOBILE_ACCESS_PATH");
    let access_sha = std::env::var("SPECTOR_MOBILE_ACCESS_SHA256").ok();
    anyhow::ensure!(
        access_path.is_some() == access_sha.is_some()
            && (access_path.is_none()
                || (std::env::var_os("SPECTOR_TRAFFIC_GRAPH_PATH").is_some()
                    && std::env::var_os("SPECTOR_MOBILE_GAZETTEER_PATH").is_some())),
        "access layer requires both pins, graph and gazetteer"
    );
    let search_overlay_path = std::env::var_os("SPECTOR_MOBILE_SEARCH_OVERLAY_PATH");
    let search_overlay_sha = std::env::var("SPECTOR_MOBILE_SEARCH_OVERLAY_SHA256").ok();
    anyhow::ensure!(
        search_overlay_path.is_some() == search_overlay_sha.is_some()
            && (search_overlay_path.is_none()
                || (std::env::var_os("SPECTOR_TRAFFIC_GRAPH_PATH").is_some()
                    && std::env::var_os("SPECTOR_MOBILE_GAZETTEER_PATH").is_some())),
        "search overlay requires both pins, graph and gazetteer"
    );

    anyhow::ensure!(
        std::env::var_os("SPECTOR_EXPECTED_GRAPH_SHA256").is_none()
            || std::env::var_os("SPECTOR_TRAFFIC_GRAPH_PATH").is_some(),
        "expected graph hash configured but graph missing"
    );
    if let Some(path) = std::env::var_os("SPECTOR_TRAFFIC_GRAPH_PATH") {
        let graph =
            Arc::new(TrafficGraph::load(Path::new(&path)).context("load pinned traffic graph")?);
        verify_graph_pin(&graph, runtime_mode)?;
        tracing::info!(graph_sha256=%graph.sha(), "traffic graph enabled");
        let eta = Arc::new(EtaEngine::new(graph.clone()).context("prepare pinned ETA engine")?);
        if let Some(gazetteer_path) = std::env::var_os("SPECTOR_MOBILE_GAZETTEER_PATH") {
            anyhow::ensure!(
                runtime_mode == RuntimeMode::Sandbox,
                "mobile maps origin is sandbox-only"
            );
            let artifact = spector_geocoding::storage::load(Path::new(&gazetteer_path))?;
            let gazetteer_sha = spector_geocoding::storage::fingerprint(&artifact)?;
            let archive = std::env::var("SPECTOR_MOBILE_MAP_ARCHIVE_PATH")
                .context("mobile map archive required")?;
            let sha =
                std::env::var("SPECTOR_MOBILE_MAP_SHA256").context("mobile map SHA required")?;
            let base = std::env::var("SPECTOR_MOBILE_MAP_BASE_URL")
                .context("public map origin required")?;
            let glyphs = std::env::var("SPECTOR_MOBILE_MAP_GLYPHS_URL").ok();
            let assets_path = std::env::var_os("SPECTOR_MOBILE_MAP_ASSETS_PATH");
            let assets_sha = std::env::var("SPECTOR_MOBILE_MAP_ASSETS_SHA256").ok();
            anyhow::ensure!(
                assets_path.is_some() == assets_sha.is_some(),
                "map asset directory and SHA must be paired"
            );
            let assets = assets_path
                .as_ref()
                .zip(assets_sha.as_deref())
                .map(|(path, sha)| {
                    spector_maps_delivery::assets::Assets::open(Path::new(path), sha)
                })
                .transpose()?;
            let pack = spector_maps_delivery::pack::Pack::open(Path::new(&archive), &sha)?;
            anyhow::ensure!(
                pack.manifest.graph_sha256 == graph.sha()
                    && pack.manifest.gazetteer_sha256 == gazetteer_sha,
                "map, graph and gazetteer must match exactly"
            );
            let access = access_path
                .as_ref()
                .zip(access_sha.as_deref())
                .map(|(path, hash)| {
                    let index = spector_geocoding::access::load(
                        Path::new(path),
                        hash,
                        &artifact,
                        &graph.shared_graph(),
                    )?;
                    anyhow::ensure!(
                        index.data().bounds == pack.manifest.bounds,
                        "access and visual coverage must match"
                    );
                    Ok::<_, anyhow::Error>(index)
                })
                .transpose()?;
            let mut engine = if let Some((path, hash)) = search_overlay_path
                .as_ref()
                .zip(search_overlay_sha.as_deref())
            {
                let overlay = spector_geocoding::overlay::load(Path::new(path), hash, &artifact)?;
                anyhow::ensure!(
                    pack.manifest.fusion.as_ref() == Some(&overlay.data().fusion)
                        && pack.manifest.bounds == overlay.data().bounds,
                    "search and visual fusion releases/coverage must match"
                );
                spector_geocoding::Engine::from_shared_with_overlay(
                    artifact,
                    graph.shared_graph(),
                    overlay,
                )?
            } else {
                spector_geocoding::Engine::from_shared(artifact, graph.shared_graph())?
            };
            if let Some(index) = access {
                engine = engine.with_access(index)?;
            }
            let release = serde_json::json!({"version":pack.sha256,"graph_sha256":pack.manifest.graph_sha256,"gazetteer_sha256":gazetteer_sha,"bounds":pack.manifest.bounds,"min_zoom":pack.manifest.min_zoom,"max_zoom":pack.manifest.max_zoom,"attribution":pack.manifest.attribution(),"labels_available":glyphs.is_some() || assets.is_some(),"assets_sha256":assets.as_ref().map(|a| &a.sha256),"search_version":"saudi-search-v2","search_overlay_sha256":engine.overlay_sha256(),"pickup_version":"saudi-pickup-v2","access_sha256":engine.access_sha256()});
            mobile_map_routes = Some(spector_maps_delivery::service::content_router_with_assets(
                pack, &base, glyphs, 8, assets,
            )?);
            app = app.with_mobile_maps(engine, release);
        }
        app = app.with_traffic(graph, store.clone()).with_eta(eta);
    }
    if let Some(path) = std::env::var_os("SPECTOR_MOBILE_SIMULATION_SCENARIO_PATH") {
        anyhow::ensure!(
            runtime_mode == RuntimeMode::Sandbox,
            "mobile simulation is sandbox-only"
        );
        let bytes = std::fs::read(path)?;
        anyhow::ensure!(bytes.len() <= 1024 * 1024, "scenario template too large");
        let scenario: spector_simulation::Scenario = serde_json::from_slice(&bytes)?;
        app = app.with_mobile_scenario(scenario)?;
    }
    let mut mobile_http = None;
    if let Ok(sessions) = std::env::var("SPECTOR_MOBILE_SESSIONS_JSON") {
        if runtime_mode == RuntimeMode::Sandbox {
            anyhow::ensure!(
                std::env::var_os("SPECTOR_TRAFFIC_GRAPH_PATH").is_some(),
                "mobile sandbox requires a pinned graph"
            );
            let addr: std::net::SocketAddr = std::env::var("SPECTOR_MOBILE_HTTP_ADDR")
                .unwrap_or_else(|_| "127.0.0.1:8081".into())
                .parse()
                .context("invalid mobile HTTP address")?;
            anyhow::ensure!(addr.ip().is_loopback(), "mobile origin must bind loopback");
            let listener = TcpListener::bind(addr)
                .await
                .context("mobile HTTP bind failed")?;
            app = app
                .with_mobile(&sessions, store.clone())
                .context("invalid mobile sandbox session configuration")?;
            let mobile_batch: bool = std::env::var("SPECTOR_MOBILE_BATCH_DISPATCH")
                .unwrap_or_else(|_| "false".into())
                .parse()
                .context("invalid mobile batch flag")?;
            app = app.with_mobile_batch_dispatch(mobile_batch);
            let mut router = http::mobile_router(app.clone(), config.request_timeout);
            if let Some(maps) = mobile_map_routes.take() {
                router = router.merge(http::map_admission(maps, &app, config.request_timeout));
            }
            mobile_http = Some((listener, router));
            tracing::info!(mobile_http=%addr, "isolated sandbox passenger origin enabled");
        } else {
            anyhow::bail!("mobile sandbox sessions cannot be enabled in production");
        }
    }
    app.ready().await?;
    let router = http::router(app.clone(), config.request_timeout);
    let shutdown_app = app.clone();
    let grpc = GrpcCore::new(app);
    let (mut reporter, health) = tonic_health::server::health_reporter();
    reporter
        .set_serving::<spector_api::proto::core_service_server::CoreServiceServer<GrpcCore>>()
        .await;
    let mut servers: JoinSet<Result<()>> = JoinSet::new();
    if let Some(listener) = observability_listener {
        let stop = cancel.clone();
        let stats_store = store.clone();
        let router = http::observability_router(shutdown_app.clone()).route(
            "/v1/reliability/storage",
            axum::routing::get(move || {
                let stats_store = stats_store.clone();
                async move {
                    let (connections, idle) = stats_store.pool_stats();
                    (
                        [(axum::http::header::CACHE_CONTROL, "no-store")],
                        axum::Json(serde_json::json!({"connections": connections, "idle": idle})),
                    )
                }
            }),
        );
        servers.spawn(async move {
            axum::serve(listener, router)
                .with_graceful_shutdown(stop.cancelled_owned())
                .await
                .context("observability HTTP server failed")
        });
    }
    // Keep standard gRPC health responsive to DB outages, not just startup.
    let probe_app = shutdown_app.clone();
    let probe_stop = cancel.clone();
    servers.spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(2));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                _ = probe_stop.cancelled() => break,
                _ = interval.tick() => {
                    let healthy = probe_app.ready().await.is_ok();
                    reporter.set_service_status("", if healthy {
                        tonic_health::ServingStatus::Serving
                    } else {
                        tonic_health::ServingStatus::NotServing
                    }).await;
                    if healthy {
                        reporter.set_serving::<spector_api::proto::core_service_server::CoreServiceServer<GrpcCore>>().await;
                    } else {
                        reporter.set_not_serving::<spector_api::proto::core_service_server::CoreServiceServer<GrpcCore>>().await;
                    }
                }
            }
        }
        reporter.set_service_status("", tonic_health::ServingStatus::NotServing).await;
        reporter.set_not_serving::<spector_api::proto::core_service_server::CoreServiceServer<GrpcCore>>().await;
        Ok(())
    });
    // Background recovery owns no in-memory queue. PostgreSQL row locks and
    // due metadata coordinate independent replicas and resume after restart.
    let recovery_store = store.clone();
    let recovery_stop = cancel.clone();
    servers.spawn(async move {
        let mut interval=tokio::time::interval(std::time::Duration::from_secs(2));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                _=recovery_stop.cancelled()=>break,
                _=interval.tick()=>{
                    tokio::select! {
                        _=recovery_stop.cancelled()=>break,
                        result=recovery_store.recover_due_trips(16)=>{
                            match result {
                                Ok(n) if n>0=>tracing::info!(processed=n,"trip recovery batch committed"),
                                Ok(_)=>{},
                                Err(e)=>tracing::warn!(error=%e,"trip recovery batch failed; durable deadlines will be retried"),
                            }
                        }
                    }
                }
            }
        }
        Ok(())
    });
    // Native CORE-04 scheduler: queue is durable and opt-in per ordinary trip.
    // Startup validates bounds; defaults are small enough for pilot hardware.
    let batch_size: u32 = std::env::var("SPECTOR_DISPATCH_BATCH_SIZE")
        .unwrap_or_else(|_| "8".into())
        .parse()
        .context("invalid dispatch batch size")?;
    let window_ms: u64 = std::env::var("SPECTOR_DISPATCH_WINDOW_MS")
        .unwrap_or_else(|_| "1000".into())
        .parse()
        .context("invalid dispatch window")?;
    anyhow::ensure!(
        (1..=16).contains(&batch_size) && (250..=5000).contains(&window_ms),
        "dispatch batch/window out of bounds"
    );
    let dispatch_app = shutdown_app.clone();
    let dispatch_stop = cancel.clone();
    servers.spawn(async move {
        let mut interval=tokio::time::interval(std::time::Duration::from_millis(window_ms));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                _=dispatch_stop.cancelled()=>break,
                _=interval.tick()=>{
                    tokio::select! {
                        _=dispatch_stop.cancelled()=>break,
                        result=tokio::time::timeout(std::time::Duration::from_secs(20),dispatch_app.dispatch_queue_tick(batch_size))=>{
                            match result {
                                Ok(Ok(n)) if n>0=>tracing::debug!(processed=n,"dispatch queue batch committed"),
                                Ok(Ok(_))=>{},
                                Ok(Err(e))=>tracing::warn!(error=%e,"dispatch queue window deferred"),
                                Err(_)=>tracing::warn!("dispatch window timed out; durable leases recover"),
                            }
                        }
                    }
                }
            }
        }
        Ok(())
    });
    if let Some((listener, router)) = mobile_http {
        let mobile_stop = cancel.clone();
        servers.spawn(async move {
            axum::serve(listener, router)
                .with_graceful_shutdown(mobile_stop.cancelled_owned())
                .await
                .context("mobile HTTP server failed")
        });
    }
    let http_stop = cancel.clone();
    servers.spawn(async move {
        axum::serve(http_listener, router)
            .with_graceful_shutdown(http_stop.cancelled_owned())
            .await
            .context("HTTP server failed")
    });
    let grpc_stop = cancel.clone();
    let grpc_timeout = config.request_timeout + std::time::Duration::from_secs(2);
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
    shutdown_app.begin_draining();
    cancel.cancel();
    let drain = async {
        shutdown_app.wait_for_simulations().await;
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
        if failure.is_none() {
            failure = Some(anyhow::anyhow!("graceful shutdown deadline exceeded"));
        }
        servers.abort_all();
        while servers.join_next().await.is_some() {}
    }
    if tokio::time::timeout(config.shutdown_timeout, store.close())
        .await
        .is_err()
    {
        tracing::warn!("database pool shutdown deadline exceeded");
        if failure.is_none() {
            failure = Some(anyhow::anyhow!("database pool shutdown deadline exceeded"));
        }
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

/// Trust comes from an independently reviewed release hash, not merely a graph's
/// internally consistent checksum. Production may run an explicitly graph-free
/// control plane, but it cannot serve routing without a pinned artifact.
fn verify_graph_pin(graph: &TrafficGraph, mode: RuntimeMode) -> Result<()> {
    match std::env::var("SPECTOR_EXPECTED_GRAPH_SHA256") {
        Ok(hash) => anyhow::ensure!(hash == graph.sha(), "road graph release hash mismatch"),
        Err(std::env::VarError::NotPresent) if mode == RuntimeMode::Sandbox => {}
        _ => anyhow::bail!("production routing requires SPECTOR_EXPECTED_GRAPH_SHA256"),
    }
    Ok(())
}
