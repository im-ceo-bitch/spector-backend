//! Private fleet-telemetry REST API using the existing tenant registry.
//! Driver-facing per-device authorization belongs to the enterprise integration block.
use crate::{
    http::{credentials, ApiError},
    App,
};
use axum::{
    extract::{
        rejection::{JsonRejection, PathRejection, QueryRejection},
        Path, Query, Request, State,
    },
    http::{header, HeaderMap, HeaderValue, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use spector_core::DomainError;
use spector_telemetry::{Batch, HistoryPage, HistoryQuery, NearbyQuery, NearbyResult};
use uuid::Uuid;

pub(crate) fn routes() -> Router<App> {
    Router::new()
        .route("/v1/telemetry/fixes", post(ingest))
        .route("/v1/telemetry/vehicles/{vehicle_id}/location", get(latest))
        .route("/v1/telemetry/vehicles/{vehicle_id}/history", get(history))
        .route("/v1/telemetry/nearby", get(nearby))
        .layer(middleware::from_fn(no_store))
}
async fn no_store(request: Request, next: Next) -> Response {
    let mut r = next.run(request).await;
    r.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    r
}
async fn ingest(
    State(app): State<App>,
    headers: HeaderMap,
    body: Result<Json<Batch>, JsonRejection>,
) -> Result<Response, ApiError> {
    let principal = app.authenticate(credentials(&headers))?;
    principal.require_write()?;
    let Json(batch)=match body {
        Ok(body)=>body,
        Err(e) if e.status()==StatusCode::PAYLOAD_TOO_LARGE=>return Ok((StatusCode::PAYLOAD_TOO_LARGE,Json(serde_json::json!({"code":"payload_too_large","message":"telemetry request body too large"}))).into_response()),
        Err(_)=>return Err(DomainError::Invalid("invalid telemetry JSON request").into()),
    };
    let result = app.ingest_telemetry(principal, batch).await?;
    let code = if result.receipts.iter().any(|r| r.created) {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok((code, Json(result)).into_response())
}
async fn latest(
    State(app): State<App>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let principal = app.authenticate(credentials(&headers))?;
    let Path(vehicle) = path.map_err(|_| DomainError::Invalid("invalid vehicle ID"))?;
    let location = app.latest_location(principal, vehicle).await?;
    Ok(Json(serde_json::json!({"location":location})))
}
async fn history(
    State(app): State<App>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
    query: Result<Query<HistoryQuery>, QueryRejection>,
) -> Result<Json<HistoryPage>, ApiError> {
    let principal = app.authenticate(credentials(&headers))?;
    let Path(vehicle) = path.map_err(|_| DomainError::Invalid("invalid vehicle ID"))?;
    let Query(query) =
        query.map_err(|_| DomainError::Invalid("invalid telemetry history query"))?;
    Ok(Json(app.location_history(principal, vehicle, query).await?))
}
async fn nearby(
    State(app): State<App>,
    headers: HeaderMap,
    query: Result<Query<NearbyQuery>, QueryRejection>,
) -> Result<Json<NearbyResult>, ApiError> {
    let principal = app.authenticate(credentials(&headers))?;
    let Query(query) = query.map_err(|_| DomainError::Invalid("invalid nearby query"))?;
    Ok(Json(app.nearby_locations(principal, query).await?))
}
