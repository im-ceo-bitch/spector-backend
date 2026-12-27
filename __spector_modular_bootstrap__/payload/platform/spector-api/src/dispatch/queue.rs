//! HTTP enrollment and the actual native runtime batch scheduler. No client
//! provides a candidate, cost matrix, selected vehicle, clock or lease.
use super::*;
use axum::extract::{rejection::QueryRejection, Query};

pub(super) fn routes() -> Router<App> {
    Router::new()
        .route("/v1/trips/{id}/dispatch/queue", get(view).post(enroll))
        .route("/v1/trips/{id}/dispatch/queue/control", post(toggle))
        .route("/v1/trips/{id}/dispatch/queue/history", get(history))
}

fn parse<T>(value: Result<Json<T>, JsonRejection>) -> Result<T, Error> {
    match value {
        Ok(Json(v)) => Ok(v),
        Err(e) if e.status() == StatusCode::PAYLOAD_TOO_LARGE => Err(Error::TooLarge),
        Err(_) => Err(DomainError::Invalid("invalid dispatch queue JSON").into()),
    }
}
async fn enroll(
    State(app): State<App>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    value: Result<Json<QueueRequest>, JsonRejection>,
) -> Result<Json<QueueView>, Error> {
    let p = app.authenticate(credentials(&headers))?;
    p.require_write()?;
    let id = path(id)?;
    let request = parse(value)?;
    request.validate()?;
    let (graph, _) = app.traffic.as_ref().ok_or(DomainError::Unavailable)?;
    if request.graph_sha256 != graph.sha() || app.eta.is_none() {
        return Err(DispatchError::Invalid("graph_sha256 must identify active graph").into());
    }
    let _permit = permit(&app)?;
    let store = app.dispatch.as_ref().ok_or(DomainError::Unavailable)?;
    Ok(Json(
        tokio::time::timeout(app.timeout, store.queue_enroll(p.tenant, id, request))
            .await
            .map_err(|_| DomainError::Unavailable)??,
    ))
}
async fn view(
    State(app): State<App>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Result<Json<QueueView>, Error> {
    let p = app.authenticate(credentials(&headers))?;
    let id = path(id)?;
    let _permit = permit(&app)?;
    let store = app.dispatch.as_ref().ok_or(DomainError::Unavailable)?;
    Ok(Json(
        tokio::time::timeout(app.timeout, store.queue_view(p.tenant, id))
            .await
            .map_err(|_| DomainError::Unavailable)??,
    ))
}
async fn toggle(
    State(app): State<App>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    value: Result<Json<QueueToggle>, JsonRejection>,
) -> Result<Json<QueueView>, Error> {
    let p = app.authenticate(credentials(&headers))?;
    p.require_write()?;
    let id = path(id)?;
    let control = parse(value)?;
    if control.queue_id.is_nil() {
        return Err(DispatchError::Invalid("nil queue ID").into());
    }
    let _permit = permit(&app)?;
    let store = app.dispatch.as_ref().ok_or(DomainError::Unavailable)?;
    Ok(Json(
        tokio::time::timeout(app.timeout, store.queue_toggle(p.tenant, id, control))
            .await
            .map_err(|_| DomainError::Unavailable)??,
    ))
}
async fn history(
    State(app): State<App>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    q: Result<Query<QueueHistoryQuery>, QueryRejection>,
) -> Result<Json<QueueHistory>, Error> {
    let p = app.authenticate(credentials(&headers))?;
    let id = path(id)?;
    let _permit = permit(&app)?;
    let Query(q) = q.map_err(|_| DomainError::Invalid("invalid dispatch history query"))?;
    let store = app.dispatch.as_ref().ok_or(DomainError::Unavailable)?;
    Ok(Json(
        tokio::time::timeout(app.timeout, store.queue_history(p.tenant, id, q))
            .await
            .map_err(|_| DomainError::Unavailable)??,
    ))
}

fn completion(batch_id: Uuid, now: i64, job: &WorkItem, result: QueueResult) -> QueueCompletion {
    QueueCompletion {
        batch_id,
        attempt_id: job.attempt_id,
        trip_id: job.trip.request.id,
        expected_revision: job.trip.revision,
        evaluated_at_ms: now,
        result,
        plan: None,
        selected_index: None,
        prior_offer_exclusions: job.prior_offer_exclusions,
        batch: None,
    }
}

impl App {
    /// Single bounded scheduler window; invoke only from native trusted worker.
    /// If a caller times out/crashes, the uncompleted lease expires in PG.
    pub async fn dispatch_queue_tick(&self, limit: u32) -> Result<u32, DispatchError> {
        let store = self.dispatch.as_ref().ok_or(DispatchError::Unavailable)?;
        let Some(engine) = self.eta.as_ref().cloned() else {
            return Ok(0);
        };
        let Some((graph, traffic)) = self.traffic.as_ref() else {
            return Ok(0);
        };
        // Same operation/CPU limits used by immediate dispatch. If busy,
        // leave durable queue untouched until next tick; no unbounded work.
        let Ok(operation) = self.permits.clone().try_acquire_owned() else {
            return Ok(0);
        };
        let Ok(cpu) = self.eta_permits.clone().try_acquire_owned() else {
            return Ok(0);
        };
        let Some(work) = store.queue_claim(limit).await? else {
            return Ok(0);
        };
        let tenant = work.tenant;
        let batch_id = work.batch_id;
        let now = work.evaluated_at_ms;
        let valid_graph = work
            .items
            .iter()
            .all(|j| j.request.graph_sha256 == graph.sha())
            && engine.graph_sha() == graph.sha();
        let generation = if valid_graph {
            traffic
                .traffic_generation(tenant, graph.sha())
                .await
                .map_err(|_| DispatchError::Unavailable)
        } else {
            Err(DispatchError::Unavailable)
        };
        let completed = tokio::task::spawn_blocking(move || {
            let _cpu = cpu;
            let mut done = Vec::with_capacity(work.items.len());
            let mut plans = Vec::new();
            for job in work.items {
                if let Some(blocked) = job.blocked.clone() {
                    done.push(completion(batch_id, now, &job, blocked));
                    continue;
                }
                if !valid_graph {
                    done.push(completion(
                        batch_id,
                        now,
                        &job,
                        QueueResult::GraphUnavailable,
                    ));
                    continue;
                }
                let mut c = completion(batch_id, now, &job, QueueResult::PlanningUnavailable);
                if let (Ok(generation), Some(candidates)) = (&generation, job.candidates) {
                    let request = job.request.dispatch(job.attempt_id, job.trip.revision);
                    match spector_dispatch::plan(
                        &engine,
                        &job.trip,
                        request,
                        candidates,
                        generation.clone(),
                        now,
                    ) {
                        Ok(plan) => {
                            c.result = QueueResult::from(plan.disposition);
                            plans.push(plan);
                        }
                        Err(DispatchError::SupplyChanged) => c.result = QueueResult::SupplyChanged,
                        Err(_) => {}
                    }
                }
                done.push(c);
            }
            // Same pinned graph, traffic generation and database-clock supply
            // snapshot for all rows; no optimizer runs on inconsistent inputs.
            match evaluate_batch(batch_id, &plans) {
                Ok((matched, evidence)) => {
                    for p in plans {
                        if let Some(c) = done.iter_mut().find(|c| c.trip_id == p.trip_id) {
                            if let Some(m) = matched.matched.iter().find(|m| m.trip_id == p.trip_id)
                            {
                                c.result = QueueResult::Assigned;
                                c.selected_index = Some(m.candidate_index);
                            }
                            c.plan = Some(p);
                            c.batch = Some(evidence.clone());
                        }
                    }
                }
                Err(_) => {
                    for c in &mut done {
                        if plans.iter().any(|p| p.trip_id == c.trip_id) {
                            c.result = QueueResult::PlanningUnavailable;
                        }
                    }
                }
            }
            (done, operation)
        })
        .await
        .map_err(|_| DispatchError::Internal)?;
        let (done, _operation) = completed;
        let mut committed = 0;
        for c in done {
            let mut retry = c.clone();
            match store.queue_finish(tenant, c).await {
                Ok(_) => committed += 1,
                Err(DispatchError::Conflict | DispatchError::SupplyChanged) => {
                    // No greedy fallback to an unreserved candidate: another
                    // matched trip may own it. Replan at next bounded window.
                    retry.result = QueueResult::SupplyChanged;
                    retry.selected_index = None;
                    match store.queue_finish(tenant, retry).await {
                        Ok(_) => committed += 1,
                        Err(DispatchError::Conflict | DispatchError::SupplyChanged) => {}
                        Err(e) => {
                            tracing::warn!(error=%e,"dispatch queue completion retry deferred")
                        }
                    }
                }
                Err(e) => {
                    tracing::warn!(error=%e,"dispatch completion deferred until lease expiry")
                }
            }
        }
        Ok(committed)
    }
}
