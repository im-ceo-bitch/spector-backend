//! Local-only desktop test host. No passenger credentials, trace endpoint,
//! file listing, permissive CORS, upstream proxies or request logging.
use super::*;
use axum::{
    body::Bytes,
    extract::{DefaultBodyLimit, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json,
};
use spector_geocoding::journey::RouteError;
use std::time::Duration;
use tokio::sync::Semaphore;

struct Service {
    routers: Catalog,
    page: Bytes,
    host: String,
    workers: Arc<Semaphore>,
}
fn check(headers: &HeaderMap, host: &str, write: bool) -> bool {
    let single = |key: &str, val: &str| {
        headers.get_all(key).iter().count() == 1 && headers.get(key).is_some_and(|v| v == val)
    };
    single("host", host) && (!write || single("origin", &format!("http://{host}")))
}
async fn home(State(s): State<Arc<Service>>, headers: HeaderMap) -> Response {
    if !check(&headers, &s.host, false) {
        return StatusCode::FORBIDDEN.into_response();
    }
    ([
       (header::CONTENT_TYPE,"text/html; charset=utf-8"),
       (header::CACHE_CONTROL,"no-store"),
       (header::X_CONTENT_TYPE_OPTIONS,"nosniff"),
       (header::REFERRER_POLICY,"no-referrer"),
       (header::CONTENT_SECURITY_POLICY,"default-src 'none'; connect-src 'self' blob: data:; script-src 'unsafe-inline' 'wasm-unsafe-eval' blob:; worker-src blob:; style-src 'unsafe-inline'; img-src blob: data:; font-src data: blob:; frame-ancestors 'none'; base-uri 'none'; form-action 'none'")
    ],s.page.clone()).into_response()
}

fn fail(code: StatusCode, reason: &'static str) -> Response {
    (
        code,
        [(header::CACHE_CONTROL, "no-store")],
        Json(serde_json::json!({"error":reason})),
    )
        .into_response()
}
async fn route(State(s): State<Arc<Service>>, headers: HeaderMap, body: Bytes) -> Response {
    if !check(&headers, &s.host, true) {
        return fail(StatusCode::FORBIDDEN, "invalid");
    }
    let bad = StatusCode::UNPROCESSABLE_ENTITY;
    if headers
        .get(header::CONTENT_TYPE)
        .and_then(|h| h.to_str().ok())
        .and_then(|h| h.split(';').next())
        != Some("application/json")
    {
        return fail(StatusCode::UNSUPPORTED_MEDIA_TYPE, "invalid");
    }
    let Ok(req) = serde_json::from_slice::<Request>(&body) else {
        return fail(bad, "invalid");
    };
    let Some(router) = s.routers.get(&req.region).cloned() else {
        return fail(bad, "invalid");
    };
    let Ok(permit) = s.workers.clone().try_acquire_owned() else {
        return fail(StatusCode::TOO_MANY_REQUESTS, "budget");
    };
    let task = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        // Bounded work, even if the browser closed its tab. Alternatives
        // are precomputed in the fixed city examples, never eight A*s per click.
        generate(&router, &req, "custom", None, false)
    });
    match tokio::time::timeout(Duration::from_secs(12), task).await {
        Ok(Ok(Ok(case))) => ([(header::CACHE_CONTROL, "no-store")], Json(case)).into_response(),
        Ok(Ok(Err(RouteError::NoSnap(_)))) => fail(bad, "no_snap"),
        Ok(Ok(Err(RouteError::NoRoute))) => fail(bad, "no_route"),
        Ok(Ok(Err(RouteError::InvalidRequest(_)))) => fail(bad, "invalid"),
        Ok(Ok(Err(RouteError::SearchBudget | RouteError::OutputBudget))) | Err(_) => {
            fail(bad, "budget")
        }
        _ => fail(StatusCode::INTERNAL_SERVER_ERROR, "unavailable"),
    }
}

#[tokio::main(worker_threads = 2)]
pub(super) async fn serve(routers: Catalog, viewer: PathBuf, port: u16) -> Result<()> {
    let meta = std::fs::symlink_metadata(&viewer)?;
    ensure!(
        meta.is_file() && meta.len() <= 256 * 1024 * 1024,
        "expected one local viewer"
    );
    let page = Bytes::from(std::fs::read(viewer)?);
    ensure!(
        page.starts_with(b"<!doctype html>"),
        "expected the navigation viewer"
    );
    let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port)).await?;
    let host = listener.local_addr()?.to_string();
    eprintln!("Spector Maps • http://{host}/");
    let service = Service {
        routers,
        page,
        host,
        workers: Arc::new(Semaphore::new(2)),
    };
    let app = axum::Router::new()
        .route("/", get(home))
        .route("/route", post(route))
        .layer(DefaultBodyLimit::max(2048))
        .with_state(Arc::new(service));
    axum::serve(listener, app).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scoped_origin() {
        let mut h = HeaderMap::new();
        let host = "127.0.0.1:38888";
        h.insert("host", host.parse().unwrap());
        assert!(check(&h, host, false));
        assert!(!check(&h, host, true));
        h.insert("origin", "http://127.0.0.1:38888".parse().unwrap());
        assert!(check(&h, host, true));
        h.append("origin", "null".parse().unwrap());
        assert!(!check(&h, host, true));
        assert!(!check(&h, "example.org", false));
    }
}
