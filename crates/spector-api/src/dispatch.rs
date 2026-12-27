//! Private operator endpoints. Preview cannot commit; execute accepts only
//! policy inputs, never a client-selected driver, ETA, plan or assignment.
use crate::{
    http::{credentials, ApiError},
    App,
};
use axum::{
    extract::{
        rejection::{JsonRejection, PathRejection},
        Path, Request, State,
    },
    http::{header, HeaderMap, HeaderValue, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use spector_core::{DomainError, Principal};
use spector_dispatch::*;
use tokio::sync::OwnedSemaphorePermit;
use uuid::Uuid;

#[derive(Debug)]
pub(crate) enum Error {
    Domain(DomainError),
    Dispatch(DispatchError),
    TooLarge,
}
impl From<DomainError> for Error {
    fn from(e: DomainError) -> Self {
        Self::Domain(e)
    }
}
impl From<DispatchError> for Error {
    fn from(e: DispatchError) -> Self {
        Self::Dispatch(e)
    }
}
impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let (status, code, message) = match self {
            Self::Domain(e) => return ApiError(e).into_response(),
            Self::TooLarge => (
                StatusCode::PAYLOAD_TOO_LARGE,
                "payload_too_large",
                "dispatch request too large".into(),
            ),
            Self::Dispatch(e) => {
                let (status, code) = match e {
                    DispatchError::Invalid(_) => (StatusCode::BAD_REQUEST, "invalid_request"),
                    DispatchError::NotFound => (StatusCode::NOT_FOUND, "not_found"),
                    DispatchError::Conflict => (StatusCode::CONFLICT, "dispatch_conflict"),
                    DispatchError::SupplyChanged => (StatusCode::CONFLICT, "supply_changed"),
                    DispatchError::Unavailable => {
                        (StatusCode::SERVICE_UNAVAILABLE, "dispatch_unavailable")
                    }
                    DispatchError::Internal => (StatusCode::INTERNAL_SERVER_ERROR, "internal"),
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
mod queue;

pub(crate) fn routes() -> Router<App> {
    Router::new()
        .route("/v1/trips/{id}/dispatch/preview", post(preview))
        .route("/v1/trips/{id}/dispatch", post(execute))
        .route("/v1/trips/{id}/dispatch/{dispatch_id}", get(details))
        .merge(queue::routes())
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
fn body(value: Result<Json<DispatchRequest>, JsonRejection>) -> Result<DispatchRequest, Error> {
    match value {
        Ok(Json(r)) => {
            r.validate()?;
            Ok(r)
        }
        Err(e) if e.status() == StatusCode::PAYLOAD_TOO_LARGE => Err(Error::TooLarge),
        Err(_) => Err(DomainError::Invalid("invalid dispatch JSON").into()),
    }
}
fn path<T>(value: Result<Path<T>, PathRejection>) -> Result<T, Error> {
    Ok(value
        .map_err(|_| DomainError::Invalid("invalid dispatch path"))?
        .0)
}
fn permit(app: &App) -> Result<OwnedSemaphorePermit, Error> {
    app.permits
        .clone()
        .try_acquire_owned()
        .map_err(|_| DomainError::Unavailable.into())
}
impl App {
    async fn dispatch_plan(
        &self,
        p: Principal,
        id: Uuid,
        request: DispatchRequest,
        permit: OwnedSemaphorePermit,
    ) -> Result<(Plan, OwnedSemaphorePermit), Error> {
        let trip_store = self.trip.as_ref().ok_or(DomainError::Unavailable)?;
        let fleet = self.fleet.as_ref().ok_or(DomainError::Unavailable)?;
        let engine = self.eta.as_ref().ok_or(DomainError::Unavailable)?.clone();
        let (graph, traffic) = self.traffic.as_ref().ok_or(DomainError::Unavailable)?;
        if request.graph_sha256 != graph.sha() || engine.graph_sha() != graph.sha() {
            return Err(DispatchError::Invalid("graph_sha256 must identify active graph").into());
        }
        let trip = trip_store
            .trip_get(p.tenant, id)
            .await
            .map_err(DispatchError::from)?;
        let q = request.query(&trip)?;
        let cpu = self
            .eta_permits
            .clone()
            .try_acquire_owned()
            .map_err(|_| DomainError::Unavailable)?;
        let (candidates, generation) = tokio::try_join!(
            async {
                fleet
                    .candidates(p.tenant, q)
                    .await
                    .map_err(DispatchError::from)
                    .map_err(Error::from)
            },
            async {
                traffic
                    .traffic_generation(p.tenant, graph.sha())
                    .await
                    .map_err(Error::from)
            }
        )?;
        // Both permits remain owned by the blocking work even on timeout.
        tokio::task::spawn_blocking(move || {
            let _cpu = cpu;
            let plan = spector_dispatch::plan(
                &engine,
                &trip,
                request,
                candidates,
                generation,
                spector_telemetry::now_ms(),
            )?;
            Ok::<_, DispatchError>((plan, permit))
        })
        .await
        .map_err(|_| DomainError::Internal)?
        .map_err(Error::from)
    }
}
async fn preview(
    State(app): State<App>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    value: Result<Json<DispatchRequest>, JsonRejection>,
) -> Result<Json<Plan>, Error> {
    let p = app.authenticate(credentials(&headers))?;
    let id = path(id)?;
    let request = body(value)?;
    let permit = permit(&app)?;
    let (plan, _permit) =
        tokio::time::timeout(app.timeout, app.dispatch_plan(p, id, request, permit))
            .await
            .map_err(|_| DomainError::Unavailable)??;
    Ok(Json(plan))
}
async fn execute(
    State(app): State<App>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    value: Result<Json<DispatchRequest>, JsonRejection>,
) -> Result<Json<Outcome>, Error> {
    let p = app.authenticate(credentials(&headers))?;
    p.require_write()?;
    let id = path(id)?;
    let request = body(value)?;
    Ok(Json(app.dispatch_for(p, id, request).await?))
}
impl App {
    pub(crate) async fn dispatch_for(
        &self,
        p: Principal,
        id: Uuid,
        request: DispatchRequest,
    ) -> Result<Outcome, Error> {
        request.validate()?;
        let permit = permit(self)?;
        let store = self.dispatch.as_ref().ok_or(DomainError::Unavailable)?;
        let result = tokio::time::timeout(self.timeout, async {
            if let Some(decision) = store
                .dispatch_lookup(p.tenant, id, request.dispatch_id)
                .await?
            {
                if decision.plan.request != request {
                    return Err(DispatchError::Conflict.into());
                }
                return Ok(Outcome {
                    decision,
                    replayed: true,
                });
            }
            let (plan, _permit) = match self.dispatch_plan(p, id, request.clone(), permit).await {
                Ok(planned) => planned,
                Err(e @ Error::Dispatch(DispatchError::Conflict)) => {
                    // The first caller may have committed after our initial lookup.
                    if let Some(decision) = store
                        .dispatch_lookup(p.tenant, id, request.dispatch_id)
                        .await?
                    {
                        if decision.plan.request != request {
                            return Err(DispatchError::Conflict.into());
                        }
                        return Ok(Outcome {
                            decision,
                            replayed: true,
                        });
                    }
                    return Err(e);
                }
                Err(e) => return Err(e),
            };
            if plan.ranked.is_empty() {
                return store
                    .dispatch_commit(p.tenant, &plan, None)
                    .await
                    .map_err(Error::from);
            }
            for index in 0..plan.ranked.len().min(MAX_CLAIM_ATTEMPTS) {
                match store.dispatch_commit(p.tenant, &plan, Some(index)).await {
                    Ok(o) => return Ok(o),
                    Err(DispatchError::SupplyChanged) => continue,
                    Err(e) => return Err(e.into()),
                }
            }
            Err(DispatchError::SupplyChanged.into())
        })
        .await
        .map_err(|_| DomainError::Unavailable)??;
        Ok(result)
    }
}

async fn details(
    State(app): State<App>,
    headers: HeaderMap,
    value: Result<Path<(Uuid, Uuid)>, PathRejection>,
) -> Result<Json<Decision>, Error> {
    let p = app.authenticate(credentials(&headers))?;
    let (trip, id) = path(value)?;
    let _permit = permit(&app)?;
    let store = app.dispatch.as_ref().ok_or(DomainError::Unavailable)?;
    let decision = tokio::time::timeout(app.timeout, store.dispatch_lookup(p.tenant, trip, id))
        .await
        .map_err(|_| DomainError::Unavailable)??
        .ok_or(DispatchError::NotFound)?;
    Ok(Json(decision))
}
