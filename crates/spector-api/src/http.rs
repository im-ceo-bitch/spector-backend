use crate::App;
use axum::{
    extract::{
        rejection::{JsonRejection, QueryRejection},
        DefaultBodyLimit, Query, State,
    },
    http::{header, HeaderMap, StatusCode},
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
    Router::new()
        .route("/health/live", get(live))
        .route("/health/ready", get(ready))
        .route("/v1/info", get(get_info))
        .route("/v1/events", get(list).post(append))
        .merge(crate::telemetry::routes())
        .merge(crate::fleet::routes())
        .merge(crate::trip::routes())
        .merge(crate::dispatch::routes())
        .merge(crate::traffic::routes())
        .merge(crate::eta::routes())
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
        .with_state(app)
}

pub(crate) fn credentials(headers: &HeaderMap) -> Option<&str> {
    headers.get(header::AUTHORIZATION)?.to_str().ok()
}

async fn live() -> Json<serde_json::Value> {
    Json(serde_json::json!({"live":true}))
}

async fn ready(State(app): State<App>) -> Result<Json<serde_json::Value>, ApiError> {
    app.ready().await?;
    Ok(Json(serde_json::json!({"ready":true})))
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
