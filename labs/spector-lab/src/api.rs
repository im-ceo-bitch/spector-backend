use crate::{
    model::{Submit, BUILD_ID, MAX_BODY, MAX_PENDING, MAX_RETAINED},
    replay::{self, AggregateReplay},
    scenarios::{self, GenerationInput},
    spatial::{self, SharedNetwork},
    store::{Store, StoreError},
};
use axum::{
    body::Body,
    extract::{rejection::JsonRejection, DefaultBodyLimit, Path, Request, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
    Extension, Json, Router,
};
use serde_json::json;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use uuid::Uuid;

#[derive(Clone)]
pub struct Auth([u8; 32]);
impl Auth {
    pub fn new(token: &str) -> anyhow::Result<Self> {
        anyhow::ensure!(
            token.len() == 64 && token.bytes().all(|b| b.is_ascii_hexdigit()),
            "expected 64 hexadecimal characters"
        );
        Ok(Self(Sha256::digest(token.as_bytes()).into()))
    }
    fn permits(&self, headers: &HeaderMap) -> bool {
        let Some(token) = headers
            .get(header::AUTHORIZATION)
            .and_then(|h| h.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
        else {
            return false;
        };
        if token.len() != 64 {
            return false;
        }
        let digest: [u8; 32] = Sha256::digest(token.as_bytes()).into();
        bool::from(digest.ct_eq(&self.0))
    }
}

pub fn router(store: Store, auth: Auth) -> Router {
    router_with_spatial(store, auth, None)
}
pub fn router_with_spatial(store: Store, auth: Auth, network: SharedNetwork) -> Router {
    let lab = Router::new()
        .route("/v1/lab/config", get(config))
        .route("/v1/lab/presets/{name}", get(preset))
        .route("/v1/lab/scenarios/catalog", get(scenario_catalog))
        .route("/v1/lab/scenarios/generate", post(generate_scenario))
        .route("/v1/lab/replay/validate", post(validate_replay))
        .route("/v1/lab/runs", get(list).post(submit))
        .route("/v1/lab/runs/{id}", get(detail).delete(delete))
        .route("/v1/lab/runs/{id}/cancel", post(cancel))
        .layer(Extension(network))
        .layer(DefaultBodyLimit::max(MAX_BODY))
        .layer(middleware::from_fn_with_state(auth, require_auth))
        .with_state(store);
    Router::new()
        .route("/", get(index))
        .route("/maps-host.html", get(maps_host))
        .route("/assets/maps.js", get(maps_js))
        .route("/assets/maps.css", get(maps_css))
        .route("/assets/app.js", get(app_js))
        .route("/assets/locales.js", get(locales_js))
        .route("/assets/contracts.js", get(contracts_js))
        .route("/assets/styles.css", get(styles))
        .route("/assets/studio.js", get(studio))
        .route("/assets/recipe.js", get(recipe))
        .route("/assets/experiment.js", get(experiment_js))
        .route("/assets/experiment-data.js", get(experiment_data_js))
        .route(
            "/assets/experiment-validation.js",
            get(experiment_validation_js),
        )
        .route("/assets/experiment.css", get(experiment_css))
        .route("/assets/performance.js", get(performance_js))
        .route("/assets/performance-data.js", get(performance_data_js))
        .route("/assets/performance-series.js", get(performance_series_js))
        .route("/assets/performance.css", get(performance_css))
        .route("/assets/evidence.js", get(evidence_js))
        .route("/assets/evidence-data.js", get(evidence_data_js))
        .route("/assets/evidence-bundle.js", get(evidence_bundle_js))
        .route("/assets/evidence.css", get(evidence_css))
        .route("/assets/twin.js", get(twin_js))
        .route("/assets/replay.js", get(replay_js))
        .route("/assets/twin.css", get(twin_css))
        .route("/assets/overview.js", get(overview))
        .route("/assets/{name}", get(visual_asset))
        .merge(lab)
        .layer(middleware::from_fn(security_headers))
}

async fn require_auth(State(auth): State<Auth>, req: Request, next: Next) -> Response {
    if !auth.permits(req.headers()) {
        let mut r = problem(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "Lab token required",
        );
        r.headers_mut()
            .insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
        return r;
    }
    // UI uses same-origin requests. Do not provide CORS to arbitrary sites.
    if req
        .headers()
        .get("sec-fetch-site")
        .is_some_and(|h| h == "cross-site")
    {
        return problem(
            StatusCode::FORBIDDEN,
            "cross_site",
            "Cross-site requests are not allowed",
        );
    }
    next.run(req).await
}
async fn security_headers(req: Request, next: Next) -> Response {
    let path = req.uri().path();
    let host = path == "/maps-host.html";
    let shell = path == "/";
    let mut r = next.run(req).await;
    let headers = r.headers_mut();
    for (name, value) in [
        ("cache-control", "private, no-store"),
        (
            "content-security-policy",
            if host {
                // Only an opaque, script-only sandbox can start the pinned local
                // renderer. The map runtime uses inline modules, workers and RTL
                // WebAssembly. No HTTP, socket, local Lab or navigation privileges.
                "default-src 'none'; sandbox allow-scripts; frame-src blob:; script-src 'unsafe-inline' 'wasm-unsafe-eval' blob: data:; style-src 'unsafe-inline'; img-src data: blob:; font-src data:; worker-src blob: data:; connect-src blob: data:; base-uri 'none'; form-action 'none'; frame-ancestors 'self'"
            } else if shell {
                "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; img-src 'self'; font-src 'self'; frame-src 'self'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'"
            } else {
                "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; img-src 'self'; font-src 'self'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'"
            },
        ),
        ("x-content-type-options", "nosniff"),
        ("referrer-policy", "no-referrer"),
        ("x-frame-options", if host { "SAMEORIGIN" } else { "DENY" }),
        (
            "permissions-policy",
            "camera=(), microphone=(), geolocation=()",
        ),
    ] {
        headers.insert(name, HeaderValue::from_static(value));
    }
    r
}
fn asset(content_type: &'static str, bytes: &'static str) -> Response {
    Response::builder()
        .header(header::CONTENT_TYPE, content_type)
        .body(Body::from(bytes))
        .expect("static headers")
}
async fn index() -> Response {
    asset(
        "text/html; charset=utf-8",
        include_str!("../../../labs/spector-mobility-lab/index.html"),
    )
}
async fn maps_host() -> Response {
    asset(
        "text/html; charset=utf-8",
        include_str!("../../spector-mobility-lab/maps-host.html"),
    )
}
async fn maps_js() -> Response {
    asset(
        "text/javascript; charset=utf-8",
        include_str!("../../spector-mobility-lab/src/maps.js"),
    )
}
async fn maps_css() -> Response {
    asset(
        "text/css; charset=utf-8",
        include_str!("../../spector-mobility-lab/src/maps.css"),
    )
}
async fn app_js() -> Response {
    asset(
        "text/javascript; charset=utf-8",
        include_str!("../../../labs/spector-mobility-lab/src/app.js"),
    )
}
async fn locales_js() -> Response {
    asset(
        "text/javascript; charset=utf-8",
        include_str!("../../../labs/spector-mobility-lab/src/locales.js"),
    )
}
async fn contracts_js() -> Response {
    asset(
        "text/javascript; charset=utf-8",
        include_str!("../../../labs/spector-mobility-lab/src/contracts.js"),
    )
}
async fn studio() -> Response {
    asset(
        "text/javascript; charset=utf-8",
        include_str!("../../../labs/spector-mobility-lab/src/studio.js"),
    )
}

async fn recipe() -> Response {
    asset(
        "text/javascript; charset=utf-8",
        include_str!("../../../labs/spector-mobility-lab/src/recipe.js"),
    )
}

async fn experiment_js() -> Response {
    asset(
        "text/javascript; charset=utf-8",
        include_str!("../../../labs/spector-mobility-lab/src/experiment.js"),
    )
}

async fn experiment_data_js() -> Response {
    asset(
        "text/javascript; charset=utf-8",
        include_str!("../../../labs/spector-mobility-lab/src/experiment-data.js"),
    )
}

async fn experiment_validation_js() -> Response {
    asset(
        "text/javascript; charset=utf-8",
        include_str!("../../../labs/spector-mobility-lab/src/experiment-validation.js"),
    )
}

async fn experiment_css() -> Response {
    asset(
        "text/css; charset=utf-8",
        include_str!("../../../labs/spector-mobility-lab/src/experiment.css"),
    )
}

async fn performance_js() -> Response {
    asset(
        "text/javascript; charset=utf-8",
        include_str!("../../../labs/spector-mobility-lab/src/performance.js"),
    )
}

async fn performance_data_js() -> Response {
    asset(
        "text/javascript; charset=utf-8",
        include_str!("../../../labs/spector-mobility-lab/src/performance-data.js"),
    )
}

async fn performance_series_js() -> Response {
    asset(
        "text/javascript; charset=utf-8",
        include_str!("../../../labs/spector-mobility-lab/src/performance-series.js"),
    )
}

async fn performance_css() -> Response {
    asset(
        "text/css; charset=utf-8",
        include_str!("../../../labs/spector-mobility-lab/src/performance.css"),
    )
}

async fn evidence_js() -> Response {
    asset(
        "text/javascript; charset=utf-8",
        include_str!("../../../labs/spector-mobility-lab/src/evidence.js"),
    )
}

async fn evidence_data_js() -> Response {
    asset(
        "text/javascript; charset=utf-8",
        include_str!("../../../labs/spector-mobility-lab/src/evidence-data.js"),
    )
}

async fn evidence_bundle_js() -> Response {
    asset(
        "text/javascript; charset=utf-8",
        include_str!("../../../labs/spector-mobility-lab/src/evidence-bundle.js"),
    )
}

async fn evidence_css() -> Response {
    asset(
        "text/css; charset=utf-8",
        include_str!("../../../labs/spector-mobility-lab/src/evidence.css"),
    )
}

async fn twin_js() -> Response {
    asset(
        "text/javascript; charset=utf-8",
        include_str!("../../../labs/spector-mobility-lab/src/twin.js"),
    )
}

async fn replay_js() -> Response {
    asset(
        "text/javascript; charset=utf-8",
        include_str!("../../../labs/spector-mobility-lab/src/replay.js"),
    )
}

async fn twin_css() -> Response {
    asset(
        "text/css; charset=utf-8",
        include_str!("../../../labs/spector-mobility-lab/src/twin.css"),
    )
}

async fn overview() -> Response {
    asset(
        "text/javascript; charset=utf-8",
        include_str!("../../../labs/spector-mobility-lab/src/overview.js"),
    )
}

// Compile-time allowlist only. No filesystem lookup or private run data.
async fn visual_asset(axum::extract::Path(name): axum::extract::Path<String>) -> Response {
    macro_rules! embedded {
        ($file:literal) => {
            include_bytes!(concat!("../../../labs/spector-mobility-lab/assets/", $file)).as_slice()
        };
    }
    let (kind, bytes) = match name.as_str() {
        "CupertinoIcons.ttf" => ("font/ttf", embedded!("CupertinoIcons.ttf")),
        "inter.woff2" => ("font/woff2", embedded!("inter.woff2")),
        "inter-cyrillic-regular.woff" => ("font/woff", embedded!("inter-cyrillic-regular.woff")),
        "inter-cyrillic-bold.woff" => ("font/woff", embedded!("inter-cyrillic-bold.woff")),
        "noto-sans-arabic.woff2" => ("font/woff2", embedded!("noto-sans-arabic.woff2")),
        "spector-symbol-dark.png" => ("image/png", embedded!("spector-symbol-dark.png")),
        "spector-symbol-light.png" => ("image/png", embedded!("spector-symbol-light.png")),
        "spector-word-dark.png" => ("image/png", embedded!("spector-word-dark.png")),
        "spector-word-light.png" => ("image/png", embedded!("spector-word-light.png")),
        "riyadh-light.webp" => ("image/webp", embedded!("riyadh-light.webp")),
        "riyadh-dark.webp" => ("image/webp", embedded!("riyadh-dark.webp")),
        "licenses.txt" => {
            return asset(
                "text/plain; charset=utf-8",
                concat!(
                    include_str!(
                        "../../../labs/spector-mobility-lab/assets/CupertinoIcons-LICENSE.txt"
                    ),
                    "\n\n",
                    include_str!("../../../labs/spector-mobility-lab/assets/inter-LICENSE.txt"),
                    "\n\n",
                    include_str!(
                        "../../../labs/spector-mobility-lab/assets/noto-sans-arabic-LICENSE.txt"
                    ),
                ),
            );
        }
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    ([(header::CONTENT_TYPE, kind)], bytes).into_response()
}

async fn styles() -> Response {
    asset(
        "text/css; charset=utf-8",
        include_str!("../../../labs/spector-mobility-lab/src/styles.css"),
    )
}

fn problem(status: StatusCode, code: &'static str, message: &'static str) -> Response {
    (status, Json(json!({"code":code,"message":message}))).into_response()
}
impl IntoResponse for StoreError {
    fn into_response(self) -> Response {
        match self {
            Self::Db(_) => {
                tracing::warn!("Lab database operation failed");
                problem(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "database_unavailable",
                    "Lab database unavailable",
                )
            }
            Self::Invalid(message) => problem(StatusCode::BAD_REQUEST, "invalid_scenario", message),
            Self::Conflict => problem(
                StatusCode::CONFLICT,
                "conflict",
                "Run ID conflict or active run cannot be deleted",
            ),
            Self::Capacity => {
                let mut r = problem(
                    StatusCode::TOO_MANY_REQUESTS,
                    "capacity",
                    "Queue or retained run limit reached; wait or explicitly delete a finished run",
                );
                r.headers_mut()
                    .insert(header::RETRY_AFTER, HeaderValue::from_static("3"));
                r
            }
            Self::NotFound => problem(StatusCode::NOT_FOUND, "not_found", "Run not found"),
        }
    }
}
async fn config(
    State(store): State<Store>,
    Extension(network): Extension<SharedNetwork>,
) -> Result<Json<serde_json::Value>, StoreError> {
    // A config response also proves database connectivity, not worker liveness.
    sqlx::query("SELECT 1").execute(&store.0).await?;
    Ok(Json(json!({
        "api_version":1,"build":BUILD_ID,"runtime_mode":"sandbox","scenario_kind":"assumed",
        "max_requests":spector_simulation::MAX_REQUESTS,"max_fleet":spector_simulation::MAX_FLEET,
        "twin":{"version":1,"defaults":spector_simulation::TwinConfig::default(),"trace_limit":256},
        "commercial":{"version":spector_simulation::COMMERCIAL_VERSION,"defaults":spector_simulation::CommercialPlan::default(),"currency":"SAR","max_rate_halalas":100000},
        "benchmark":{"version":spector_simulation::BENCHMARK_VERSION,"available":spector_simulation::parity_cases().is_ok(),"core_contract":spector_simulation::CORE_CONTRACT,"baseline_version":spector_simulation::BASELINE_VERSION,"max_requests":spector_simulation::MAX_BENCHMARK_REQUESTS,"max_fleet":spector_simulation::MAX_BENCHMARK_FLEET,"max_seeds":spector_simulation::MAX_BENCHMARK_SEEDS,"max_batch":16,"operator_baseline_available":false},
        "max_pending":MAX_PENDING,"max_retained":MAX_RETAINED,"max_workers":1,
        "presets":if network.is_some(){vec!["riyadh-airport","jeddah-makkah","million-requests","riyadh-spatial","riyadh-contention"]}else{vec!["riyadh-airport","jeddah-makkah","million-requests"]},
        "spatial":{"version":1,"available":network.is_some(),"network":network.as_deref(),"region":spatial::REGION,"snapshot":spatial::SNAPSHOT,"traffic_mode":"synthetic_phase_and_directed_corridor"},
        "generator":{"version":scenarios::GENERATOR_VERSION,"catalog_sha256":scenarios::catalog_sha256(),"data_mode":"synthetic","hour_count":24,"partner_replay_enabled":false}
    })))
}
async fn preset(
    Path(name): Path<String>,
    Extension(network): Extension<SharedNetwork>,
) -> Response {
    if name == "riyadh-spatial" || name == "riyadh-contention" {
        let Some(n) = network.as_deref() else {
            return problem(
                StatusCode::SERVICE_UNAVAILABLE,
                "graph_unavailable",
                "Pinned Riyadh road graph is not installed",
            );
        };
        return match if name == "riyadh-contention" {
            spatial::contended_preset(n)
        } else {
            spatial::preset(n)
        } {
            Ok(s) => Json(s).into_response(),
            Err(_) => problem(
                StatusCode::INTERNAL_SERVER_ERROR,
                "spatial_preset_failed",
                "Pinned scenario construction failed",
            ),
        };
    }
    let bytes = match name.as_str() {
        "riyadh-airport" => include_str!("../../../labs/examples/simulation/riyadh-airport.json"),
        "jeddah-makkah" => include_str!("../../../labs/examples/simulation/jeddah-makkah.json"),
        "million-requests" => {
            include_str!("../../../labs/examples/simulation/million-requests.json")
        }
        _ => return StoreError::NotFound.into_response(),
    };
    asset("application/json", bytes)
}
async fn scenario_catalog() -> Response {
    match scenarios::catalog() {
        Ok(catalog) => Json(json!({"generator_version":scenarios::GENERATOR_VERSION,"catalog_sha256":scenarios::catalog_sha256(),"catalog":catalog})).into_response(),
        Err(_) => problem(StatusCode::INTERNAL_SERVER_ERROR,"catalog_invalid","Embedded scenario catalog is invalid"),
    }
}
async fn generate_scenario(body: Result<Json<GenerationInput>, JsonRejection>) -> Response {
    let Json(input) = match body {
        Ok(input) => input,
        Err(e) if e.status() == StatusCode::PAYLOAD_TOO_LARGE => {
            return problem(
                StatusCode::PAYLOAD_TOO_LARGE,
                "too_large",
                "Generation request exceeds limit",
            );
        }
        Err(_) => {
            return problem(
                StatusCode::BAD_REQUEST,
                "invalid_json",
                "Invalid generation input",
            );
        }
    };
    match scenarios::generate(&input) {
        Ok(generated) => Json(generated).into_response(),
        Err(message) => problem(StatusCode::BAD_REQUEST, "invalid_generation", message),
    }
}
async fn validate_replay(body: Result<Json<AggregateReplay>, JsonRejection>) -> Response {
    let Json(input) = match body {
        Ok(input) => input,
        Err(e) if e.status() == StatusCode::PAYLOAD_TOO_LARGE => {
            return problem(
                StatusCode::PAYLOAD_TOO_LARGE,
                "too_large",
                "Replay envelope exceeds limit",
            );
        }
        Err(_) => {
            return problem(
                StatusCode::BAD_REQUEST,
                "invalid_json",
                "Invalid aggregate replay envelope",
            );
        }
    };
    if input.data_mode == replay::DataMode::PartnerAggregated {
        return problem(
            StatusCode::FORBIDDEN,
            "partner_data_disabled",
            "Partner data ingestion is disabled in LAB-02",
        );
    }
    match replay::validate_synthetic(&input) {
        Ok(validation) => Json(validation).into_response(),
        Err(message) => problem(StatusCode::BAD_REQUEST, "invalid_replay", message),
    }
}
async fn list(State(store): State<Store>) -> Result<impl IntoResponse, StoreError> {
    Ok(Json(store.list().await?))
}
async fn submit(
    State(store): State<Store>,
    Extension(network): Extension<SharedNetwork>,
    body: Result<Json<Submit>, JsonRejection>,
) -> Response {
    let Json(req) = match body {
        Ok(req) => req,
        Err(e) if e.status() == StatusCode::PAYLOAD_TOO_LARGE => {
            return problem(
                StatusCode::PAYLOAD_TOO_LARGE,
                "too_large",
                "Scenario body exceeds limit",
            );
        }
        Err(_) => {
            return problem(
                StatusCode::BAD_REQUEST,
                "invalid_json",
                "Invalid scenario JSON",
            );
        }
    };
    match store.submit_with_network(req, network.as_deref()).await {
        Ok((run, true)) => (StatusCode::OK, Json(run)).into_response(),
        Ok((run, false)) => (StatusCode::ACCEPTED, Json(run)).into_response(),
        Err(e) => e.into_response(),
    }
}
async fn detail(
    State(store): State<Store>,
    Path(id): Path<Uuid>,
) -> Result<impl IntoResponse, StoreError> {
    Ok(Json(store.get(id).await?))
}
async fn cancel(
    State(store): State<Store>,
    Path(id): Path<Uuid>,
) -> Result<impl IntoResponse, StoreError> {
    Ok(Json(store.cancel(id).await?))
}
async fn delete(
    State(store): State<Store>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, StoreError> {
    store.delete(id).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::postgres::PgPoolOptions;
    use tower::ServiceExt;
    const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    #[tokio::test]
    async fn design_assets_are_local_and_allowlisted() {
        let pool = PgPoolOptions::new()
            .connect_lazy("postgres://lab@localhost/lab")
            .unwrap();
        let app = router(Store(pool), Auth::new(TOKEN).unwrap());
        for (path, mime) in [
            ("studio.js", "text/javascript"),
            ("locales.js", "text/javascript"),
            ("inter-cyrillic-regular.woff", "font/woff"),
            ("inter-cyrillic-bold.woff", "font/woff"),
            ("recipe.js", "text/javascript"),
            ("experiment.js", "text/javascript"),
            ("experiment-data.js", "text/javascript"),
            ("experiment-validation.js", "text/javascript"),
            ("experiment.css", "text/css"),
            ("performance.js", "text/javascript"),
            ("performance-data.js", "text/javascript"),
            ("performance-series.js", "text/javascript"),
            ("performance.css", "text/css"),
            ("evidence.js", "text/javascript"),
            ("evidence-data.js", "text/javascript"),
            ("evidence-bundle.js", "text/javascript"),
            ("evidence.css", "text/css"),
            ("spector-symbol-dark.png", "image/png"),
            ("spector-symbol-light.png", "image/png"),
            ("spector-word-dark.png", "image/png"),
            ("spector-word-light.png", "image/png"),
            ("twin.js", "text/javascript"),
            ("replay.js", "text/javascript"),
            ("twin.css", "text/css"),
            ("overview.js", "text/javascript"),
            ("maps.js", "text/javascript"),
            ("maps.css", "text/css"),
            ("CupertinoIcons.ttf", "font/ttf"),
            ("inter.woff2", "font/woff2"),
            ("noto-sans-arabic.woff2", "font/woff2"),
            ("riyadh-light.webp", "image/webp"),
            ("riyadh-dark.webp", "image/webp"),
            ("licenses.txt", "text/plain"),
            ("unknown", ""),
        ] {
            let r = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(format!("/assets/{path}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            if mime.is_empty() {
                assert_eq!(r.status(), StatusCode::NOT_FOUND);
                continue;
            }
            assert_eq!(r.status(), StatusCode::OK);
            assert!(r.headers()[header::CONTENT_TYPE]
                .to_str()
                .unwrap()
                .starts_with(mime));
            let policy = r.headers()[header::CONTENT_SECURITY_POLICY]
                .to_str()
                .unwrap();
            assert!(policy.contains("font-src 'self'"));
            assert!(!policy.contains("unsafe-inline"));
            assert!(
                axum::body::to_bytes(r.into_body(), 1024 * 1024)
                    .await
                    .unwrap()
                    .len()
                    > 500
            );
        }
    }
    #[tokio::test]
    async fn only_the_map_host_accepts_an_offline_renderer() {
        let pool = PgPoolOptions::new()
            .connect_lazy("postgres://lab@localhost/lab")
            .unwrap();
        let app = router(Store(pool), Auth::new(TOKEN).unwrap());
        for path in ["/", "/maps-host.html", "/assets/maps.js", "/v1/lab/config"] {
            let response = app
                .clone()
                .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
                .await
                .unwrap();
            let headers = response.headers();
            let csp = headers[header::CONTENT_SECURITY_POLICY].to_str().unwrap();
            assert_eq!(headers[header::CACHE_CONTROL], "private, no-store");
            if path == "/maps-host.html" {
                assert_eq!(response.status(), StatusCode::OK);
                assert_eq!(headers[header::X_FRAME_OPTIONS], "SAMEORIGIN");
                assert!(csp.contains("sandbox allow-scripts;"));
                assert!(csp.contains("frame-src blob:;"));
                assert!(csp.contains("connect-src blob: data:;"));
                assert!(csp.contains("frame-ancestors 'self'"));
                assert!(!csp.contains("allow-same-origin"));
                assert!(!csp.contains("https:"));
            } else {
                assert_eq!(headers[header::X_FRAME_OPTIONS], "DENY");
                assert_eq!(csp.contains("frame-src 'self'"), path == "/");
                assert!(csp.contains("frame-ancestors 'none'"));
                assert!(!csp.contains("blob:") && !csp.contains("unsafe"));
            }
        }
    }

    #[tokio::test]
    async fn token_boundary_and_static_shell() {
        let pool = PgPoolOptions::new()
            .connect_lazy("postgres://lab@localhost/lab")
            .unwrap();
        let app = router(Store(pool), Auth::new(TOKEN).unwrap());
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/v1/lab/runs")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(
            response.headers()[header::CACHE_CONTROL],
            "private, no-store"
        );
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/v1/lab/presets/riyadh-airport")
                    .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/v1/lab/presets/riyadh-airport")
                    .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
                    .header("sec-fetch-site", "cross-site")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        let response = app
            .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
    }
    #[tokio::test]
    async fn generated_catalog_and_synthetic_only_envelope() {
        let pool = PgPoolOptions::new()
            .connect_lazy("postgres://lab@localhost/lab")
            .unwrap();
        let app = router(Store(pool), Auth::new(TOKEN).unwrap());
        let authorization = format!("Bearer {TOKEN}");
        let catalog = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/v1/lab/scenarios/catalog")
                    .header(header::AUTHORIZATION, authorization.as_str())
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(catalog.status(), StatusCode::OK);
        let input = json!({"region":"madinah","profile":"ramadan_night","seed":42,"requests":1000,"fleet":200,"traffic_scale_bps":10000,"name":"test"});
        let request = || {
            Request::builder()
                .method("POST")
                .uri("/v1/lab/scenarios/generate")
                .header(header::AUTHORIZATION, authorization.as_str())
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(input.to_string()))
                .unwrap()
        };
        let a = app.clone().oneshot(request()).await.unwrap();
        let b = app.clone().oneshot(request()).await.unwrap();
        assert_eq!(a.status(), StatusCode::OK);
        assert_eq!(b.status(), StatusCode::OK);
        let a = axum::body::to_bytes(a.into_body(), MAX_BODY * 2)
            .await
            .unwrap();
        let b = axum::body::to_bytes(b.into_body(), MAX_BODY * 2)
            .await
            .unwrap();
        assert_eq!(a, b);
        let input = json!({"schema_version":1,"data_mode":"partner_aggregated","region":"riyadh","catalog_sha256":scenarios::catalog_sha256(),"authorization_sha256":"a".repeat(64),"total_requests":10,"suppressed_requests":0,"cells":[{"hour":8,"from_zone":"north","to_zone":"center","requests":10}]});
        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v1/lab/replay/validate")
                    .header(header::AUTHORIZATION, authorization.as_str())
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(input.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
    }
}
