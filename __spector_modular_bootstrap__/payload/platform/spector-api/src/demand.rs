//! Private, aggregated demand planning. No vehicle actions or pricing changes.
use crate::{
    http::{credentials, ApiError},
    App,
};
use axum::{
    extract::{rejection::JsonRejection, Request, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use spector_core::DomainError;
use spector_demand::{AnalysisRequest, CoverageRequest, DemandStore};
use std::future::Future;
mod market_balance;
mod positioning;
pub(crate) fn routes() -> Router<App> {
    Router::new()
        .route("/v1/demand/coverage", post(coverage))
        .route("/v1/demand/analysis", post(analysis))
        .merge(positioning::routes())
        .merge(market_balance::routes())
        .layer(middleware::from_fn(no_store))
}
async fn no_store(req: Request, next: Next) -> Response {
    let mut r = next.run(req).await;
    r.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    r
}
fn body<T>(v: Result<Json<T>, JsonRejection>) -> Result<T, Response> {
    match v {
        Ok(Json(v))=>Ok(v),
        Err(e) if e.status()==StatusCode::PAYLOAD_TOO_LARGE=>Err((StatusCode::PAYLOAD_TOO_LARGE,Json(serde_json::json!({"code":"payload_too_large","message":"demand request too large"}))).into_response()),
        Err(_)=>Err(ApiError(DomainError::Invalid("invalid demand JSON")).into_response()),
    }
}
fn store(app: &App) -> Result<&dyn DemandStore, ApiError> {
    app.demand
        .as_deref()
        .ok_or(ApiError(DomainError::Unavailable))
}
async fn timed<T>(
    app: &App,
    f: impl Future<Output = Result<T, DomainError>>,
) -> Result<T, ApiError> {
    let _permit = app
        .permits
        .try_acquire()
        .map_err(|_| DomainError::Unavailable)?;
    Ok(tokio::time::timeout(app.timeout, f)
        .await
        .map_err(|_| DomainError::Unavailable)??)
}
async fn coverage(
    State(app): State<App>,
    h: HeaderMap,
    v: Result<Json<CoverageRequest>, JsonRejection>,
) -> Response {
    async {
        let p = app
            .authenticate(credentials(&h))
            .map_err(|e| ApiError(e).into_response())?;
        p.require_write().map_err(|e| ApiError(e).into_response())?;
        let req = body(v)?;
        let s = store(&app).map_err(IntoResponse::into_response)?;
        let receipt = timed(&app, s.demand_coverage(p.tenant, req, app.runtime_mode))
            .await
            .map_err(IntoResponse::into_response)?;
        Ok::<_, Response>(
            (
                if receipt.replayed {
                    StatusCode::OK
                } else {
                    StatusCode::CREATED
                },
                Json(receipt),
            )
                .into_response(),
        )
    }
    .await
    .unwrap_or_else(|r| r)
}
async fn analysis(
    State(app): State<App>,
    h: HeaderMap,
    v: Result<Json<AnalysisRequest>, JsonRejection>,
) -> Response {
    async {
        let p = app
            .authenticate(credentials(&h))
            .map_err(|e| ApiError(e).into_response())?;
        let req = body(v)?;
        let s = store(&app).map_err(IntoResponse::into_response)?;
        let result = timed(&app, s.demand_analysis(p.tenant, req, app.runtime_mode))
            .await
            .map_err(IntoResponse::into_response)?;
        Ok::<_, Response>(Json(result).into_response())
    }
    .await
    .unwrap_or_else(|r| r)
}
