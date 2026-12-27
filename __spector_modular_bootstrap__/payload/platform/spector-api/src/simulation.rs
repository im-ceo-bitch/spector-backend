//! Process-local bounded job controller. No simulation writes any DB table.
//! The API is intentionally disabled in production regardless of credentials.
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
use serde::{Deserialize, Serialize};
use spector_core::{DomainError, RuntimeMode, TenantId};
use spector_simulation::{Control, Report, RouteInput, Scenario, SimulationError};
use spector_traffic::TrafficGraph;
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};
use uuid::Uuid;

const MAX_RETAINED: usize = 16;
#[derive(Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Status {
    Running,
    Completed,
    Cancelled,
    Failed,
}
#[derive(Clone, Serialize)]
pub(crate) struct RunView {
    run_id: Uuid,
    runtime_mode: RuntimeMode,
    scenario_sha256: String,
    scenario_name: String,
    status: Status,
    total_requests: u64,
    processed_requests: u64,
    cancellation_requested: bool,
    report: Option<Report>,
    error_code: Option<&'static str>,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum JobOwner {
    Operator(TenantId),
    Mobile(TenantId, Uuid),
}
struct Entry {
    tenant: JobOwner,
    view: RunView,
    control: Arc<Control>,
}
impl Entry {
    fn view(&self, include_report: bool) -> RunView {
        let mut v = self.view.clone();
        v.processed_requests = self.control.processed();
        v.cancellation_requested = self.control.is_cancelled();
        if !include_report {
            v.report = None;
        }
        v
    }
}
#[derive(Default)]
struct Jobs {
    entries: VecDeque<Entry>,
    stopping: bool,
}
#[derive(Default)]
pub(crate) struct Manager {
    jobs: Mutex<Jobs>,
}
#[derive(Debug)]
pub(crate) enum Error {
    Domain(DomainError),
    Invalid(&'static str),
    NotFound,
    TooLarge,
    Busy,
    Unavailable,
}
impl From<DomainError> for Error {
    fn from(e: DomainError) -> Self {
        Self::Domain(e)
    }
}
impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let (status, code, message) = match self {
            Self::Domain(e) => return ApiError(e).into_response(),
            Self::Invalid(s) => (StatusCode::BAD_REQUEST, "invalid_scenario", s),
            Self::NotFound => (StatusCode::NOT_FOUND, "not_found", "sandbox run not found"),
            Self::TooLarge => (
                StatusCode::PAYLOAD_TOO_LARGE,
                "payload_too_large",
                "scenario exceeds body limit",
            ),
            Self::Busy => (
                StatusCode::TOO_MANY_REQUESTS,
                "sandbox_busy",
                "one sandbox job is already running",
            ),
            Self::Unavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                "sandbox_unavailable",
                "sandbox unavailable",
            ),
        };
        let mut r = (
            status,
            Json(serde_json::json!({"code":code,"message":message})),
        )
            .into_response();
        if status == StatusCode::TOO_MANY_REQUESTS {
            r.headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from_static("2"));
        }
        r
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Submit {
    pub(crate) run_id: Uuid,
    pub(crate) scenario: Scenario,
}

impl Manager {
    pub(crate) fn submit(
        self: &Arc<Self>,
        tenant: JobOwner,
        req: Submit,
        graph: Option<Arc<TrafficGraph>>,
    ) -> Result<(RunView, bool), Error> {
        if req.run_id.is_nil() {
            return Err(Error::Invalid("nil run ID"));
        }
        let fingerprint = req.scenario.fingerprint().map_err(|e| match e {
            SimulationError::Invalid(s) => Error::Invalid(s),
            _ => Error::Unavailable,
        })?;
        if matches!(req.scenario.routes, RouteInput::PinnedGraph) {
            let g = graph
                .as_ref()
                .ok_or(Error::Invalid("pinned road graph unavailable"))?;
            if g.sha() != req.scenario.tariff.graph_sha256 {
                return Err(Error::Invalid(
                    "scenario tariff graph differs from configured road graph",
                ));
            }
        }
        let mut jobs = self.jobs.lock().map_err(|_| Error::Unavailable)?;
        if jobs.stopping {
            return Err(Error::Unavailable);
        }
        if let Some(e) = jobs
            .entries
            .iter()
            .find(|e| e.tenant == tenant && e.view.run_id == req.run_id)
        {
            if e.view.scenario_sha256 != fingerprint {
                return Err(DomainError::Conflict.into());
            }
            return Ok((e.view(true), true));
        }
        if jobs
            .entries
            .iter()
            .any(|e| e.view.status == Status::Running)
        {
            return Err(Error::Busy);
        }
        if jobs.entries.len() >= MAX_RETAINED {
            jobs.entries.pop_front();
        }
        let control = Arc::new(Control::default());
        let view = RunView {
            run_id: req.run_id,
            runtime_mode: RuntimeMode::Sandbox,
            scenario_sha256: fingerprint,
            scenario_name: req.scenario.name.clone(),
            status: Status::Running,
            total_requests: req.scenario.total_requests(),
            processed_requests: 0,
            cancellation_requested: false,
            report: None,
            error_code: None,
        };
        jobs.entries.push_back(Entry {
            tenant,
            view: view.clone(),
            control: control.clone(),
        });
        // Do not hold a mutex while CPU work runs. Join failure becomes a
        // terminal record; panic or cancellation cannot permanently occupy the slot.
        let manager = self.clone();
        let run_id = req.run_id;
        let work_control = control.clone();
        tokio::spawn(async move {
            let work = tokio::task::spawn_blocking(move || {
                spector_simulation::run(
                    &req.scenario,
                    graph.as_deref().map(TrafficGraph::graph),
                    &work_control,
                )
            })
            .await;
            if let Ok(mut jobs) = manager.jobs.lock() {
                if let Some(e) = jobs
                    .entries
                    .iter_mut()
                    .find(|e| e.tenant == tenant && e.view.run_id == run_id)
                {
                    // Cancellation and completion are serialized under this lock.
                    if control.is_cancelled() || matches!(work, Ok(Err(SimulationError::Cancelled)))
                    {
                        e.view.status = Status::Cancelled;
                        e.view.error_code = None;
                    } else {
                        match work {
                            Ok(Ok(report)) => {
                                e.view.status = Status::Completed;
                                e.view.report = Some(report);
                            }
                            Ok(Err(e2)) => {
                                e.view.status = Status::Failed;
                                e.view.error_code = Some(match e2 {
                                    SimulationError::Invalid(_) => "invalid_scenario",
                                    SimulationError::GraphUnavailable => "graph_unavailable",
                                    SimulationError::Matrix => "matrix_failed",
                                    _ => "simulation_failed",
                                });
                            }
                            Err(_) => {
                                e.view.status = Status::Failed;
                                e.view.error_code = Some("worker_failed");
                            }
                        }
                    }
                }
            }
        });
        Ok((view, false))
    }
    pub(crate) fn list(&self, tenant: JobOwner) -> Result<Vec<RunView>, Error> {
        let jobs = self.jobs.lock().map_err(|_| Error::Unavailable)?;
        Ok(jobs
            .entries
            .iter()
            .rev()
            .filter(|e| e.tenant == tenant)
            .map(|e| e.view(false))
            .collect())
    }
    pub(crate) fn get(&self, tenant: JobOwner, id: Uuid) -> Result<RunView, Error> {
        let jobs = self.jobs.lock().map_err(|_| Error::Unavailable)?;
        Ok(jobs
            .entries
            .iter()
            .find(|e| e.tenant == tenant && e.view.run_id == id)
            .ok_or(Error::NotFound)?
            .view(true))
    }
    pub(crate) fn cancel(&self, tenant: JobOwner, id: Uuid) -> Result<RunView, Error> {
        let jobs = self.jobs.lock().map_err(|_| Error::Unavailable)?;
        let e = jobs
            .entries
            .iter()
            .find(|e| e.tenant == tenant && e.view.run_id == id)
            .ok_or(Error::NotFound)?;
        if e.view.status == Status::Running {
            e.control.cancel();
        }
        Ok(e.view(true))
    }
    pub(crate) async fn wait_idle(&self) {
        loop {
            let running = self
                .jobs
                .lock()
                .map(|jobs| {
                    jobs.entries
                        .iter()
                        .any(|entry| entry.view.status == Status::Running)
                })
                .unwrap_or(false);
            if !running {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    }

    pub(crate) fn shutdown(&self) {
        if let Ok(mut jobs) = self.jobs.lock() {
            jobs.stopping = true;
            for e in &jobs.entries {
                if e.view.status == Status::Running {
                    e.control.cancel();
                }
            }
        }
    }
}
pub(crate) fn routes() -> Router<App> {
    Router::new()
        .route("/v1/sandbox/runs", post(submit).get(list))
        .route("/v1/sandbox/runs/{id}", get(detail))
        .route("/v1/sandbox/runs/{id}/cancel", post(cancel))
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
fn access<'a>(
    app: &'a App,
    headers: &HeaderMap,
    write: bool,
) -> Result<(JobOwner, &'a Arc<Manager>), Error> {
    let p = app.authenticate(credentials(headers))?;
    if app.runtime_mode != RuntimeMode::Sandbox {
        return Err(DomainError::Forbidden.into());
    }
    if write {
        p.require_write()?;
    }
    Ok((
        JobOwner::Operator(p.tenant),
        app.simulation.as_ref().ok_or(Error::Unavailable)?,
    ))
}
fn path(v: Result<Path<Uuid>, PathRejection>) -> Result<Uuid, Error> {
    Ok(v.map_err(|_| Error::Invalid("invalid run ID"))?.0)
}
async fn submit(
    State(app): State<App>,
    headers: HeaderMap,
    body: Result<Json<Submit>, JsonRejection>,
) -> Result<Response, Error> {
    let (t, m) = access(&app, &headers, true)?;
    let Json(req) = match body {
        Ok(v) => v,
        Err(e) if e.status() == StatusCode::PAYLOAD_TOO_LARGE => return Err(Error::TooLarge),
        Err(_) => return Err(Error::Invalid("invalid sandbox JSON")),
    };
    let (view, replayed) =
        m.submit(t, req, app.traffic.as_ref().map(|(graph, _)| graph.clone()))?;
    // 202 indicates accepted computation, not successful business result.
    Ok((
        if replayed {
            StatusCode::OK
        } else {
            StatusCode::ACCEPTED
        },
        Json(view),
    )
        .into_response())
}
async fn list(State(app): State<App>, headers: HeaderMap) -> Result<Json<Vec<RunView>>, Error> {
    let (t, m) = access(&app, &headers, false)?;
    Ok(Json(m.list(t)?))
}
async fn detail(
    State(app): State<App>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Result<Json<RunView>, Error> {
    let (t, m) = access(&app, &headers, false)?;
    Ok(Json(m.get(t, path(id)?)?))
}
async fn cancel(
    State(app): State<App>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Result<Json<RunView>, Error> {
    let (t, m) = access(&app, &headers, true)?;
    Ok(Json(m.cancel(t, path(id)?)?))
}
