//! Private Saudi tariff, price quote and fare agreement API. No passenger
//! client controls rates, distance, duration, tax, or final amount.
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
use serde::Deserialize;
use spector_core::{DomainError, Principal};
use spector_eta::RouteEtaRequest;
use spector_pricing::*;
use std::future::Future;
use tokio::sync::OwnedSemaphorePermit;
use uuid::Uuid;
mod intelligence;
#[derive(Debug)]
pub(crate) enum Error {
    Domain(DomainError),
    Fare(FareError),
    TooLarge,
}
impl From<DomainError> for Error {
    fn from(e: DomainError) -> Self {
        Self::Domain(e)
    }
}
impl From<FareError> for Error {
    fn from(e: FareError) -> Self {
        Self::Fare(e)
    }
}
impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let (status, code, message) = match self {
            Self::Domain(e) => return ApiError(e).into_response(),
            Self::TooLarge => (
                StatusCode::PAYLOAD_TOO_LARGE,
                "payload_too_large",
                "fare request too large".into(),
            ),
            Self::Fare(e) => {
                let (status, code) = match e {
                    FareError::Invalid(_) => (StatusCode::BAD_REQUEST, "invalid_request"),
                    FareError::NotFound => (StatusCode::NOT_FOUND, "not_found"),
                    FareError::Conflict => (StatusCode::CONFLICT, "fare_conflict"),
                    FareError::Expired => (StatusCode::CONFLICT, "fare_expired"),
                    FareError::ApprovalRequired => {
                        (StatusCode::FORBIDDEN, "tariff_approval_required")
                    }
                    FareError::MeterEstimateOnly => {
                        (StatusCode::UNPROCESSABLE_ENTITY, "meter_estimate_only")
                    }
                    FareError::NoRoute => (StatusCode::UNPROCESSABLE_ENTITY, "no_route"),
                    FareError::Unavailable => (StatusCode::SERVICE_UNAVAILABLE, "fare_unavailable"),
                    FareError::Internal => (StatusCode::INTERNAL_SERVER_ERROR, "internal"),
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
pub(crate) fn routes() -> Router<App> {
    Router::new()
        .route("/v1/fare/tariffs", post(publish).get(list))
        .route("/v1/fare/tariffs/{id}", get(tariff))
        .route("/v1/fare/tariffs/{id}/retire", post(retire))
        .route("/v1/trips/{id}/fare/quotes", post(quote))
        .route("/v1/trips/{id}/fare/quotes/{quote_id}", get(quote_detail))
        .route("/v1/trips/{id}/fare/accept", post(accept_quote))
        .route("/v1/trips/{id}/fare/finalize", post(finalize_fare))
        .route("/v1/trips/{id}/fare", get(agreement))
        .merge(intelligence::routes())
        .layer(middleware::from_fn(no_store))
}
pub(crate) async fn no_store(request: Request, next: Next) -> Response {
    let mut r = next.run(request).await;
    r.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    r
}
fn body<T>(v: Result<Json<T>, JsonRejection>) -> Result<T, Error> {
    match v {
        Ok(Json(r)) => Ok(r),
        Err(e) if e.status() == StatusCode::PAYLOAD_TOO_LARGE => Err(Error::TooLarge),
        Err(_) => Err(DomainError::Invalid("invalid fare JSON").into()),
    }
}
fn path<T>(v: Result<Path<T>, PathRejection>) -> Result<T, Error> {
    Ok(v.map_err(|_| DomainError::Invalid("invalid fare path"))?.0)
}
fn authorize(app: &App, h: &HeaderMap, write: bool) -> Result<Principal, Error> {
    let p = app.authenticate(credentials(h))?;
    if write {
        p.require_write()?;
    }
    Ok(p)
}
fn store(app: &App) -> Result<&dyn FareStore, Error> {
    Ok(app.fare.as_deref().ok_or(DomainError::Unavailable)?)
}
fn permit(app: &App) -> Result<OwnedSemaphorePermit, Error> {
    app.permits
        .clone()
        .try_acquire_owned()
        .map_err(|_| DomainError::Unavailable.into())
}
async fn timed<T>(app: &App, f: impl Future<Output = Result<T, FareError>>) -> Result<T, Error> {
    let _permit = permit(app)?;
    Ok(tokio::time::timeout(app.timeout, f)
        .await
        .map_err(|_| DomainError::Unavailable)??)
}
async fn publish(
    State(app): State<App>,
    h: HeaderMap,
    value: Result<Json<Tariff>, JsonRejection>,
) -> Result<Response, Error> {
    let p = authorize(&app, &h, true)?;
    let item = timed(
        &app,
        store(&app)?.fare_tariff_publish(p.tenant, body(value)?),
    )
    .await?;
    Ok((
        if item.replayed {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
        Json(item),
    )
        .into_response())
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PageQuery {
    after_id: Option<Uuid>,
    #[serde(default = "limit")]
    limit: u32,
}
fn limit() -> u32 {
    50
}
async fn list(
    State(app): State<App>,
    h: HeaderMap,
    q: Result<Query<PageQuery>, QueryRejection>,
) -> Result<Json<TariffPage>, Error> {
    let p = authorize(&app, &h, false)?;
    let q = q
        .map_err(|_| DomainError::Invalid("invalid tariff page"))?
        .0;
    Ok(Json(
        timed(
            &app,
            store(&app)?.fare_tariffs(p.tenant, q.after_id, q.limit),
        )
        .await?,
    ))
}
async fn tariff(
    State(app): State<App>,
    h: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Result<Json<TariffRecord>, Error> {
    let p = authorize(&app, &h, false)?;
    Ok(Json(
        timed(&app, store(&app)?.fare_tariff(p.tenant, path(id)?)).await?,
    ))
}
async fn retire(
    State(app): State<App>,
    h: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Result<Json<Outcome<TariffRecord>>, Error> {
    let p = authorize(&app, &h, true)?;
    Ok(Json(
        timed(&app, store(&app)?.fare_tariff_retire(p.tenant, path(id)?)).await?,
    ))
}
impl App {
    async fn fare_evidence(
        &self,
        p: Principal,
        id: Uuid,
        req: QuoteRequest,
        permit: OwnedSemaphorePermit,
    ) -> Result<(Evidence, OwnedSemaphorePermit), Error> {
        let trip_store = self.trip.as_ref().ok_or(DomainError::Unavailable)?;
        let engine = self.eta.as_ref().ok_or(DomainError::Unavailable)?.clone();
        let (graph, traffic) = self.traffic.as_ref().ok_or(DomainError::Unavailable)?;
        let (trip, record) = tokio::try_join!(
            async {
                trip_store
                    .trip_get(p.tenant, id)
                    .await
                    .map_err(FareError::from)
                    .map_err(Error::from)
            },
            async {
                store(self)?
                    .fare_tariff(p.tenant, req.tariff_id)
                    .await
                    .map_err(Error::from)
            }
        )?;
        req.validate_trip(&trip, &record.tariff)?;
        record.active(self.runtime_mode, spector_telemetry::now_ms())?;
        if record.tariff.graph_sha256 != graph.sha() || engine.graph_sha() != graph.sha() {
            return Err(FareError::Conflict.into());
        }
        let cpu = self
            .eta_permits
            .clone()
            .try_acquire_owned()
            .map_err(|_| DomainError::Unavailable)?;
        let generation = traffic.traffic_generation(p.tenant, graph.sha()).await?;
        let route = RouteEtaRequest {
            graph_sha256: record.tariff.graph_sha256,
            origin: trip.request.pickup,
            destination: trip.request.dropoff,
            avoid_tolls: record.tariff.avoid_tolls,
        };
        // Retain both limits during any blocking work, including cancellation.
        tokio::task::spawn_blocking(move || {
            let _cpu = cpu;
            let eta = engine
                .route(route, generation, spector_telemetry::now_ms())
                .map_err(FareError::from)?;
            Ok::<_, FareError>((Evidence::from_eta(&eta)?, permit))
        })
        .await
        .map_err(|_| DomainError::Internal)?
        .map_err(Error::from)
    }
}
async fn quote(
    State(app): State<App>,
    h: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    value: Result<Json<QuoteRequest>, JsonRejection>,
) -> Result<Response, Error> {
    let p = authorize(&app, &h, true)?;
    let id = path(id)?;
    let req: QuoteRequest = body(value)?;
    req.validate()?;
    let permit = permit(&app)?;
    let store = store(&app)?;
    let result = tokio::time::timeout(app.timeout, async {
        if let Some(q) = store.fare_quote_lookup(p.tenant, id, req.quote_id).await? {
            if q.request != req {
                return Err(FareError::Conflict.into());
            }
            return Ok(Outcome {
                item: q,
                replayed: true,
            });
        }
        let (evidence, _permit) = match app.fare_evidence(p, id, req, permit).await {
            Ok(r) => r,
            Err(e) => {
                // A simultaneous caller may already have committed the quote.
                if let Some(q) = store.fare_quote_lookup(p.tenant, id, req.quote_id).await? {
                    if q.request != req {
                        return Err(FareError::Conflict.into());
                    }
                    return Ok(Outcome {
                        item: q,
                        replayed: true,
                    });
                }
                return Err(e);
            }
        };
        Ok::<_, Error>(store.fare_issue(p.tenant, id, req, evidence).await?)
    })
    .await
    .map_err(|_| DomainError::Unavailable)??;
    Ok((
        if result.replayed {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
        Json(result),
    )
        .into_response())
}
async fn quote_detail(
    State(app): State<App>,
    h: HeaderMap,
    ids: Result<Path<(Uuid, Uuid)>, PathRejection>,
) -> Result<Json<Quote>, Error> {
    let p = authorize(&app, &h, false)?;
    let (trip, id) = path(ids)?;
    Ok(Json(
        timed(&app, store(&app)?.fare_quote_lookup(p.tenant, trip, id))
            .await?
            .ok_or(FareError::NotFound)?,
    ))
}
async fn accept_quote(
    State(app): State<App>,
    h: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    value: Result<Json<AcceptRequest>, JsonRejection>,
) -> Result<Json<Outcome<Acceptance>>, Error> {
    let p = authorize(&app, &h, true)?;
    Ok(Json(
        timed(
            &app,
            store(&app)?.fare_accept(p.tenant, path(id)?, body(value)?),
        )
        .await?,
    ))
}
async fn finalize_fare(
    State(app): State<App>,
    h: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    value: Result<Json<FinalizeRequest>, JsonRejection>,
) -> Result<Json<Outcome<FinalFare>>, Error> {
    let p = authorize(&app, &h, true)?;
    Ok(Json(
        timed(
            &app,
            store(&app)?.fare_finalize(p.tenant, path(id)?, body(value)?),
        )
        .await?,
    ))
}
async fn agreement(
    State(app): State<App>,
    h: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Result<Json<Agreement>, Error> {
    let p = authorize(&app, &h, false)?;
    Ok(Json(
        timed(&app, store(&app)?.fare_agreement(p.tenant, path(id)?)).await?,
    ))
}
