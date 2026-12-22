//! Authenticated, read-only ETA planning over a pinned graph and tenant traffic.
//! No reservation, assignment, billing or user-provided speed overrides.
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
use spector_core::{DomainError, Principal};
use spector_eta::{EtaError, RideEta, RideEtaRequest, RouteEta, RouteEtaRequest};

pub(crate) fn routes() -> Router<App> {
    Router::new()
        .route("/v1/eta/route", post(route))
        .route("/v1/eta/ride", post(ride))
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
#[derive(Debug)]
enum EtaApiError {
    Domain(DomainError),
    Estimate(EtaError),
    TooLarge,
}
impl From<DomainError> for EtaApiError {
    fn from(v: DomainError) -> Self {
        Self::Domain(v)
    }
}
impl From<EtaError> for EtaApiError {
    fn from(v: EtaError) -> Self {
        Self::Estimate(v)
    }
}
impl IntoResponse for EtaApiError {
    fn into_response(self) -> Response {
        if let Self::Domain(e) = self {
            return ApiError(e).into_response();
        }
        let (status, code, message) = match self {
            Self::Domain(_) => unreachable!(),
            Self::TooLarge => (
                StatusCode::PAYLOAD_TOO_LARGE,
                "payload_too_large",
                "request body too large".into(),
            ),
            Self::Estimate(e) => {
                let (status, code) = match e {
                    EtaError::Invalid(_) => (StatusCode::BAD_REQUEST, "invalid_request"),
                    EtaError::VehicleUnavailable => (
                        StatusCode::UNPROCESSABLE_ENTITY,
                        "vehicle_location_unavailable",
                    ),
                    EtaError::NoRoute => (StatusCode::UNPROCESSABLE_ENTITY, "no_route"),
                    EtaError::Budget => (StatusCode::SERVICE_UNAVAILABLE, "eta_budget"),
                    EtaError::Internal => (StatusCode::INTERNAL_SERVER_ERROR, "internal"),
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
fn parse<T>(body: Result<Json<T>, JsonRejection>) -> Result<T, EtaApiError> {
    match body {
        Ok(Json(body)) => Ok(body),
        Err(e) if e.status() == StatusCode::PAYLOAD_TOO_LARGE => Err(EtaApiError::TooLarge),
        Err(_) => Err(DomainError::Invalid("invalid ETA JSON request").into()),
    }
}
async fn route(
    State(app): State<App>,
    headers: HeaderMap,
    body: Result<Json<RouteEtaRequest>, JsonRejection>,
) -> Result<Json<RouteEta>, EtaApiError> {
    let principal = app.authenticate(credentials(&headers))?;
    Ok(Json(app.route_eta(principal, parse(body)?).await?))
}
async fn ride(
    State(app): State<App>,
    headers: HeaderMap,
    body: Result<Json<RideEtaRequest>, JsonRejection>,
) -> Result<Json<RideEta>, EtaApiError> {
    let principal = app.authenticate(credentials(&headers))?;
    Ok(Json(app.ride_eta(principal, parse(body)?).await?))
}
impl App {
    async fn route_eta(
        &self,
        principal: Principal,
        request: RouteEtaRequest,
    ) -> Result<RouteEta, EtaApiError> {
        let engine = self.eta.as_ref().ok_or(DomainError::Unavailable)?.clone();
        let (graph, store) = self.traffic.as_ref().ok_or(DomainError::Unavailable)?;
        if engine.graph_sha() != graph.sha() {
            return Err(DomainError::Internal.into());
        }
        engine.validate_route(&request)?;
        let permit = self
            .permits
            .clone()
            .try_acquire_owned()
            .map_err(|_| DomainError::Unavailable)?;
        let cpu = self
            .eta_permits
            .clone()
            .try_acquire_owned()
            .map_err(|_| DomainError::Unavailable)?;
        tokio::time::timeout(self.timeout, async {
            let generation = store
                .traffic_generation(principal.tenant, graph.sha())
                .await?;
            // The blocking worker retains both permits until completion even if
            // the client cancels or the async timeout expires. No runaway queue.
            tokio::task::spawn_blocking(move || {
                let (_permit, _cpu) = (permit, cpu);
                engine.route(request, generation, spector_telemetry::now_ms())
            })
            .await
            .map_err(|_| DomainError::Internal)?
            .map_err(EtaApiError::from)
        })
        .await
        .map_err(|_| DomainError::Unavailable)?
    }
    async fn ride_eta(
        &self,
        principal: Principal,
        request: RideEtaRequest,
    ) -> Result<RideEta, EtaApiError> {
        let engine = self.eta.as_ref().ok_or(DomainError::Unavailable)?.clone();
        let (graph, store) = self.traffic.as_ref().ok_or(DomainError::Unavailable)?;
        let telemetry = self.telemetry.as_ref().ok_or(DomainError::Unavailable)?;
        if engine.graph_sha() != graph.sha() {
            return Err(DomainError::Internal.into());
        }
        engine.validate_ride(&request)?;
        let permit = self
            .permits
            .clone()
            .try_acquire_owned()
            .map_err(|_| DomainError::Unavailable)?;
        let cpu = self
            .eta_permits
            .clone()
            .try_acquire_owned()
            .map_err(|_| DomainError::Unavailable)?;
        tokio::time::timeout(self.timeout, async {
            let (generation, location) = tokio::try_join!(
                store.traffic_generation(principal.tenant, graph.sha()),
                telemetry.latest(
                    principal.tenant,
                    request.vehicle_id,
                    spector_telemetry::now_ms()
                )
            )?;
            tokio::task::spawn_blocking(move || {
                let (_permit, _cpu) = (permit, cpu);
                engine.ride(request, location, generation, spector_telemetry::now_ms())
            })
            .await
            .map_err(|_| DomainError::Internal)?
            .map_err(EtaApiError::from)
        })
        .await
        .map_err(|_| DomainError::Unavailable)?
    }
}
