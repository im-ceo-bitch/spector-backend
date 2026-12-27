//! Private tenant-scoped trip lifecycle API. No public rider/driver credentials.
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
use spector_core::{DomainError, Principal};
use spector_trip::*;
use std::future::Future;
use uuid::Uuid;

#[derive(Debug)]
enum Error {
    Domain(DomainError),
    Trip(TripError),
    TooLarge,
}
impl From<DomainError> for Error {
    fn from(e: DomainError) -> Self {
        Self::Domain(e)
    }
}
impl From<TripError> for Error {
    fn from(e: TripError) -> Self {
        Self::Trip(e)
    }
}
impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let (status, code, message) = match self {
            Self::Domain(e) => return ApiError(e).into_response(),
            Self::TooLarge => (
                StatusCode::PAYLOAD_TOO_LARGE,
                "payload_too_large",
                "trip request body too large".into(),
            ),
            Self::Trip(e) => {
                let (status, code) = match &e {
                    TripError::Invalid(_) => (StatusCode::BAD_REQUEST, "invalid_request"),
                    TripError::NotFound => (StatusCode::NOT_FOUND, "not_found"),
                    TripError::Conflict => (StatusCode::CONFLICT, "trip_conflict"),
                    TripError::IllegalTransition => {
                        (StatusCode::UNPROCESSABLE_ENTITY, "illegal_transition")
                    }
                    TripError::SupplyUnavailable => {
                        (StatusCode::UNPROCESSABLE_ENTITY, "supply_unavailable")
                    }
                    TripError::Unavailable => (StatusCode::SERVICE_UNAVAILABLE, "unavailable"),
                    TripError::Internal => (StatusCode::INTERNAL_SERVER_ERROR, "internal"),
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
fn store(app: &App) -> Result<&dyn TripStore, Error> {
    Ok(app.trip.as_deref().ok_or(DomainError::Unavailable)?)
}
async fn timed<T>(
    app: &App,
    future: impl Future<Output = Result<T, TripError>>,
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
        Err(_) => Err(DomainError::Invalid("invalid trip JSON request").into()),
    }
}
fn path<T>(value: Result<Path<T>, PathRejection>) -> Result<T, Error> {
    Ok(value
        .map_err(|_| DomainError::Invalid("invalid trip path"))?
        .0)
}
fn query<T>(value: Result<Query<T>, QueryRejection>) -> Result<T, Error> {
    Ok(value
        .map_err(|_| DomainError::Invalid("invalid trip query"))?
        .0)
}
pub(crate) fn routes() -> Router<App> {
    Router::new()
        .route("/v1/trips", post(create).get(list))
        .route("/v1/trips/{id}", get(details))
        .route("/v1/trips/{id}/commands", post(command))
        .route("/v1/trips/{id}/journal", get(journal))
        .route("/v1/trips/{id}/receipts/{command_id}", get(receipt))
        .route("/v1/trips/{id}/recovery", get(recovery_view))
        .route("/v1/trips/{id}/recovery/events", get(recovery_events))
        .route("/v1/trips/{id}/recovery/resolve", post(recovery_resolve))
        .layer(middleware::from_fn(no_store))
}
async fn no_store(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    response
}
async fn create(
    State(app): State<App>,
    headers: HeaderMap,
    value: Result<Json<NewTrip>, JsonRejection>,
) -> Result<Response, Error> {
    let p = authorize(&app, &headers, true)?;
    let request = body(value)?;
    let result = timed(&app, store(&app)?.create_trip(p.tenant, request)).await?;
    let status = if result.created {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok((status, Json(result)).into_response())
}
async fn list(
    State(app): State<App>,
    headers: HeaderMap,
    value: Result<Query<TripQuery>, QueryRejection>,
) -> Result<Json<TripPage>, Error> {
    let p = authorize(&app, &headers, false)?;
    let request = query(value)?;
    Ok(Json(
        timed(&app, store(&app)?.trip_list(p.tenant, request)).await?,
    ))
}
async fn details(
    State(app): State<App>,
    headers: HeaderMap,
    value: Result<Path<Uuid>, PathRejection>,
) -> Result<Json<Trip>, Error> {
    let p = authorize(&app, &headers, false)?;
    Ok(Json(
        timed(&app, store(&app)?.trip_get(p.tenant, path(value)?)).await?,
    ))
}
async fn command(
    State(app): State<App>,
    headers: HeaderMap,
    location: Result<Path<Uuid>, PathRejection>,
    value: Result<Json<Command>, JsonRejection>,
) -> Result<Json<CommandOutcome>, Error> {
    let p = authorize(&app, &headers, true)?;
    Ok(Json(
        timed(
            &app,
            store(&app)?.trip_command(p.tenant, path(location)?, body(value)?),
        )
        .await?,
    ))
}
async fn journal(
    State(app): State<App>,
    headers: HeaderMap,
    location: Result<Path<Uuid>, PathRejection>,
    value: Result<Query<JournalQuery>, QueryRejection>,
) -> Result<Json<JournalPage>, Error> {
    let p = authorize(&app, &headers, false)?;
    Ok(Json(
        timed(
            &app,
            store(&app)?.trip_journal(p.tenant, path(location)?, query(value)?),
        )
        .await?,
    ))
}

async fn receipt(
    State(app): State<App>,
    headers: HeaderMap,
    location: Result<Path<(Uuid, Uuid)>, PathRejection>,
) -> Result<Json<JournalEntry>, Error> {
    let p = authorize(&app, &headers, false)?;
    let (id, c) = path(location)?;
    Ok(Json(
        timed(&app, store(&app)?.trip_receipt(p.tenant, id, c))
            .await?
            .ok_or(TripError::NotFound)?,
    ))
}
async fn recovery_view(
    State(app): State<App>,
    headers: HeaderMap,
    location: Result<Path<Uuid>, PathRejection>,
) -> Result<Json<RecoveryView>, Error> {
    let p = authorize(&app, &headers, false)?;
    Ok(Json(
        timed(&app, store(&app)?.recovery_view(p.tenant, path(location)?)).await?,
    ))
}
async fn recovery_events(
    State(app): State<App>,
    headers: HeaderMap,
    location: Result<Path<Uuid>, PathRejection>,
    value: Result<Query<RecoveryQuery>, QueryRejection>,
) -> Result<Json<RecoveryPage>, Error> {
    let p = authorize(&app, &headers, false)?;
    Ok(Json(
        timed(
            &app,
            store(&app)?.recovery_events(p.tenant, path(location)?, query(value)?),
        )
        .await?,
    ))
}
async fn recovery_resolve(
    State(app): State<App>,
    headers: HeaderMap,
    location: Result<Path<Uuid>, PathRejection>,
    value: Result<Json<RecoveryCommand>, JsonRejection>,
) -> Result<Json<RecoveryOutcome>, Error> {
    let p = authorize(&app, &headers, true)?;
    Ok(Json(
        timed(
            &app,
            store(&app)?.recovery_resolve(p.tenant, path(location)?, body(value)?),
        )
        .await?,
    ))
}
