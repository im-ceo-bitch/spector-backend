//! Mobility decisions consume Maps' existing road ETA. No routing or traffic
//! estimation is implemented here; calibration uses observed lifecycle delays.
use super::*;
use spector_trip::TripState;
use std::collections::BTreeMap;

pub const ETA_DECISION_CAPABILITY: &str = "mobility_eta_decisions_v1";
pub const ETA_DECISION_POLICY: &str = "saudi-operational-eta-v1";
pub const CALIBRATION_MIN: usize = 20;
pub const CALIBRATION_MAX: usize = 128;
pub const CALIBRATION_HISTORY_MS: i64 = 28 * 86_400_000;
pub const CALIBRATION_MAX_ALLOWANCE_MS: i64 = 300_000;
pub const REPORT_MAX_ROWS: usize = 5000;
pub const REPORT_MIN_COHORT: usize = 5;
pub const LIVE_CACHE_MS: i64 = 5_000;
pub const REVIEW_GRACE_MS: i64 = 120_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssignmentSource {
    Manual,
    Direct,
    Queue,
    Airport,
}
impl AssignmentSource {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Direct => "direct",
            Self::Queue => "queue",
            Self::Airport => "airport",
        }
    }
    pub fn parse(s: &str) -> Result<Self, DispatchError> {
        match s {
            "manual" => Ok(Self::Manual),
            "direct" => Ok(Self::Direct),
            "queue" => Ok(Self::Queue),
            "airport" => Ok(Self::Airport),
            _ => Err(DispatchError::Internal),
        }
    }
}
/// 0.05-degree privacy-reduced pickup cell, not a verified district boundary.
/// Slot is Saudi civil time (four hours; Friday/Saturday weekend).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Cohort {
    pub lat_cell: i32,
    pub lon_cell: i32,
    pub saudi_slot: u8,
    pub weekend: bool,
}
impl Cohort {
    pub fn validate(self) -> Result<Self, DispatchError> {
        if !(-1800..=1800).contains(&self.lat_cell)
            || !(-3600..=3600).contains(&self.lon_cell)
            || self.saudi_slot >= 6
        {
            return Err(DispatchError::Internal);
        }
        Ok(self)
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Calibration {
    pub samples: usize,
    pub history_cutoff_ms: i64,
    pub allowance_ms: i64,
    /// Historical absolute residual P90 around allowance; empirical band,
    /// not a guaranteed 90% interval or a traffic confidence probability.
    pub residual_p90_ms: Option<i64>,
}
fn percentile(sorted: &[i64], pct: usize) -> Option<i64> {
    if sorted.is_empty() {
        None
    } else {
        Some(sorted[(sorted.len() * pct).div_ceil(100).saturating_sub(1)])
    }
}
pub fn calibrate(mut residuals: Vec<i64>, cutoff: i64) -> Result<Calibration, DispatchError> {
    if residuals.len() > CALIBRATION_MAX
        || cutoff <= 0
        || residuals.iter().any(|x| x.unsigned_abs() > 86_400_000)
    {
        return Err(DispatchError::Internal);
    }
    let samples = residuals.len();
    if samples < CALIBRATION_MIN {
        return Ok(Calibration {
            samples,
            history_cutoff_ms: cutoff,
            allowance_ms: 0,
            residual_p90_ms: None,
        });
    }
    residuals.sort_unstable();
    let allowance_ms = percentile(&residuals, 50)
        .ok_or(DispatchError::Internal)?
        .clamp(0, CALIBRATION_MAX_ALLOWANCE_MS);
    for x in &mut residuals {
        *x = (*x - allowance_ms).abs();
    }
    residuals.sort_unstable();
    Ok(Calibration {
        samples,
        history_cutoff_ms: cutoff,
        allowance_ms,
        residual_p90_ms: percentile(&residuals, 90),
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PickupPromise {
    pub policy: String,
    pub assignment_revision: i64,
    pub assigned_at_ms: i64,
    pub dispatch_id: Uuid,
    pub source: AssignmentSource,
    pub route: RouteEvaluation,
    pub pickup_basis: EstimateBasis,
    pub passenger_basis: EstimateBasis,
    pub avoid_tolls: bool,
    pub pickup_road_ms: i64,
    pub passenger_road_ms: i64,
    pub calibration: Calibration,
    pub pickup_estimate_ms: i64,
    pub estimated_pickup_at_ms: i64,
    pub pickup_band_earliest_ms: Option<i64>,
    pub pickup_band_latest_ms: Option<i64>,
}
pub fn promise(
    plan: &Plan,
    index: usize,
    trip: &Trip,
    source: AssignmentSource,
    calibration: Calibration,
) -> Result<PickupPromise, DispatchError> {
    let assigned = trip.assignment.ok_or(DispatchError::Internal)?;
    if trip.state != TripState::Assigned
        || trip.request.id != plan.trip_id
        || trip.revision != plan.request.expected_revision + 1
        || source == AssignmentSource::Manual
        || calibration.history_cutoff_ms != plan.evaluated_at_ms
    {
        return Err(DispatchError::Internal);
    }
    let route = plan.validate_eta_commit(trip.updated_at_ms)?.clone();
    let c = plan.ranked.get(index).ok_or(DispatchError::Internal)?;
    if c.session_id != assigned.session_id || c.vehicle_id != assigned.vehicle_id {
        return Err(DispatchError::Internal);
    }
    let secs = |v: u64| {
        i64::try_from(v)
            .ok()
            .and_then(|v| v.checked_mul(1000))
            .filter(|v| *v <= 86_400_000)
            .ok_or(DispatchError::Internal)
    };
    let pickup_road_ms = secs(c.quote.pickup_seconds)?;
    let passenger_road_ms = secs(c.quote.passenger_seconds)?;
    let pickup_estimate_ms = pickup_road_ms + calibration.allowance_ms;
    let estimated_pickup_at_ms = trip
        .updated_at_ms
        .checked_add(pickup_estimate_ms)
        .ok_or(DispatchError::Internal)?;
    Ok(PickupPromise {
        policy: ETA_DECISION_POLICY.into(),
        assignment_revision: trip.revision,
        assigned_at_ms: trip.updated_at_ms,
        dispatch_id: plan.request.dispatch_id,
        source,
        route,
        pickup_basis: c.quote.pickup_basis,
        passenger_basis: c.quote.passenger_basis,
        avoid_tolls: plan.request.avoid_tolls,
        pickup_road_ms,
        passenger_road_ms,
        pickup_estimate_ms,
        estimated_pickup_at_ms,
        pickup_band_earliest_ms: calibration
            .residual_p90_ms
            .map(|p| trip.updated_at_ms + (pickup_estimate_ms - p).max(0)),
        pickup_band_latest_ms: calibration
            .residual_p90_ms
            .map(|p| estimated_pickup_at_ms + p),
        calibration,
    })
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EtaObservation {
    pub assignment_revision: i64,
    pub source: AssignmentSource,
    pub cohort: Cohort,
    pub requested_at_ms: i64,
    pub assigned_at_ms: i64,
    pub accepted_at_ms: Option<i64>,
    pub arrived_at_ms: Option<i64>,
    pub started_at_ms: Option<i64>,
    pub completed_at_ms: Option<i64>,
    pub closed_at_ms: Option<i64>,
    pub close_state: Option<String>,
    pub airport_driver_queue_ms: Option<i64>,
    pub promise: Option<PickupPromise>,
}
#[derive(Debug, Clone, Serialize)]
pub struct EtaState {
    pub trip: Trip,
    pub current: Option<EtaObservation>,
}
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EtaReportQuery {
    pub from_ms: i64,
    pub to_ms: i64,
}
impl EtaReportQuery {
    pub fn validate(self) -> Result<Self, DispatchError> {
        if self.from_ms <= 0
            || self.to_ms <= self.from_ms
            || self.to_ms - self.from_ms > 31 * 86_400_000
        {
            return Err(DispatchError::Invalid(
                "ETA report requires positive range of at most 31 days",
            ));
        }
        Ok(self)
    }
}
#[derive(Debug, Clone, Default, Serialize)]
pub struct ErrorMetrics {
    pub samples: usize,
    pub mae_seconds: Option<f64>,
    pub p90_absolute_error_seconds: Option<f64>,
}
fn error_metrics(mut errors: Vec<i64>) -> ErrorMetrics {
    if errors.is_empty() {
        return ErrorMetrics::default();
    }
    errors.sort_unstable();
    ErrorMetrics {
        samples: errors.len(),
        mae_seconds: Some(
            errors.iter().map(|x| *x as f64 / 1000.).sum::<f64>() / errors.len() as f64,
        ),
        p90_absolute_error_seconds: percentile(&errors, 90).map(|x| x as f64 / 1000.),
    }
}
#[derive(Debug, Clone, Default, Serialize)]
pub struct EtaMetrics {
    pub assignments: usize,
    pub predicted: usize,
    pub arrivals: usize,
    pub completed: usize,
    pub prediction_coverage: Option<f64>,
    pub pickup_road_error: ErrorMetrics,
    pub pickup_operational_error: ErrorMetrics,
    pub passenger_road_error: ErrorMetrics,
    pub empirical_band_samples: usize,
    pub empirical_band_coverage: Option<f64>,
    pub mean_queue_to_assignment_seconds: Option<f64>,
    pub mean_driver_acceptance_seconds: Option<f64>,
    pub mean_arrival_to_boarding_seconds: Option<f64>,
    pub mean_airport_driver_queue_seconds: Option<f64>,
}
fn average(xs: &[i64]) -> Option<f64> {
    (!xs.is_empty()).then(|| xs.iter().map(|x| *x as f64 / 1000.).sum::<f64>() / xs.len() as f64)
}
fn duration(end: Option<i64>, start: i64) -> Option<i64> {
    end.and_then(|e| e.checked_sub(start)).filter(|v| *v >= 0)
}
pub fn metrics(rows: &[EtaObservation]) -> EtaMetrics {
    let (
        mut pickup_road,
        mut pickup_operational,
        mut passenger,
        mut queue,
        mut acceptance,
        mut boarding,
        mut airport,
    ) = (vec![], vec![], vec![], vec![], vec![], vec![], vec![]);
    let (mut predicted, mut arrivals, mut completed, mut band_samples, mut band_covered) =
        (0, 0, 0, 0, 0);
    for r in rows {
        if let Some(v) = duration(Some(r.assigned_at_ms), r.requested_at_ms) {
            queue.push(v)
        }
        if let Some(v) = duration(r.accepted_at_ms, r.assigned_at_ms) {
            acceptance.push(v)
        }
        if let Some(arrived) = r.arrived_at_ms {
            arrivals += 1;
            if let Some(v) = duration(r.started_at_ms, arrived) {
                boarding.push(v)
            }
        }
        if let Some(v) = r.airport_driver_queue_ms {
            airport.push(v)
        }
        if r.completed_at_ms.is_some() {
            completed += 1;
        }
        let Some(p) = &r.promise else { continue };
        predicted += 1;
        if let Some(actual) = duration(r.arrived_at_ms, r.assigned_at_ms) {
            pickup_road.push(actual.abs_diff(p.pickup_road_ms) as i64);
            pickup_operational.push(actual.abs_diff(p.pickup_estimate_ms) as i64);
            if let (Some(low), Some(high), Some(at)) = (
                p.pickup_band_earliest_ms,
                p.pickup_band_latest_ms,
                r.arrived_at_ms,
            ) {
                band_samples += 1;
                if (low..=high).contains(&at) {
                    band_covered += 1;
                }
            }
        }
        if let Some(start) = r.started_at_ms {
            if let Some(actual) = duration(r.completed_at_ms, start) {
                passenger.push(actual.abs_diff(p.passenger_road_ms) as i64);
            }
        }
    }
    EtaMetrics {
        assignments: rows.len(),
        predicted,
        arrivals,
        completed,
        prediction_coverage: (!rows.is_empty()).then(|| predicted as f64 / rows.len() as f64),
        pickup_road_error: error_metrics(pickup_road),
        pickup_operational_error: error_metrics(pickup_operational),
        passenger_road_error: error_metrics(passenger),
        empirical_band_samples: band_samples,
        empirical_band_coverage: (band_samples > 0)
            .then(|| band_covered as f64 / band_samples as f64),
        mean_queue_to_assignment_seconds: average(&queue),
        mean_driver_acceptance_seconds: average(&acceptance),
        mean_arrival_to_boarding_seconds: average(&boarding),
        mean_airport_driver_queue_seconds: average(&airport),
    }
}
#[derive(Debug, Clone, Serialize)]
pub struct CohortReport {
    pub cohort: Cohort,
    pub source: AssignmentSource,
    pub graph_sha256: Option<String>,
    pub eta_policy: Option<String>,
    pub eta_schema: Option<u32>,
    pub metrics: EtaMetrics,
}
#[derive(Debug, Clone, Serialize)]
pub struct EtaReport {
    pub from_ms: i64,
    pub to_ms: i64,
    pub truncated: bool,
    pub total: EtaMetrics,
    pub suppressed_cohorts: usize,
    pub cohorts: Vec<CohortReport>,
}
pub fn report(query: EtaReportQuery, rows: Vec<EtaObservation>, truncated: bool) -> EtaReport {
    let total = metrics(&rows);
    let mut groups: BTreeMap<_, Vec<EtaObservation>> = BTreeMap::new();
    for r in rows {
        let graph = r
            .promise
            .as_ref()
            .map(|p| p.route.graph_sha256.as_str().to_owned());
        let policy = r.promise.as_ref().map(|p| p.route.policy.id.clone());
        let schema = r.promise.as_ref().map(|p| p.route.policy.schema_version);
        groups
            .entry((r.cohort, r.source, graph, policy, schema))
            .or_default()
            .push(r);
    }
    let mut suppressed = 0;
    let mut cohorts = vec![];
    for ((cohort, source, graph_sha256, eta_policy, eta_schema), rows) in groups {
        if rows.len() < REPORT_MIN_COHORT {
            suppressed += 1;
            continue;
        }
        cohorts.push(CohortReport {
            cohort,
            source,
            graph_sha256,
            eta_policy,
            eta_schema,
            metrics: metrics(&rows),
        });
    }
    EtaReport {
        from_ms: query.from_ms,
        to_ms: query.to_ms,
        truncated,
        total,
        suppressed_cohorts: suppressed,
        cohorts,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveStatus {
    WaitingForAssignment,
    Historical,
    AtPickup,
    Unpinned,
    GraphUnavailable,
    GraphChanged,
    LocationUnavailable,
    NoRoute,
    PlanningUnavailable,
    Estimated,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveLeg {
    Pickup,
    Passenger,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EtaAdvice {
    None,
    ReviewPickupDelay,
    ReviewPickupRoute,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LiveEstimate {
    pub leg: LiveLeg,
    pub route: RouteEvaluation,
    pub basis: EstimateBasis,
    pub driving_seconds: u64,
    pub estimated_arrival_at_ms: i64,
    pub fix_recorded_at_ms: i64,
}
#[derive(Debug, Clone, Serialize)]
pub struct MobilityEtaView {
    pub trip_id: Uuid,
    pub trip_revision: i64,
    pub state: TripState,
    pub queue_elapsed_ms: i64,
    pub observation: Option<EtaObservation>,
    pub live_status: LiveStatus,
    pub live: Option<LiveEstimate>,
    pub advice: EtaAdvice,
}
impl MobilityEtaView {
    pub fn new(state: EtaState, now: i64) -> Self {
        let t = state.trip;
        let mut live_status = LiveStatus::Unpinned;
        if t.state == TripState::Requested {
            live_status = LiveStatus::WaitingForAssignment
        } else if t.state.terminal() {
            live_status = LiveStatus::Historical
        } else if t.state == TripState::Arrived {
            live_status = LiveStatus::AtPickup
        }
        let queue_end = state.current.as_ref().map_or(
            if t.state == TripState::Requested {
                now
            } else {
                t.updated_at_ms
            },
            |o| o.assigned_at_ms,
        );
        Self {
            trip_id: t.request.id,
            trip_revision: t.revision,
            state: t.state,
            queue_elapsed_ms: queue_end.saturating_sub(t.created_at_ms).max(0),
            observation: state.current,
            live_status,
            live: None,
            advice: EtaAdvice::None,
        }
    }
    pub fn assess(&mut self, now: i64) {
        self.advice = EtaAdvice::None;
        if !matches!(self.state, TripState::Assigned | TripState::Accepted) {
            return;
        }
        let Some(p) = self.observation.as_ref().and_then(|o| o.promise.as_ref()) else {
            return;
        };
        if self.live_status == LiveStatus::NoRoute {
            self.advice = EtaAdvice::ReviewPickupRoute;
        } else if now > p.estimated_pickup_at_ms.saturating_add(REVIEW_GRACE_MS)
            || self.live.as_ref().is_some_and(|l| {
                l.leg == LiveLeg::Pickup
                    && l.estimated_arrival_at_ms
                        > p.estimated_pickup_at_ms.saturating_add(REVIEW_GRACE_MS)
            })
        {
            self.advice = EtaAdvice::ReviewPickupDelay;
        }
    }
}
