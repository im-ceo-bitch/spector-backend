//! Private, tenant-scoped operator API. No public rider or driver credentials.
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
use serde::Serialize;
use spector_core::{DomainError, Principal};
use spector_fleet::*;
use std::future::Future;
use uuid::Uuid;

#[derive(Debug)]
enum Error {
    Domain(DomainError),
    Fleet(FleetError),
    TooLarge,
}
impl From<DomainError> for Error {
    fn from(e: DomainError) -> Self {
        Self::Domain(e)
    }
}
impl From<FleetError> for Error {
    fn from(e: FleetError) -> Self {
        Self::Fleet(e)
    }
}
impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let (status, code, message) = match self {
            Self::Domain(e) => return ApiError(e).into_response(),
            Self::TooLarge => (
                StatusCode::PAYLOAD_TOO_LARGE,
                "payload_too_large",
                "fleet request body too large".into(),
            ),
            Self::Fleet(e) => {
                let (status, code) = match &e {
                    FleetError::Invalid(_) => (StatusCode::BAD_REQUEST, "invalid_request"),
                    FleetError::NotFound => (StatusCode::NOT_FOUND, "not_found"),
                    FleetError::Conflict => (StatusCode::CONFLICT, "fleet_conflict"),
                    FleetError::Disabled => (StatusCode::UNPROCESSABLE_ENTITY, "fleet_disabled"),
                    FleetError::Inactive => (StatusCode::UNPROCESSABLE_ENTITY, "session_inactive"),
                    FleetError::Budget => {
                        (StatusCode::SERVICE_UNAVAILABLE, "candidate_budget_exceeded")
                    }
                    FleetError::Unavailable => (StatusCode::SERVICE_UNAVAILABLE, "unavailable"),
                    FleetError::Internal => (StatusCode::INTERNAL_SERVER_ERROR, "internal"),
                };
                (status, code, e.to_string())
            }
        };
        (
            status,
            Json(serde_json::json!({"code":code,"message":message})),
        )
            .into_response()
    }
}
fn authorize(app: &App, headers: &HeaderMap, write: bool) -> Result<Principal, Error> {
    let p = app.authenticate(credentials(headers))?;
    if write {
        p.require_write()?;
    }
    Ok(p)
}
fn store(app: &App) -> Result<&dyn FleetStore, Error> {
    Ok(app.fleet.as_deref().ok_or(DomainError::Unavailable)?)
}
async fn timed<T>(
    app: &App,
    future: impl Future<Output = Result<T, FleetError>>,
) -> Result<T, Error> {
    let _permit = app
        .permits
        .try_acquire()
        .map_err(|_| DomainError::Unavailable)?;
    Ok(tokio::time::timeout(app.timeout, future)
        .await
        .map_err(|_| DomainError::Unavailable)??)
}
fn body<T>(value: Result<Json<T>, JsonRejection>) -> Result<T, Error> {
    match value {
        Ok(Json(value)) => Ok(value),
        Err(e) if e.status() == StatusCode::PAYLOAD_TOO_LARGE => Err(Error::TooLarge),
        Err(_) => Err(DomainError::Invalid("invalid fleet JSON request").into()),
    }
}
fn path<T>(value: Result<Path<T>, PathRejection>) -> Result<T, Error> {
    Ok(value
        .map_err(|_| DomainError::Invalid("invalid fleet path"))?
        .0)
}
fn query<T>(value: Result<Query<T>, QueryRejection>) -> Result<T, Error> {
    Ok(value
        .map_err(|_| DomainError::Invalid("invalid fleet query"))?
        .0)
}
fn mutation<T: Serialize>(value: Mutation<T>) -> Response {
    let status = if value.created {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    (status, Json(value)).into_response()
}
pub(crate) fn routes() -> Router<App> {
    Router::new()
        .route("/v1/fleet/registry", post(register).get(registry_list))
        .route("/v1/fleet/registry/{kind}/{id}", get(registry_get))
        .route("/v1/fleet/registry/{kind}/{id}/status", post(set_status))
        .route("/v1/fleet/sessions", post(open_session).get(session_list))
        .route("/v1/fleet/sessions/{id}", get(session_get))
        .route("/v1/fleet/sessions/{id}/transition", post(transition))
        .route("/v1/fleet/candidates", get(candidates))
        .route(
            "/v1/fleet/sessions/{id}/channel-events",
            post(channel_event),
        )
        .route("/v1/fleet/sessions/{id}/availability", get(availability))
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
async fn register(
    State(app): State<App>,
    headers: HeaderMap,
    value: Result<Json<Registration>, JsonRejection>,
) -> Result<Response, Error> {
    let p = authorize(&app, &headers, true)?;
    let request = body(value)?;
    Ok(mutation(
        timed(&app, store(&app)?.register(p.tenant, request)).await?,
    ))
}
async fn registry_list(
    State(app): State<App>,
    headers: HeaderMap,
    value: Result<Query<RegistryQuery>, QueryRejection>,
) -> Result<Json<Page<RegistryEntry>>, Error> {
    let p = authorize(&app, &headers, false)?;
    let request = query(value)?;
    Ok(Json(
        timed(&app, store(&app)?.registry_list(p.tenant, request)).await?,
    ))
}
async fn registry_get(
    State(app): State<App>,
    headers: HeaderMap,
    value: Result<Path<(RegistryKind, Uuid)>, PathRejection>,
) -> Result<Json<RegistryEntry>, Error> {
    let p = authorize(&app, &headers, false)?;
    let (kind, id) = path(value)?;
    Ok(Json(
        timed(&app, store(&app)?.registry_get(p.tenant, kind, id)).await?,
    ))
}
async fn set_status(
    State(app): State<App>,
    headers: HeaderMap,
    location: Result<Path<(RegistryKind, Uuid)>, PathRejection>,
    value: Result<Json<StatusChange>, JsonRejection>,
) -> Result<Json<RegistryEntry>, Error> {
    let p = authorize(&app, &headers, true)?;
    let (kind, id) = path(location)?;
    let request = body(value)?;
    Ok(Json(
        timed(&app, store(&app)?.set_status(p.tenant, kind, id, request)).await?,
    ))
}
async fn open_session(
    State(app): State<App>,
    headers: HeaderMap,
    value: Result<Json<OpenSession>, JsonRejection>,
) -> Result<Response, Error> {
    let p = authorize(&app, &headers, true)?;
    let request = body(value)?;
    Ok(mutation(
        timed(&app, store(&app)?.open_session(p.tenant, request)).await?,
    ))
}
async fn session_list(
    State(app): State<App>,
    headers: HeaderMap,
    value: Result<Query<SessionQuery>, QueryRejection>,
) -> Result<Json<Page<Session>>, Error> {
    let p = authorize(&app, &headers, false)?;
    let request = query(value)?;
    Ok(Json(
        timed(&app, store(&app)?.session_list(p.tenant, request)).await?,
    ))
}
async fn session_get(
    State(app): State<App>,
    headers: HeaderMap,
    value: Result<Path<Uuid>, PathRejection>,
) -> Result<Json<Session>, Error> {
    let p = authorize(&app, &headers, false)?;
    let id = path(value)?;
    Ok(Json(
        timed(&app, store(&app)?.session_get(p.tenant, id)).await?,
    ))
}
async fn transition(
    State(app): State<App>,
    headers: HeaderMap,
    location: Result<Path<Uuid>, PathRejection>,
    value: Result<Json<SessionCommand>, JsonRejection>,
) -> Result<Json<Session>, Error> {
    let p = authorize(&app, &headers, true)?;
    let id = path(location)?;
    let request = body(value)?;
    Ok(Json(
        timed(&app, store(&app)?.session_transition(p.tenant, id, request)).await?,
    ))
}
async fn candidates(
    State(app): State<App>,
    headers: HeaderMap,
    value: Result<Query<CandidateQuery>, QueryRejection>,
) -> Result<Json<CandidateResult>, Error> {
    let p = authorize(&app, &headers, false)?;
    let request = query(value)?;
    Ok(Json(
        timed(&app, store(&app)?.candidates(p.tenant, request)).await?,
    ))
}

async fn channel_event(
    State(app): State<App>,
    headers: HeaderMap,
    location: Result<Path<Uuid>, PathRejection>,
    value: Result<Json<ChannelEvent>, JsonRejection>,
) -> Result<Response, Error> {
    let p = authorize(&app, &headers, true)?;
    let id = path(location)?;
    let event = body(value)?;
    event.validate(app.runtime_mode)?;
    Ok(mutation(
        timed(&app, store(&app)?.channel_event(p.tenant, id, event)).await?,
    ))
}
async fn availability(
    State(app): State<App>,
    headers: HeaderMap,
    location: Result<Path<Uuid>, PathRejection>,
) -> Result<Json<AvailabilityView>, Error> {
    let p = authorize(&app, &headers, false)?;
    let id = path(location)?;
    Ok(Json(
        timed(&app, store(&app)?.availability(p.tenant, id)).await?,
    ))
}
