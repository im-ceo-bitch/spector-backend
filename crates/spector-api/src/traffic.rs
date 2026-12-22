//! Authenticated, tenant-private traffic manifest and bounded edge batch.
use crate::{
    http::{credentials, ApiError},
    App,
};
use axum::{
    extract::{
        rejection::{PathRejection, QueryRejection},
        Path, Query, Request, State,
    },
    http::{header, HeaderMap, HeaderValue},
    middleware::{self, Next},
    response::Response,
    routing::get,
    Json, Router,
};
use serde::Deserialize;
use spector_core::DomainError;
use spector_traffic::{TrafficReport, MAX_QUERY_EDGES};

pub(crate) fn routes() -> Router<App> {
    Router::new()
        .route("/v1/traffic/manifest", get(manifest))
        .route("/v1/traffic/edges/{edge_id}", get(edge))
        .route("/v1/traffic/edges", get(edges))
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
async fn manifest(
    State(app): State<App>,
    headers: HeaderMap,
) -> Result<Json<TrafficReport>, ApiError> {
    let principal = app.authenticate(credentials(&headers))?;
    Ok(Json(app.traffic_report(principal, None, &[]).await?))
}
async fn edge(
    State(app): State<App>,
    headers: HeaderMap,
    path: Result<Path<u32>, PathRejection>,
    query: Result<Query<GraphQuery>, QueryRejection>,
) -> Result<Json<TrafficReport>, ApiError> {
    let principal = app.authenticate(credentials(&headers))?;
    let Path(id) = path.map_err(|_| DomainError::Invalid("invalid directed edge ID"))?;
    let Query(q) = query.map_err(|_| DomainError::Invalid("graph_sha256 is required"))?;
    Ok(Json(
        app.traffic_report(principal, Some(&q.graph_sha256), &[id])
            .await?,
    ))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GraphQuery {
    graph_sha256: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EdgeQuery {
    graph_sha256: String,
    ids: String,
}
async fn edges(
    State(app): State<App>,
    headers: HeaderMap,
    query: Result<Query<EdgeQuery>, QueryRejection>,
) -> Result<Json<TrafficReport>, ApiError> {
    let principal = app.authenticate(credentials(&headers))?;
    let Query(q) = query.map_err(|_| DomainError::Invalid("invalid edge query"))?;
    if q.ids.len() > MAX_QUERY_EDGES * 11 {
        return Err(DomainError::Invalid("traffic query too large").into());
    }
    let ids = q
        .ids
        .split(',')
        .map(|id| id.parse::<u32>())
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| DomainError::Invalid("invalid directed edge IDs"))?;
    Ok(Json(
        app.traffic_report(principal, Some(&q.graph_sha256), &ids)
            .await?,
    ))
}
