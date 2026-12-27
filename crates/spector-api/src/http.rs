use crate::{
    reliability::{Outcome, Reliability, Transport},
    App,
};
use axum::{
    extract::{
        rejection::{JsonRejection, QueryRejection},
        DefaultBodyLimit, Query, Request, State,
    },
    http::{header, HeaderMap, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use serde::Serialize;
use spector_core::{DomainError, EventQuery, NewEvent};
use std::time::Duration;
use tower_http::{timeout::TimeoutLayer, trace::TraceLayer};

#[derive(Debug)]
pub struct ApiError(pub DomainError);

impl From<DomainError> for ApiError {
    fn from(value: DomainError) -> Self {
        Self(value)
    }
}
#[derive(Serialize)]
struct ErrorBody {
    code: &'static str,
    message: String,
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, code) = match self.0 {
            DomainError::Invalid(_) => (StatusCode::BAD_REQUEST, "invalid_request"),
            DomainError::Unauthenticated => (StatusCode::UNAUTHORIZED, "unauthenticated"),
            DomainError::Forbidden => (StatusCode::FORBIDDEN, "forbidden"),
            DomainError::Conflict => (StatusCode::CONFLICT, "idempotency_conflict"),
            DomainError::Unavailable => (StatusCode::SERVICE_UNAVAILABLE, "unavailable"),
            DomainError::Internal => (StatusCode::INTERNAL_SERVER_ERROR, "internal"),
        };
        let mut response = (
            status,
            Json(ErrorBody {
                code,
                message: self.0.to_string(),
            }),
        )
            .into_response();
        if status == StatusCode::UNAUTHORIZED {
            response.headers_mut().insert(
                header::WWW_AUTHENTICATE,
                header::HeaderValue::from_static("Bearer"),
            );
        }
        response
    }
}

pub fn router(app: App, timeout: Duration) -> Router {
    secure_router(
        Router::new()
            .route("/health/live", get(live))
            .route("/health/ready", get(ready))
            .route("/v1/info", get(get_info))
            .route("/v1/contracts", get(get_contracts))
            .route("/v1/events", get(list).post(append))
            .merge(crate::telemetry::routes())
            .merge(crate::fleet::routes())
            .merge(crate::trip::routes())
            .merge(crate::dispatch::routes())
            .merge(crate::pricing::routes())
            .merge(crate::demand::routes())
            .merge(crate::mobility::routes())
            .merge(crate::enterprise::routes())
            .merge(crate::simulation::routes())
            .merge(crate::traffic::routes())
            .merge(crate::eta::routes())
            .merge(crate::eta_decisions::routes()),
        app,
        timeout,
        Transport::Operator,
    )
}

/// Dedicated edge origin. There is deliberately no route to fleet, trip,
/// simulation, tariff administration, events, or gRPC on this listener.
pub fn mobile_router(app: App, timeout: Duration) -> Router {
    secure_router(
        Router::new()
            .route("/health/live", get(live))
            .route("/health/ready", get(ready))
            .merge(crate::mobile::routes()),
        app,
        timeout,
        Transport::Passenger,
    )
}
fn secure_router(router: Router<App>, app: App, timeout: Duration, transport: Transport) -> Router {
    let reliability = app.reliability().clone();
    router
        .fallback(|| async {
            (
                StatusCode::NOT_FOUND,
                Json(ErrorBody {
                    code: "not_found",
                    message: "endpoint not found".into(),
                }),
            )
        })
        .layer(DefaultBodyLimit::max(128 * 1024))
        .layer(TimeoutLayer::with_status_code(
            StatusCode::REQUEST_TIMEOUT,
            timeout + Duration::from_secs(1),
        ))
        .layer(
            TraceLayer::new_for_http().make_span_with(|request: &axum::http::Request<_>| {
                // Do not log URI/path/query: vehicle IDs and GPS queries are sensitive.
                tracing::info_span!("http_request", method=%request.method())
            }),
        )
        .layer(middleware::from_fn_with_state(
            (reliability, transport),
            observe,
        ))
        .layer(middleware::from_fn(api_security_headers))
        .with_state(app)
}

/// Apply only to map content routes before merging them into the passenger router.
pub fn map_admission(router: Router, app: &App, timeout: Duration) -> Router {
    router
        .layer(TimeoutLayer::with_status_code(
            StatusCode::REQUEST_TIMEOUT,
            timeout,
        ))
        .layer(middleware::from_fn_with_state(
            (app.reliability().clone(), Transport::Maps),
            observe,
        ))
}

/// The server binds this router to a separate, strictly loopback listener.
/// Never nest it in an edge/tenant-facing router.
pub fn observability_router(app: App) -> Router {
    Router::new()
        .route("/health/live", get(live))
        .route("/health/ready", get(ready))
        .route("/v1/reliability", get(reliability_snapshot))
        .with_state(app)
}
async fn reliability_snapshot(State(app): State<App>) -> Response {
    (
        [(header::CACHE_CONTROL, "no-store")],
        Json(app.reliability_snapshot()),
    )
        .into_response()
}

async fn observe(
    State((reliability, transport)): State<(Reliability, Transport)>,
    request: Request,
    next: Next,
) -> Response {
    if !matches!(transport, Transport::Maps)
        && matches!(request.uri().path(), "/health/live" | "/health/ready")
    {
        return next.run(request).await;
    }
    let Some(guard) = reliability.admit(transport) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            [
                (header::RETRY_AFTER, "1"),
                (header::CACHE_CONTROL, "no-store"),
            ],
            Json(ErrorBody {
                code: "unavailable",
                message: "server busy or draining".into(),
            }),
        )
            .into_response();
    };
    let response = next.run(request).await;
    let status = response.status();
    guard.finish(match status {
        StatusCode::REQUEST_TIMEOUT | StatusCode::GATEWAY_TIMEOUT => Outcome::Timeout,
        StatusCode::SERVICE_UNAVAILABLE => Outcome::Unavailable,
        s if s.is_server_error() => Outcome::ServerError,
        s if s.is_client_error() => Outcome::ClientError,
        _ => Outcome::Success,
    });
    response
}

pub(crate) fn credentials(headers: &HeaderMap) -> Option<&str> {
    let mut values = headers.get_all(header::AUTHORIZATION).iter();
    let value = values.next()?;
    if values.next().is_some() {
        return None;
    }
    value.to_str().ok()
}

/// Not applied to public, immutable map content. API results (including
/// failures/health/overload) must never be cached by a shared proxy.
async fn api_security_headers(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    headers.insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("private, no-store"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        header::HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        header::HeaderValue::from_static("no-referrer"),
    );
    headers.insert(
        header::X_FRAME_OPTIONS,
        header::HeaderValue::from_static("DENY"),
    );
    response
}

async fn live() -> Json<serde_json::Value> {
    Json(serde_json::json!({"live":true}))
}

async fn ready(State(app): State<App>) -> Result<Json<serde_json::Value>, ApiError> {
    app.ready().await?;
    Ok(Json(serde_json::json!({"ready":true})))
}

async fn get_contracts(
    State(app): State<App>,
    headers: HeaderMap,
) -> Result<Json<spector_core::contracts::ContractManifest>, ApiError> {
    app.authenticate(credentials(&headers))?;
    Ok(Json(app.contract_manifest()?))
}

async fn get_info(
    State(app): State<App>,
    headers: HeaderMap,
) -> Result<Json<crate::Info>, ApiError> {
    app.authenticate(credentials(&headers))?;
    Ok(Json(app.info()))
}

async fn append(
    State(app): State<App>,
    headers: HeaderMap,
    body: Result<Json<NewEvent>, JsonRejection>,
) -> Result<Response, ApiError> {
    let principal = app.authenticate(credentials(&headers))?;
    let Json(event) = match body {
        Ok(body) => body,
        Err(e) if e.status() == StatusCode::PAYLOAD_TOO_LARGE => {
            return Ok((
                StatusCode::PAYLOAD_TOO_LARGE,
                Json(ErrorBody {
                    code: "payload_too_large",
                    message: "request body too large".into(),
                }),
            )
                .into_response())
        }
        Err(_) => return Err(DomainError::Invalid("invalid JSON request body").into()),
    };
    let outcome = app.append(principal, event).await?;
    let status = if outcome.created {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok((status, Json(outcome)).into_response())
}

async fn list(
    State(app): State<App>,
    headers: HeaderMap,
    query: Result<Query<EventQuery>, QueryRejection>,
) -> Result<Json<spector_core::EventPage>, ApiError> {
    let principal = app.authenticate(credentials(&headers))?;
    let Query(query) = query.map_err(|_| DomainError::Invalid("invalid query parameters"))?;
    Ok(Json(app.list(principal, query).await?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        grpc::GrpcCore,
        proto::{self, core_service_server::CoreService},
    };
    use axum::{
        body::{to_bytes, Body},
        http::Request as HttpRequest,
    };
    use spector_core::{AppendOutcome, EventPage, EventStore, TenantId};
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };
    use tower::ServiceExt;

    #[derive(Default)]
    struct Store(AtomicUsize);

    #[async_trait::async_trait]
    impl EventStore for Store {
        async fn append(&self, _: TenantId, _: NewEvent) -> Result<AppendOutcome, DomainError> {
            Err(DomainError::Unavailable)
        }

        async fn list(&self, _: TenantId, _: EventQuery) -> Result<EventPage, DomainError> {
            Err(DomainError::Unavailable)
        }

        async fn ready(&self) -> Result<(), DomainError> {
            self.0.fetch_add(1, Ordering::Relaxed);
            Ok(())
        }
    }

    async fn get_path(router: Router, path: &str) -> Response {
        router
            .oneshot(
                HttpRequest::builder()
                    .uri(path)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn duplicate_credentials_fail_and_api_responses_are_private() {
        let token = "test_token_0123456789abcdefghijklmno";
        let auth = spector_config::AuthRegistry::from_json(
            &serde_json::json!([{"tenant_id":uuid::Uuid::new_v4(),"token":token,"scope":"read_only"}]).to_string()
        ).unwrap();
        let app = App::new(Arc::new(Store::default()), auth, 2, Duration::from_secs(1));
        let op = router(app.clone(), Duration::from_secs(1));
        let bearer = format!("Bearer {token}");
        let req = HttpRequest::builder()
            .uri("/v1/info")
            .header(header::AUTHORIZATION, &bearer)
            .header(header::AUTHORIZATION, &bearer)
            .body(Body::empty())
            .unwrap();
        let response = op.clone().oneshot(req).await.unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(
            response.headers()[header::CACHE_CONTROL],
            "private, no-store"
        );
        assert_eq!(
            response.headers()[header::X_CONTENT_TYPE_OPTIONS],
            "nosniff"
        );
        let req = HttpRequest::builder()
            .uri("/v1/info")
            .header(header::AUTHORIZATION, &bearer)
            .body(Body::empty())
            .unwrap();
        let response = op.oneshot(req).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers()[header::CACHE_CONTROL],
            "private, no-store"
        );
        let mut grpc = tonic::Request::new(proto::InfoRequest {});
        let metadata: tonic::metadata::MetadataValue<_> = bearer.parse().unwrap();
        grpc.metadata_mut()
            .append("authorization", metadata.clone());
        grpc.metadata_mut().append("authorization", metadata);
        assert_eq!(
            GrpcCore::new(app).get_info(grpc).await.unwrap_err().code(),
            tonic::Code::Unauthenticated
        );
    }

    #[tokio::test]
    async fn contract_manifest_only_on_authenticated_operator_origin() {
        let token = "test_token_0123456789abcdefghijklmno";
        let auth = spector_config::AuthRegistry::from_json(
            &serde_json::json!([{"tenant_id":uuid::Uuid::new_v4(),"token":token,"scope":"read_only"}]).to_string()
        ).unwrap();
        let app = App::new(Arc::new(Store::default()), auth, 2, Duration::from_secs(1));
        let op = router(app.clone(), Duration::from_secs(1));
        assert_eq!(
            get_path(op.clone(), "/v1/contracts").await.status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            get_path(
                mobile_router(app.clone(), Duration::from_secs(1)),
                "/v1/contracts"
            )
            .await
            .status(),
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            get_path(observability_router(app), "/v1/contracts")
                .await
                .status(),
            StatusCode::NOT_FOUND
        );
        let req = HttpRequest::builder()
            .uri("/v1/contracts")
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .body(Body::empty())
            .unwrap();
        let response = op.oneshot(req).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers()[header::CACHE_CONTROL],
            "private, no-store"
        );
        let data = to_bytes(response.into_body(), 65536).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&data).unwrap();
        assert_eq!(
            json["schema_version"],
            spector_core::contracts::SCHEMA_VERSION
        );
        assert_eq!(json["runtime_mode"], "sandbox");
        assert!(json["graph_sha256"].is_null());
        assert!(json.get("ready").is_none());
        assert!(json.get("token").is_none());
    }

    #[tokio::test]
    async fn overload_releases_slots_metrics_isolated_and_health_bypasses() {
        let store = Arc::new(Store::default());
        let auth = spector_config::AuthRegistry::from_json(
            &serde_json::json!([{
                "tenant_id": uuid::Uuid::new_v4(),
                "token": "test_token_0123456789abcdefghijklmno",
                "scope": "read_only"
            }])
            .to_string(),
        )
        .unwrap();
        let app = App::new(store.clone(), auth, 1, Duration::from_secs(1));
        let op = router(app.clone(), Duration::from_secs(1));
        let passenger = mobile_router(app.clone(), Duration::from_secs(1));
        let metrics = observability_router(app.clone());
        let grpc = GrpcCore::new(app.clone());
        let held = app.reliability().admit(Transport::Operator).unwrap();
        let busy = get_path(passenger.clone(), "/v1/mobile/session").await;
        assert_eq!(busy.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(busy.headers()[header::RETRY_AFTER], "1");
        let status = grpc
            .get_info(tonic::Request::new(proto::InfoRequest {}))
            .await
            .unwrap_err();
        assert_eq!(status.code(), tonic::Code::Unavailable);
        assert_eq!(
            get_path(op.clone(), "/health/live").await.status(),
            StatusCode::OK
        );
        assert_eq!(
            get_path(passenger.clone(), "/health/ready").await.status(),
            StatusCode::OK
        );
        assert_eq!(
            get_path(op.clone(), "/health/ready").await.status(),
            StatusCode::OK
        );
        assert_eq!(store.0.load(Ordering::Relaxed), 1);
        held.finish(Outcome::Success);
        assert_eq!(
            get_path(op.clone(), "/v1/info").await.status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            get_path(passenger, "/v1/reliability").await.status(),
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            get_path(op.clone(), "/v1/reliability").await.status(),
            StatusCode::NOT_FOUND
        );
        let response = get_path(metrics, "/v1/reliability").await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        let data = to_bytes(response.into_body(), 65536).await.unwrap();
        let data: serde_json::Value = serde_json::from_slice(&data).unwrap();
        assert_eq!(data["transports"][1]["counts"]["rejected"], 1);
        assert_eq!(data["transports"][2]["counts"]["rejected"], 1);
        app.begin_draining();
        assert_eq!(
            get_path(op.clone(), "/health/ready").await.status(),
            StatusCode::SERVICE_UNAVAILABLE
        );
        assert_eq!(get_path(op, "/health/live").await.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn outer_deadline_is_counted_and_releases_permit() {
        let reliability = Reliability::new(1);
        let router = Router::new()
            .route(
                "/slow",
                get(|| async { std::future::pending::<()>().await }),
            )
            .layer(TimeoutLayer::with_status_code(
                StatusCode::REQUEST_TIMEOUT,
                Duration::from_millis(10),
            ))
            .layer(middleware::from_fn_with_state(
                (reliability.clone(), Transport::Operator),
                observe,
            ));
        assert_eq!(
            get_path(router, "/slow").await.status(),
            StatusCode::REQUEST_TIMEOUT
        );
        let counts = &reliability.snapshot()["transports"][0]["counts"];
        assert_eq!(counts["timeout"], 1);
        assert_eq!(counts["in_flight"], 0);
        assert!(reliability.admit(Transport::Operator).is_some());
    }
}
