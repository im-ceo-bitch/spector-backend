//! Private airport and regional mobility endpoints. Plans are generated on
//! the server; no caller may submit coordinates of a car, ETA or queue rank.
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
use spector_mobility::*;
use std::future::Future;
use tokio::sync::OwnedSemaphorePermit;
use uuid::Uuid;

#[derive(Debug)]
pub(crate) enum Error {
    Domain(DomainError),
    Mobility(MobilityError),
    TooLarge,
}
impl From<DomainError> for Error {
    fn from(e: DomainError) -> Self {
        Self::Domain(e)
    }
}
impl From<MobilityError> for Error {
    fn from(e: MobilityError) -> Self {
        Self::Mobility(e)
    }
}
impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let (status, code, message) = match self {
            Self::Domain(e) => return ApiError(e).into_response(),
            Self::TooLarge => (
                StatusCode::PAYLOAD_TOO_LARGE,
                "payload_too_large",
                "mobility request too large".into(),
            ),
            Self::Mobility(e) => {
                let (status, code) = match e {
                    MobilityError::Invalid(_) => (StatusCode::BAD_REQUEST, "invalid_request"),
                    MobilityError::NotFound => (StatusCode::NOT_FOUND, "not_found"),
                    MobilityError::Conflict => (StatusCode::CONFLICT, "mobility_conflict"),
                    MobilityError::Inactive => (StatusCode::FORBIDDEN, "policy_inactive"),
                    MobilityError::Full => (StatusCode::CONFLICT, "queue_full"),
                    MobilityError::SupplyChanged => (StatusCode::CONFLICT, "queue_supply_changed"),
                    MobilityError::NoRoute => {
                        (StatusCode::UNPROCESSABLE_ENTITY, "no_feasible_route")
                    }
                    MobilityError::Unavailable => {
                        (StatusCode::SERVICE_UNAVAILABLE, "mobility_unavailable")
                    }
                    MobilityError::Internal => (StatusCode::INTERNAL_SERVER_ERROR, "internal"),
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
        .route("/v1/mobility/policies", post(publish).get(list))
        .route("/v1/mobility/policies/{id}", get(detail))
        .route("/v1/mobility/policies/{id}/retire", post(retire))
        .route("/v1/mobility/airports/{id}/queue", get(queue))
        .route("/v1/mobility/airports/{id}/tickets", post(join))
        .route(
            "/v1/mobility/airports/{id}/tickets/{ticket}/withdraw",
            post(withdraw),
        )
        .route("/v1/mobility/airports/{id}/claims", post(claim))
        .route(
            "/v1/mobility/airports/{id}/claims/{claim}",
            get(claim_detail),
        )
        .route("/v1/mobility/regions/{id}/preview", post(regional))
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
fn body<T>(v: Result<Json<T>, JsonRejection>) -> Result<T, Error> {
    match v {
        Ok(Json(v)) => Ok(v),
        Err(e) if e.status() == StatusCode::PAYLOAD_TOO_LARGE => Err(Error::TooLarge),
        Err(_) => Err(DomainError::Invalid("invalid mobility JSON").into()),
    }
}
fn path<T>(v: Result<Path<T>, PathRejection>) -> Result<T, Error> {
    Ok(
        v.map_err(|_| DomainError::Invalid("invalid mobility path"))?
            .0,
    )
}
fn auth(app: &App, h: &HeaderMap, write: bool) -> Result<Principal, Error> {
    let p = app.authenticate(credentials(h))?;
    if write {
        p.require_write()?;
    }
    Ok(p)
}
fn store(app: &App) -> Result<&dyn MobilityStore, Error> {
    Ok(app.mobility.as_deref().ok_or(DomainError::Unavailable)?)
}
fn permit(app: &App) -> Result<OwnedSemaphorePermit, Error> {
    app.permits
        .clone()
        .try_acquire_owned()
        .map_err(|_| DomainError::Unavailable.into())
}
async fn timed<T>(
    app: &App,
    f: impl Future<Output = Result<T, MobilityError>>,
) -> Result<T, Error> {
    let _permit = permit(app)?;
    Ok(tokio::time::timeout(app.timeout, f)
        .await
        .map_err(|_| DomainError::Unavailable)??)
}
fn outcome<T: serde::Serialize>(o: Outcome<T>) -> Response {
    (
        if o.replayed {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
        Json(o),
    )
        .into_response()
}
async fn publish(
    State(app): State<App>,
    h: HeaderMap,
    v: Result<Json<Policy>, JsonRejection>,
) -> Result<Response, Error> {
    let p = auth(&app, &h, true)?;
    let value = body(v)?;
    Ok(outcome(
        timed(&app, store(&app)?.mobility_publish(p.tenant, value)).await?,
    ))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Page {
    after_id: Option<Uuid>,
    #[serde(default = "default_limit")]
    limit: u32,
}
fn default_limit() -> u32 {
    50
}
async fn list(
    State(app): State<App>,
    h: HeaderMap,
    q: Result<Query<Page>, QueryRejection>,
) -> Result<Json<PolicyPage>, Error> {
    let p = auth(&app, &h, false)?;
    let q = q
        .map_err(|_| DomainError::Invalid("invalid mobility page"))?
        .0;
    Ok(Json(
        timed(
            &app,
            store(&app)?.mobility_policies(p.tenant, q.after_id, q.limit),
        )
        .await?,
    ))
}
async fn detail(
    State(app): State<App>,
    h: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Result<Json<PolicyRecord>, Error> {
    let p = auth(&app, &h, false)?;
    Ok(Json(
        timed(&app, store(&app)?.mobility_policy(p.tenant, path(id)?)).await?,
    ))
}
async fn retire(
    State(app): State<App>,
    h: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Result<Json<Outcome<PolicyRecord>>, Error> {
    let p = auth(&app, &h, true)?;
    Ok(Json(
        timed(&app, store(&app)?.mobility_retire(p.tenant, path(id)?)).await?,
    ))
}
async fn queue(
    State(app): State<App>,
    h: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Result<Json<QueueSnapshot>, Error> {
    let p = auth(&app, &h, false)?;
    Ok(Json(
        timed(&app, store(&app)?.mobility_queue(p.tenant, path(id)?)).await?,
    ))
}
async fn join(
    State(app): State<App>,
    h: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    v: Result<Json<JoinRequest>, JsonRejection>,
) -> Result<Response, Error> {
    let p = auth(&app, &h, true)?;
    Ok(outcome(
        timed(
            &app,
            store(&app)?.mobility_join(p.tenant, path(id)?, body(v)?),
        )
        .await?,
    ))
}
async fn withdraw(
    State(app): State<App>,
    h: HeaderMap,
    ids: Result<Path<(Uuid, Uuid)>, PathRejection>,
) -> Result<Json<Outcome<Ticket>>, Error> {
    let p = auth(&app, &h, true)?;
    let (id, tid) = path(ids)?;
    Ok(Json(
        timed(&app, store(&app)?.mobility_withdraw(p.tenant, id, tid)).await?,
    ))
}
async fn claim_detail(
    State(app): State<App>,
    h: HeaderMap,
    ids: Result<Path<(Uuid, Uuid)>, PathRejection>,
) -> Result<Json<ClaimDecision>, Error> {
    let p = auth(&app, &h, false)?;
    let (id, c) = path(ids)?;
    Ok(Json(
        timed(&app, store(&app)?.mobility_claim_lookup(p.tenant, id, c))
            .await?
            .ok_or(MobilityError::NotFound)?,
    ))
}
fn replay(old: ClaimDecision, req: &ClaimRequest) -> Result<Outcome<ClaimDecision>, Error> {
    if &old.request != req {
        return Err(MobilityError::Conflict.into());
    }
    Ok(Outcome {
        item: old,
        replayed: true,
    })
}
impl App {
    pub(crate) async fn airport_plan(
        &self,
        principal: Principal,
        id: Uuid,
        req: &ClaimRequest,
        permit: OwnedSemaphorePermit,
    ) -> Result<(spector_dispatch::Plan, OwnedSemaphorePermit), Error> {
        let context = store(self)?
            .mobility_prepare(principal.tenant, id, req)
            .await?;
        let engine = self.eta.as_ref().ok_or(DomainError::Unavailable)?.clone();
        let (graph, traffic) = self.traffic.as_ref().ok_or(DomainError::Unavailable)?;
        if graph.sha() != context.policy.policy.graph_sha256 || engine.graph_sha() != graph.sha() {
            return Err(MobilityError::Inactive.into());
        }
        let request = req.dispatch_request(&context.policy.policy)?;
        let generation = traffic
            .traffic_generation(principal.tenant, graph.sha())
            .await?;
        let cpu = self
            .eta_permits
            .clone()
            .try_acquire_owned()
            .map_err(|_| DomainError::Unavailable)?;
        tokio::task::spawn_blocking(move || {
            let _cpu = cpu;
            let airport = context.policy.policy.airport()?;
            let plan = spector_dispatch::plan_with_snap_guard(
                &engine,
                &context.trip,
                request,
                context.candidates,
                generation,
                spector_telemetry::now_ms(),
                |staging, arrival, departure| airport.admits_road_pair(staging, arrival, departure),
            )
            .map_err(MobilityError::from)?;
            if plan.disposition != spector_dispatch::Disposition::Ranked {
                return Err(MobilityError::NoRoute);
            }
            Ok((plan, permit))
        })
        .await
        .map_err(|_| DomainError::Internal)?
        .map_err(Error::from)
    }
}
async fn claim(
    State(app): State<App>,
    h: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    v: Result<Json<ClaimRequest>, JsonRejection>,
) -> Result<Response, Error> {
    let p = auth(&app, &h, true)?;
    let id = path(id)?;
    let req: ClaimRequest = body(v)?;
    req.validate()?;
    let permit = permit(&app)?;
    let s = store(&app)?;
    let item = tokio::time::timeout(app.timeout, async {
        if let Some(old) = s.mobility_claim_lookup(p.tenant, id, req.claim_id).await? {
            return replay(old, &req);
        }
        let result = async {
            let (plan, _permit) = app.airport_plan(p, id, &req, permit).await?;
            Ok::<_, Error>(s.mobility_commit(p.tenant, id, &req, &plan).await?)
        }
        .await;
        match result {
            Ok(r) => Ok(r),
            Err(e) => {
                // A concurrent equivalent request might already have completed.
                if let Some(old) = s.mobility_claim_lookup(p.tenant, id, req.claim_id).await? {
                    replay(old, &req)
                } else {
                    Err(e)
                }
            }
        }
    })
    .await
    .map_err(|_| DomainError::Unavailable)??;
    Ok(outcome(item))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RegionRequest {
    trip_id: Uuid,
    expected_trip_revision: i64,
}
async fn regional(
    State(app): State<App>,
    h: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    v: Result<Json<RegionRequest>, JsonRejection>,
) -> Result<Json<RegionalPreview>, Error> {
    let p = auth(&app, &h, false)?;
    let id = path(id)?;
    let req: RegionRequest = body(v)?;
    valid_id(req.trip_id)?;
    if req.expected_trip_revision < 1 {
        return Err(MobilityError::Invalid("invalid trip revision").into());
    }
    let permit = permit(&app)?;
    let result = tokio::time::timeout(app.timeout, async {
        let s = store(&app)?;
        let ts = app.trip.as_ref().ok_or(DomainError::Unavailable)?;
        let (record, trip) = tokio::try_join!(
            async { Ok::<_, Error>(s.mobility_policy(p.tenant, id).await?) },
            async {
                Ok::<_, Error>(
                    ts.trip_get(p.tenant, req.trip_id)
                        .await
                        .map_err(MobilityError::from)?,
                )
            }
        )?;
        record.active(app.runtime_mode, spector_telemetry::now_ms())?;
        if trip.revision != req.expected_trip_revision {
            return Err(MobilityError::Conflict.into());
        }
        let corridor = record.policy.corridor()?.clone();
        let engine = app.eta.as_ref().ok_or(DomainError::Unavailable)?.clone();
        let (graph, traffic) = app.traffic.as_ref().ok_or(DomainError::Unavailable)?;
        if graph.sha() != record.policy.graph_sha256 || engine.graph_sha() != graph.sha() {
            return Err(MobilityError::Inactive.into());
        }
        let route = corridor.route_request(&trip, record.policy.graph_sha256)?;
        let generation = traffic.traffic_generation(p.tenant, graph.sha()).await?;
        let cpu = app
            .eta_permits
            .clone()
            .try_acquire_owned()
            .map_err(|_| DomainError::Unavailable)?;
        let (eta, _permit, corridor) = tokio::task::spawn_blocking(move || {
            let _cpu = cpu;
            let e = engine
                .route(route, generation, spector_telemetry::now_ms())
                .map_err(MobilityError::from)?;
            corridor.validate_route(&e)?;
            Ok::<_, MobilityError>((e, permit, corridor))
        })
        .await
        .map_err(|_| DomainError::Internal)?
        .map_err(Error::from)?;
        s.mobility_policy(p.tenant, id)
            .await?
            .active(app.runtime_mode, spector_telemetry::now_ms())?;
        if ts
            .trip_get(p.tenant, req.trip_id)
            .await
            .map_err(MobilityError::from)?
            .revision
            != req.expected_trip_revision
        {
            return Err(MobilityError::Conflict.into());
        }
        Ok::<_, Error>(RegionalPreview {
            schema_version: SCHEMA,
            runtime_mode: app.runtime_mode,
            policy_id: id,
            trip_id: req.trip_id,
            trip_revision: req.expected_trip_revision,
            origin_label: corridor.origin_label,
            destination_label: corridor.destination_label,
            eta,
            advisory_only: true,
        })
    })
    .await
    .map_err(|_| DomainError::Unavailable)??;
    Ok(Json(result))
}
