//! Operator and passenger projections of the same durable ETA decision.
//! Maps continues to own the actual road estimate.
use crate::{dispatch::Error, http::credentials, App};
use axum::{
    extract::{Path, Query, State},
    http::{header, HeaderMap},
    routing::get,
    Json, Router,
};
use spector_core::{contracts::TrafficValidity, DomainError, TenantId};
use spector_dispatch::*;
use spector_eta::{EstimateBasis, EtaError, RouteEtaRequest};
use spector_telemetry::{now_ms, Disposition, FRESH_MS};
use spector_trip::TripState;
use std::collections::VecDeque;
use tokio::sync::OwnedSemaphorePermit;
use uuid::Uuid;

#[derive(Clone, PartialEq, Eq)]
struct Key {
    tenant: TenantId,
    trip: Uuid,
    revision: i64,
    fix: Uuid,
    graph: String,
    traffic: Option<(i64, i64)>,
}
#[derive(Default)]
pub(crate) struct Cache(VecDeque<(Key, i64, LiveEstimate)>);
impl Cache {
    fn get(&mut self, key: &Key, now: i64) -> Option<LiveEstimate> {
        self.0.retain(|(_, until, _)| *until > now);
        self.0
            .iter()
            .find(|(k, _, _)| k == key)
            .map(|(_, _, v)| v.clone())
    }
    fn insert(&mut self, key: Key, until: i64, v: LiveEstimate) {
        self.0.retain(|(k, _, _)| k != &key);
        if self.0.len() >= 256 {
            self.0.pop_front();
        }
        self.0.push_back((key, until, v));
    }
}
pub(crate) fn routes() -> Router<App> {
    Router::new()
        .route("/v1/trips/{id}/eta", get(eta))
        .route("/v1/eta/calibration", get(calibration))
        .layer(axum::middleware::map_response(
            |mut r: axum::response::Response| async move {
                r.headers_mut().insert(
                    header::CACHE_CONTROL,
                    header::HeaderValue::from_static("private, no-store"),
                );
                r
            },
        ))
}
async fn eta(
    State(app): State<App>,
    h: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<Json<MobilityEtaView>, Error> {
    let p = app.authenticate(credentials(&h))?;
    let permit = app
        .permits
        .clone()
        .try_acquire_owned()
        .map_err(|_| DomainError::Unavailable)?;
    Ok(Json(app.mobility_eta(p.tenant, id, permit).await?))
}
async fn calibration(
    State(app): State<App>,
    h: HeaderMap,
    Query(q): Query<EtaReportQuery>,
) -> Result<Json<serde_json::Value>, Error> {
    let p = app.authenticate(credentials(&h))?;
    let _permit = app
        .permits
        .clone()
        .try_acquire_owned()
        .map_err(|_| DomainError::Unavailable)?;
    let report = app
        .dispatch
        .as_ref()
        .ok_or(DomainError::Unavailable)?
        .eta_report(p.tenant, q)
        .await?;
    Ok(Json(
        serde_json::json!({"runtime_mode":app.runtime_mode,"policy":ETA_DECISION_POLICY,"report":report}),
    ))
}
impl App {
    pub(crate) async fn mobility_eta(
        &self,
        tenant: TenantId,
        id: Uuid,
        permit: OwnedSemaphorePermit,
    ) -> Result<MobilityEtaView, Error> {
        let store = self.dispatch.as_ref().ok_or(DomainError::Unavailable)?;
        let state = store.eta_state(tenant, id).await?;
        let trip = state.trip.clone();
        let mut view = MobilityEtaView::new(state, now_ms());
        let (leg, target) = match trip.state {
            TripState::Assigned | TripState::Accepted => (LiveLeg::Pickup, trip.request.pickup),
            TripState::InProgress => (LiveLeg::Passenger, trip.request.dropoff),
            _ => return Ok(view),
        };
        let Some(p) = view
            .observation
            .as_ref()
            .and_then(|o| o.promise.as_ref())
            .cloned()
        else {
            return Ok(view);
        };
        let Some(a) = trip.assignment else {
            return Err(DispatchError::Internal.into());
        };
        let result = async {
            let engine = self
                .eta
                .as_ref()
                .ok_or(LiveStatus::GraphUnavailable)?
                .clone();
            let (graph, traffic) = self.traffic.as_ref().ok_or(LiveStatus::GraphUnavailable)?;
            if engine.graph_sha() != graph.sha() || p.route.graph_sha256.as_str() != graph.sha() {
                return Err(LiveStatus::GraphChanged);
            }
            let telemetry = self
                .telemetry
                .as_ref()
                .ok_or(LiveStatus::LocationUnavailable)?;
            let (generation, location) = tokio::try_join!(
                traffic.traffic_generation(tenant, graph.sha()),
                telemetry.latest(tenant, a.vehicle_id, now_ms())
            )
            .map_err(|_| LiveStatus::PlanningUnavailable)?;
            let loc = location.ok_or(LiveStatus::LocationUnavailable)?;
            let fix = loc.record.fix;
            let now = now_ms();
            if loc.record.disposition != Disposition::Published
                || !(0..=FRESH_MS).contains(&now.saturating_sub(fix.recorded_at_ms))
                || fix.accuracy_m > spector_eta::MAX_VEHICLE_ACCURACY_M
            {
                return Err(LiveStatus::LocationUnavailable);
            }
            let key = Key {
                tenant,
                trip: id,
                revision: trip.revision,
                fix: fix.sample_id,
                graph: graph.sha().to_owned(),
                traffic: generation
                    .as_ref()
                    .map(|g| (g.meta.as_of_ms, g.meta.expires_at_ms)),
            };
            if let Some(v) = self.eta_decision_cache.lock().await.get(&key, now) {
                return Ok(v);
            }
            let cpu = self
                .eta_permits
                .clone()
                .try_acquire_owned()
                .map_err(|_| LiveStatus::PlanningUnavailable)?;
            let req = RouteEtaRequest {
                graph_sha256: graph.sha().into(),
                origin: fix.coordinate,
                destination: target,
                avoid_tolls: p.avoid_tolls,
            };
            let result = tokio::time::timeout(
                self.timeout,
                tokio::task::spawn_blocking(move || {
                    let (_op, _cpu) = (permit, cpu);
                    engine.route(req, generation, now_ms())
                }),
            )
            .await
            .map_err(|_| LiveStatus::PlanningUnavailable)?
            .map_err(|_| LiveStatus::PlanningUnavailable)?
            .map_err(|e| match e {
                EtaError::NoRoute => LiveStatus::NoRoute,
                _ => LiveStatus::PlanningUnavailable,
            })?;
            let evidence = project_route_context(graph.sha(), &result.context)
                .map_err(|_| LiveStatus::PlanningUnavailable)?;
            let now = now_ms();
            let mut until =
                (evidence.evaluated_at_ms + LIVE_CACHE_MS).min(fix.recorded_at_ms + FRESH_MS);
            if evidence.traffic_status == TrafficValidity::Fresh {
                until = until.min(
                    evidence
                        .traffic_window
                        .as_ref()
                        .ok_or(LiveStatus::PlanningUnavailable)?
                        .expires_at_ms,
                );
            } else if evidence.traffic_status == TrafficValidity::NotYetValid {
                until = until.min(
                    evidence
                        .traffic_window
                        .as_ref()
                        .ok_or(LiveStatus::PlanningUnavailable)?
                        .as_of_ms,
                );
            }
            if until <= now {
                return Err(LiveStatus::PlanningUnavailable);
            }
            let v = LiveEstimate {
                leg,
                route: evidence,
                basis: result.leg.coverage.basis,
                driving_seconds: result.leg.driving_seconds,
                estimated_arrival_at_ms: result.leg.estimated_arrival_at_ms,
                fix_recorded_at_ms: fix.recorded_at_ms,
            };
            self.eta_decision_cache
                .lock()
                .await
                .insert(key, until, v.clone());
            Ok(v)
        }
        .await;
        let latest = store.eta_state(tenant, id).await?;
        if latest.trip.revision != trip.revision {
            let mut current = MobilityEtaView::new(latest, now_ms());
            current.assess(now_ms());
            return Ok(current);
        }
        match result {
            Ok(v) => {
                let now = now_ms();
                let valid = now < v.route.evaluated_at_ms + LIVE_CACHE_MS
                    && now < v.fix_recorded_at_ms + FRESH_MS
                    && !v.route.traffic_window.as_ref().is_some_and(|w| {
                        (v.route.traffic_status == TrafficValidity::Fresh && now >= w.expires_at_ms)
                            || (v.route.traffic_status == TrafficValidity::NotYetValid
                                && now >= w.as_of_ms)
                    });
                if valid {
                    view.live_status = LiveStatus::Estimated;
                    view.live = Some(v)
                } else {
                    view.live_status = LiveStatus::PlanningUnavailable;
                }
            }
            Err(s) => view.live_status = s,
        }
        view.assess(now_ms());
        Ok(view)
    }
}
/// Explicit allowlist: no route fingerprint, raw fix, driver/vehicle identity,
/// historical cohort, dispatch ID or operational advice is sent to passenger.
#[derive(serde::Serialize)]
pub(crate) struct PassengerEta {
    trip_id: Uuid,
    trip_revision: i64,
    state: TripState,
    queue_elapsed_ms: i64,
    live_status: LiveStatus,
    estimated_pickup_at_ms: Option<i64>,
    pickup_band_earliest_ms: Option<i64>,
    pickup_band_latest_ms: Option<i64>,
    passenger_road_ms: Option<i64>,
    live_leg: Option<LiveLeg>,
    live_basis: Option<EstimateBasis>,
    live_arrival_at_ms: Option<i64>,
    live_evaluated_at_ms: Option<i64>,
}
impl From<MobilityEtaView> for PassengerEta {
    fn from(v: MobilityEtaView) -> Self {
        let p = v.observation.as_ref().and_then(|o| o.promise.as_ref());
        let l = v.live.as_ref();
        Self {
            trip_id: v.trip_id,
            trip_revision: v.trip_revision,
            state: v.state,
            queue_elapsed_ms: v.queue_elapsed_ms,
            live_status: v.live_status,
            estimated_pickup_at_ms: p.map(|p| p.estimated_pickup_at_ms),
            pickup_band_earliest_ms: p.and_then(|p| p.pickup_band_earliest_ms),
            pickup_band_latest_ms: p.and_then(|p| p.pickup_band_latest_ms),
            passenger_road_ms: p.map(|p| p.passenger_road_ms),
            live_leg: l.map(|l| l.leg),
            live_basis: l.map(|l| l.basis),
            live_arrival_at_ms: l.map(|l| l.estimated_arrival_at_ms),
            live_evaluated_at_ms: l.map(|l| l.route.evaluated_at_ms),
        }
    }
}
