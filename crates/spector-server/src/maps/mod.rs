//! MAPS-17 private, read-only Maps origin. Deliberately independent of Mobility storage.
mod release;
use anyhow::{ensure, Context, Result};
use axum::{
    body::to_bytes,
    extract::{Request, State},
    http::{header, HeaderValue, Method, StatusCode},
    response::{IntoResponse, Response},
    Json, Router,
};
use release::{Config, Runtime, Slot};
use serde::Deserialize;
use serde_json::{json, Value};
use spector_config::AuthRegistry;
use spector_geocoding::model::{PickupRequest, ReverseRequest, SearchRequest};
use spector_road_graph::{model::Coordinate, region::in_bounds};
use spector_route_matrix::{
    region::{Operation, ReleasePin, Request as GraphRequest, MAX_REQUEST_BYTES},
    spatial::ZoneMatrixRequest,
};
use std::{env, net::SocketAddr, path::PathBuf, sync::Arc, time::Duration};
use tokio::sync::{RwLock, Semaphore};
use tower::ServiceExt;

#[derive(Clone)]
struct App {
    slot: Arc<RwLock<Slot>>,
    keys: Arc<AuthRegistry>,
    workers: Arc<Semaphore>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Query {
    pin: ReleasePin,
    release_sha256: String,
    cost_model: String,
    mode: String,
    clock_mode: String,
    timeout_ms: u64,
    request: Value,
}
fn error(code: StatusCode, status: &str) -> Response {
    (code, Json(json!({"status":status,"result":null}))).into_response()
}
fn bad() -> Response {
    error(StatusCode::BAD_REQUEST, "INVALID_REQUEST")
}
fn budget() -> Response {
    error(StatusCode::SERVICE_UNAVAILABLE, "BUDGET_EXHAUSTED")
}
fn unavailable() -> Response {
    error(StatusCode::SERVICE_UNAVAILABLE, "DATA_UNAVAILABLE")
}
fn mismatch() -> Response {
    error(StatusCode::CONFLICT, "VERSION_MISMATCH")
}
fn inactive() -> Response {
    error(StatusCode::CONFLICT, "REGION_INACTIVE")
}

impl Runtime {
    fn compute(&self, op: &str, q: Query, now: i64) -> Result<Value, &'static str> {
        let invalid = "INVALID_REQUEST";
        let missing = "DATA_UNAVAILABLE";
        let graph = self.active.shared_graph();
        let check = |p: Coordinate| {
            if p.validate().is_err() {
                return Err(invalid);
            }
            if !graph.contains(p) || !in_bounds(p, self.bounds) {
                return Err("OUTSIDE_COVERAGE");
            }
            Ok(())
        };
        let v = q.request;
        let result = match op {
            "route" | "matrix" | "snap" => {
                let graph_op: Operation = match op {
                    "route" => Operation::Route {
                        request: serde_json::from_value(v).map_err(|_| invalid)?,
                    },
                    "matrix" => Operation::Matrix {
                        request: serde_json::from_value(v).map_err(|_| invalid)?,
                    },
                    _ => {
                        #[derive(Deserialize)]
                        #[serde(deny_unknown_fields)]
                        struct Snap {
                            coordinate: Coordinate,
                            radius_m: f64,
                            limit: usize,
                        }
                        let r: Snap = serde_json::from_value(v).map_err(|_| invalid)?;
                        Operation::Snap {
                            coordinate: r.coordinate,
                            radius_m: r.radius_m,
                            limit: r.limit,
                        }
                    }
                };
                match &graph_op {
                    Operation::Route { request: r } => {
                        check(r.origin)?;
                        check(r.destination)?;
                    }
                    Operation::Matrix { request: r } => {
                        for p in r.origins.iter().chain(&r.destinations) {
                            check(*p)?;
                        }
                    }
                    Operation::Snap { coordinate, .. } => check(*coordinate)?,
                    Operation::Inspect => return Err(invalid),
                }
                return self
                    .active
                    .execute(GraphRequest {
                        pin: q.pin,
                        operation: graph_op,
                    })
                    .map_err(|_| missing);
            }
            "eta" => {
                let r: spector_eta::RouteEtaRequest =
                    serde_json::from_value(v).map_err(|_| invalid)?;
                if r.graph_sha256 != q.pin.graph_sha256 {
                    return Err("VERSION_MISMATCH");
                }
                check(r.origin)?;
                check(r.destination)?;
                use spector_eta::EtaError;
                json!(self.eta.route(r, None, now).map_err(|e| match e {
                    EtaError::NoRoute => "NO_ROUTE",
                    EtaError::Budget => "BUDGET_EXHAUSTED",
                    EtaError::Invalid(_) => invalid,
                    _ => missing,
                })?)
            }
            "zones/lookup" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Lookup {
                    coordinate: Coordinate,
                    pin: spector_route_matrix::spatial::ReleasePin,
                }
                let r: Lookup = serde_json::from_value(v).map_err(|_| invalid)?;
                let z = self.zones.as_ref().ok_or(missing)?;
                if &r.pin != z.pin() {
                    return Err("VERSION_MISMATCH");
                }
                check(r.coordinate)?;
                json!(z.lookup(r.coordinate).map_err(|_| invalid)?)
            }
            "zones/matrix" => {
                let r: ZoneMatrixRequest = serde_json::from_value(v).map_err(|_| invalid)?;
                let z = self.zones.as_ref().ok_or(missing)?;
                if &r.pin != z.pin() {
                    return Err("VERSION_MISMATCH");
                }
                json!(z.zone_matrix(r).map_err(|_| "MATRIX_UNAVAILABLE")?)
            }
            "search" => {
                let r: SearchRequest = serde_json::from_value(v).map_err(|_| invalid)?;
                if let Some(p) = r.near {
                    check(p)?;
                }
                json!(self
                    .search
                    .as_ref()
                    .ok_or(missing)?
                    .search(r)
                    .map_err(|_| invalid)?)
            }
            "reverse" => {
                let r: ReverseRequest = serde_json::from_value(v).map_err(|_| invalid)?;
                check(r.coordinate)?;
                json!(self
                    .search
                    .as_ref()
                    .ok_or(missing)?
                    .reverse(r)
                    .map_err(|_| invalid)?)
            }
            "pickup" => {
                if graph.region().motorcar() {
                    return Err("UNSUPPORTED_MODE");
                }
                let r: PickupRequest = serde_json::from_value(v).map_err(|_| invalid)?;
                check(r.coordinate)?;
                if let Some(p) = r.driver_origin {
                    check(p)?;
                }
                json!(self
                    .search
                    .as_ref()
                    .ok_or(missing)?
                    .pickup(r)
                    .map_err(|_| invalid)?)
            }
            _ => return Err("UNSUPPORTED_OPERATION"),
        };
        Ok(json!({"status":"OK","result":result}))
    }
}
async fn handle(State(app): State<App>, req: Request) -> Response {
    let mut response = serve_one(app, req).await;
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    response
}
async fn serve_one(app: App, req: Request) -> Response {
    let auth = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|h| h.to_str().ok());
    let Ok(principal) = app.keys.authenticate(auth) else {
        return error(StatusCode::UNAUTHORIZED, "UNAUTHENTICATED");
    };
    let Ok(permit) = app.workers.try_acquire_owned() else {
        return error(StatusCode::TOO_MANY_REQUESTS, "BUSY");
    };
    let Ok(slot) = app.slot.try_read_owned() else {
        return error(StatusCode::SERVICE_UNAVAILABLE, "REGION_LOADING");
    };
    if slot.selected.retired() {
        return inactive();
    }
    if !slot.selected.permits(principal.tenant.as_uuid()) {
        return error(StatusCode::FORBIDDEN, "FORBIDDEN");
    }
    if !slot.selected.in_force() {
        return error(StatusCode::SERVICE_UNAVAILABLE, "POLICY_EXPIRED");
    }
    let Some(rt) = slot.runtime.as_ref() else {
        return unavailable();
    };
    let path = req.uri().path();
    if req.uri().query().is_some() {
        return bad();
    }
    let pin = rt.active.pin();
    let prefix = format!(
        "/maps/v2/regions/{}/releases/{}/",
        pin.region_id, pin.map_release
    );
    if req.method() == Method::GET {
        if path == "/maps/v2/regions" {
            return Json(json!({"regions":[slot.manifest()]})).into_response();
        }
        if path == format!("{prefix}manifest") {
            return Json(slot.manifest()).into_response();
        }
        if path.starts_with("/maps/v2/regions/") {
            return mismatch();
        }
        // Only content-addressed styles/tiles/assets. No V1 discovery alias on V2.
        if path.starts_with("/maps/") && path != "/maps/current.json" {
            if let Some(content) = &rt.content {
                return content
                    .clone()
                    .oneshot(req)
                    .await
                    .unwrap_or_else(|never| match never {});
            }
        }
        return error(StatusCode::NOT_FOUND, "NOT_FOUND");
    }
    if req.method() != Method::POST {
        return error(StatusCode::METHOD_NOT_ALLOWED, "METHOD_NOT_ALLOWED");
    }
    let Some(op) = path.strip_prefix(&prefix).map(str::to_owned) else {
        return mismatch();
    };
    if !req
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|h| h.to_str().ok())
        .is_some_and(|s| s.split(';').next() == Some("application/json"))
    {
        return bad();
    }
    let Ok(Ok(bytes)) = tokio::time::timeout(
        Duration::from_secs(3),
        to_bytes(req.into_body(), MAX_REQUEST_BYTES),
    )
    .await
    else {
        return bad();
    };
    let Ok(q) = serde_json::from_slice::<Query>(&bytes) else {
        return bad();
    };
    if q.pin.region_id != pin.region_id {
        return inactive();
    }
    if q.pin != *pin
        || q.release_sha256 != slot.selected.hash
        || q.cost_model != rt.active.cost_model()
    {
        return mismatch();
    }
    if q.mode != rt.public["mode"] || q.clock_mode != "server_utc" {
        return error(StatusCode::UNPROCESSABLE_ENTITY, "UNSUPPORTED_MODE");
    }
    if !(1..=30_000).contains(&q.timeout_ms) {
        return bad();
    }
    let timeout = Duration::from_millis(q.timeout_ms);
    let now = spector_telemetry::now_ms();
    // Keep both the lease and the worker permit alive if a client cancels.
    let task = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let Some(rt) = &slot.runtime else {
            return inactive();
        };
        let mut result = rt
            .compute(&op, q, now)
            .unwrap_or_else(|status| json!({"status":status,"result":null}));
        result["pin"] = json!(rt.active.pin());
        result["release_sha256"] = json!(slot.selected.hash);
        result["as_of_ms"] = json!(now);
        result["algorithm_version"] = json!("maps-17.1");
        result["cost_model"] = json!(rt.active.cost_model());
        result["traffic"] = json!("not_enabled");
        result["units"] = json!({"distance":"m","duration":"s","coordinates":"WGS84_lon_lat"});
        if !slot.selected.in_force() {
            return error(StatusCode::SERVICE_UNAVAILABLE, "POLICY_EXPIRED");
        }
        Json(result).into_response()
    });
    match tokio::time::timeout(timeout, task).await {
        Ok(Ok(r)) => r,
        Ok(Err(_)) => unavailable(),
        Err(_) => budget(),
    }
}
#[cfg(unix)]
async fn reload(slot: Arc<RwLock<Slot>>, cfg: Config) -> Result<()> {
    let settings = cfg.clone();
    let next = tokio::task::spawn_blocking(move || Slot::next(&settings)).await??;
    let mut drain = tokio::time::timeout(Duration::from_secs(40), slot.write_owned()).await?;
    tokio::task::spawn_blocking(move || drain.replace(&cfg, next)).await?
}
pub async fn run() -> Result<()> {
    let path = |key: &str| -> Result<PathBuf> {
        Ok(
            PathBuf::from(env::var_os(key).context("required Maps path missing")?)
                .canonicalize()?,
        )
    };
    let addr: SocketAddr = env::var("SPECTOR_MAPS_BIND")
        .unwrap_or_else(|_| "127.0.0.1:8092".into())
        .parse()?;
    ensure!(addr.ip().is_loopback(), "Maps V2 requires loopback");
    let cfg = Config {
        root: path("SPECTOR_MAPS_ROOT")?,
        state: path("SPECTOR_MAPS_STATE")?,
        key: hex::decode(env::var("SPECTOR_MAPS_PUBLIC_KEY_HEX")?)?
            .try_into()
            .map_err(|_| anyhow::anyhow!("invalid public key"))?,
        origin: env::var("SPECTOR_MAPS_ORIGIN")?,
    };
    ensure!(
        cfg.state.is_dir()
            && cfg.root.is_dir()
            && !cfg.root.starts_with(&cfg.state)
            && !cfg.state.starts_with(&cfg.root),
        "separate release and pointer directories required"
    );
    let keys = Arc::new(AuthRegistry::from_digest_file(&PathBuf::from(
        env::var_os("SPECTOR_MAPS_KEYS_FILE").context("Maps credentials required")?,
    ))?);
    let slot = Arc::new(RwLock::new(Slot::open(&cfg)?));
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let mut signal = signal(SignalKind::hangup())?;
        let active = slot.clone();
        tokio::spawn(async move {
            while signal.recv().await.is_some() {
                match reload(active.clone(), cfg.clone()).await {
                    Ok(()) => tracing::info!("Maps selection committed"),
                    Err(e) => tracing::warn!(error=%e,"Maps selection rejected"),
                }
            }
        });
    }
    let listener = tokio::net::TcpListener::bind(addr).await?;
    tracing::info!(address=%listener.local_addr()?,"Maps V2 ready");
    let router = Router::new().fallback(handle).with_state(App {
        slot,
        keys,
        workers: Arc::new(Semaphore::new(4)),
    });
    axum::serve(listener, router)
        .with_graceful_shutdown(async {
            let _ = super::shutdown_signal().await;
        })
        .await?;
    Ok(())
}
