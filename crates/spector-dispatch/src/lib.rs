//! Bounded, deterministic dispatch planning and durable dispatch contract.
//! The same pure ranking policy is usable in virtual-time simulation.
//! No customer/driver client may provide a route quote or reservation evidence.
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use spector_core::TenantId;
use spector_eta::{
    EtaEngine, EtaError, PickupBatch, PickupBatchRequest, PickupQuote, MAX_DISPATCH_ORIGINS,
};
use spector_fleet::{Candidate, CandidateQuery, CandidateResult, FleetError};
use spector_telemetry::{Coordinate, FRESH_MS};
use spector_traffic::{SnapshotSlice, SnapshotStatus};
use spector_trip::{Command, Trip, TripError, TripState};
use thiserror::Error;
use uuid::Uuid;

pub const POLICY: &str = "saudi-pickup-eta-v1";
pub const SCHEMA: u32 = 1;
pub const PLAN_TTL_MS: i64 = 10_000;
pub const MAX_CLAIM_ATTEMPTS: usize = 3;
#[derive(Debug, Error)]
pub enum DispatchError {
    #[error("{0}")]
    Invalid(&'static str),
    #[error("trip or dispatch attempt not found")]
    NotFound,
    #[error("trip revision/state or dispatch ID conflict")]
    Conflict,
    #[error("candidate changed or is already claimed; replan")]
    SupplyChanged,
    #[error("dispatch graph, computation budget or storage unavailable")]
    Unavailable,
    #[error("dispatch invariant violated")]
    Internal,
}
impl From<TripError> for DispatchError {
    fn from(e: TripError) -> Self {
        match e {
            TripError::NotFound => Self::NotFound,
            TripError::Conflict | TripError::IllegalTransition => Self::Conflict,
            TripError::SupplyUnavailable => Self::SupplyChanged,
            TripError::Invalid(s) => Self::Invalid(s),
            TripError::Unavailable => Self::Unavailable,
            TripError::Internal => Self::Internal,
        }
    }
}
impl From<FleetError> for DispatchError {
    fn from(e: FleetError) -> Self {
        match e {
            FleetError::Invalid(s) => Self::Invalid(s),
            FleetError::NotFound
            | FleetError::Conflict
            | FleetError::Inactive
            | FleetError::Disabled => Self::SupplyChanged,
            FleetError::Unavailable | FleetError::Budget => Self::Unavailable,
            FleetError::Internal => Self::Internal,
        }
    }
}
impl From<EtaError> for DispatchError {
    fn from(e: EtaError) -> Self {
        match e {
            EtaError::Invalid(s) => Self::Invalid(s),
            EtaError::NoRoute | EtaError::VehicleUnavailable | EtaError::Budget => {
                Self::Unavailable
            }
            EtaError::Internal => Self::Internal,
        }
    }
}
fn limit() -> u32 {
    8
}
fn radius() -> u32 {
    3000
}
fn pickup_limit() -> u32 {
    900
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DispatchRequest {
    pub dispatch_id: Uuid,
    pub expected_revision: i64,
    pub graph_sha256: String,
    #[serde(default = "radius")]
    pub radius_m: u32,
    #[serde(default = "limit")]
    pub candidate_limit: u32,
    #[serde(default = "pickup_limit")]
    pub max_pickup_seconds: u32,
    #[serde(default)]
    pub avoid_tolls: bool,
}
impl DispatchRequest {
    pub fn validate(&self) -> Result<(), DispatchError> {
        if self.dispatch_id.is_nil()
            || self.expected_revision < 1
            || self.graph_sha256.len() != 64
            || !self
                .graph_sha256
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            || !(1..=10_000).contains(&self.radius_m)
            || !(1..=MAX_DISPATCH_ORIGINS as u32).contains(&self.candidate_limit)
            || !(1..=1800).contains(&self.max_pickup_seconds)
        {
            return Err(DispatchError::Invalid(
                "invalid dispatch ID, revision, graph, radius, candidate or ETA limit",
            ));
        }
        Ok(())
    }
    pub fn query(&self, trip: &Trip) -> Result<CandidateQuery, DispatchError> {
        self.validate()?;
        if trip.state != TripState::Requested || trip.revision != self.expected_revision {
            return Err(DispatchError::Conflict);
        }
        let mut q = trip.request.eligibility_query(f64::from(self.radius_m));
        q.limit = self.candidate_limit;
        Ok(q.validate()?)
    }
}
/// Minimal snapshot of the trusted supply evidence. No live location history.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RankedCandidate {
    pub session_id: Uuid,
    pub session_revision: i64,
    pub fleet_id: Uuid,
    pub driver_id: Uuid,
    pub vehicle_id: Uuid,
    pub coordinate: Coordinate,
    pub fix_recorded_at_ms: i64,
    pub accuracy_m: f64,
    pub geodesic_distance_m: f64,
    pub quote: PickupQuote,
}
impl RankedCandidate {
    pub fn matches(&self, c: &Candidate) -> bool {
        self.session_id == c.session_id
            && self.session_revision == c.session_revision
            && self.fleet_id == c.fleet_id
            && self.driver_id == c.driver_id
            && self.vehicle_id == c.vehicle_id
            && self.fix_recorded_at_ms == c.fix_recorded_at_ms
            && self.coordinate == c.coordinate
            && self.accuracy_m == c.accuracy_m
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Disposition {
    Ranked,
    NoEligibleSupply,
    NoFeasibleRoute,
    PickupLimitExceeded,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    pub schema_version: u32,
    pub policy: String,
    pub trip_id: Uuid,
    pub request: DispatchRequest,
    pub evaluated_at_ms: i64,
    pub traffic_status: SnapshotStatus,
    pub traffic_as_of_ms: Option<i64>,
    pub considered: usize,
    pub unreachable: usize,
    pub above_pickup_limit: usize,
    pub disposition: Disposition,
    pub ranked: Vec<RankedCandidate>,
}
/// Ranking consumes only trusted internal fleet/ETA projections, not HTTP input.
/// No invented ETA: unknown routes and over-limit quotes are excluded.
pub fn rank(
    trip: &Trip,
    request: DispatchRequest,
    candidates: CandidateResult,
    batch: PickupBatch,
) -> Result<Plan, DispatchError> {
    request.query(trip)?;
    let now = batch.context.evaluated_at_ms;
    if batch.context.graph_sha256 != request.graph_sha256
        || now < candidates.evaluated_at_ms
        || now <= 0
        || now - candidates.evaluated_at_ms > PLAN_TTL_MS
        || candidates.candidates.len() != batch.quotes.len()
        || candidates.candidates.len() > request.candidate_limit as usize
    {
        return Err(DispatchError::Internal);
    }
    let considered = candidates.candidates.len();
    let mut ranked = Vec::new();
    let (mut unreachable, mut above_pickup_limit) = (0, 0);
    for (c, quote) in candidates.candidates.into_iter().zip(batch.quotes) {
        if c.fix_recorded_at_ms <= 0
            || !(0..=FRESH_MS).contains(&now.saturating_sub(c.fix_recorded_at_ms))
            || c.lease_until_ms <= now
        {
            return Err(DispatchError::SupplyChanged);
        }
        let Some(quote) = quote else {
            unreachable += 1;
            continue;
        };
        if quote.pickup_seconds > u64::from(request.max_pickup_seconds) {
            above_pickup_limit += 1;
            continue;
        }
        ranked.push(RankedCandidate {
            session_id: c.session_id,
            session_revision: c.session_revision,
            fleet_id: c.fleet_id,
            driver_id: c.driver_id,
            vehicle_id: c.vehicle_id,
            coordinate: c.coordinate,
            fix_recorded_at_ms: c.fix_recorded_at_ms,
            accuracy_m: c.accuracy_m,
            geodesic_distance_m: c.distance_m,
            quote,
        });
    }
    ranked.sort_by(|a, b| {
        a.quote
            .pickup_seconds
            .cmp(&b.quote.pickup_seconds)
            .then(
                a.quote
                    .pickup_distance_m
                    .total_cmp(&b.quote.pickup_distance_m),
            )
            .then(a.geodesic_distance_m.total_cmp(&b.geodesic_distance_m))
            .then(a.vehicle_id.cmp(&b.vehicle_id))
    });
    let disposition = if !ranked.is_empty() {
        Disposition::Ranked
    } else if considered == 0 {
        Disposition::NoEligibleSupply
    } else if above_pickup_limit > 0 {
        Disposition::PickupLimitExceeded
    } else {
        Disposition::NoFeasibleRoute
    };
    Ok(Plan {
        schema_version: SCHEMA,
        policy: POLICY.into(),
        trip_id: trip.request.id,
        request,
        evaluated_at_ms: now,
        traffic_status: batch.context.snapshot_status,
        traffic_as_of_ms: batch.context.traffic_snapshot.map(|s| s.as_of_ms),
        considered,
        unreachable,
        above_pickup_limit,
        disposition,
        ranked,
    })
}
pub fn plan(
    engine: &EtaEngine,
    trip: &Trip,
    request: DispatchRequest,
    candidates: CandidateResult,
    traffic: Option<SnapshotSlice>,
    now: i64,
) -> Result<Plan, DispatchError> {
    plan_with_snap_guard(
        engine,
        trip,
        request,
        candidates,
        traffic,
        now,
        |_, _, _| true,
    )
}
/// Existing dispatch planning with a trusted route endpoint guard.
pub fn plan_with_snap_guard(
    engine: &EtaEngine,
    trip: &Trip,
    request: DispatchRequest,
    candidates: CandidateResult,
    traffic: Option<SnapshotSlice>,
    now: i64,
    guard: impl Fn(Coordinate, Coordinate, Coordinate) -> bool,
) -> Result<Plan, DispatchError> {
    request.query(trip)?;
    let batch = engine.pickup_batch_with_snap_guard(
        PickupBatchRequest {
            graph_sha256: request.graph_sha256.clone(),
            origins: candidates.candidates.iter().map(|c| c.coordinate).collect(),
            pickup: trip.request.pickup,
            destination: trip.request.dropoff,
            avoid_tolls: request.avoid_tolls,
        },
        traffic,
        now,
        guard,
    )?;
    rank(trip, request, candidates, batch)
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Decision {
    pub plan: Plan,
    /// Zero-based index into plan.ranked, None for a recorded no-match outcome.
    pub selected_index: Option<usize>,
    pub trip: Trip,
    pub command: Option<Command>,
    pub committed_at_ms: i64,
}
#[derive(Debug, Clone, Serialize)]
pub struct Outcome {
    pub decision: Decision,
    pub replayed: bool,
}
#[async_trait]
pub trait DispatchStore: Send + Sync + 'static {
    async fn dispatch_lookup(
        &self,
        tenant: TenantId,
        trip_id: Uuid,
        dispatch_id: Uuid,
    ) -> Result<Option<Decision>, DispatchError>;
    /// Atomic claim and decision persistence. Only a trusted in-process planner
    /// may issue a Plan. A failed candidate transaction never commits a decision.
    async fn dispatch_commit(
        &self,
        tenant: TenantId,
        plan: &Plan,
        selected_index: Option<usize>,
    ) -> Result<Outcome, DispatchError>;
    async fn dispatch_ready(&self) -> Result<(), DispatchError>;
}

/// Pure multi-trip matching for later simulation and operator planning. Uses
/// the already locked Pathfinding crate's Hungarian solver, not a new solver.
/// No batch assignment is committed: live writes always revalidate evidence.
pub const MAX_BATCH_TRIPS: usize = 32;
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatchMatch {
    pub trip_id: Uuid,
    pub vehicle_id: Uuid,
    pub candidate_index: usize,
    pub pickup_seconds: u64,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatchPlan {
    pub matched: Vec<BatchMatch>,
    pub unmatched_trip_ids: Vec<Uuid>,
    pub total_pickup_seconds: u64,
}
pub fn match_batch(plans: &[Plan]) -> Result<BatchPlan, DispatchError> {
    use std::collections::{BTreeMap, BTreeSet};
    if plans.len() > MAX_BATCH_TRIPS {
        return Err(DispatchError::Invalid("batch trip limit exceeded"));
    }
    if plans.is_empty() {
        return Ok(BatchPlan {
            matched: vec![],
            unmatched_trip_ids: vec![],
            total_pickup_seconds: 0,
        });
    }
    let first = &plans[0];
    let mut ordered: Vec<&Plan> = plans.iter().collect();
    ordered.sort_by_key(|p| p.trip_id);
    let mut trips = BTreeSet::new();
    let mut drivers = BTreeMap::new();
    let mut vehicles = BTreeMap::<Uuid, &RankedCandidate>::new();
    let mut indexes = Vec::with_capacity(plans.len());
    for p in &ordered {
        p.request.validate()?;
        if p.trip_id.is_nil()
            || !trips.insert(p.trip_id)
            || p.evaluated_at_ms != first.evaluated_at_ms
            || p.request.graph_sha256 != first.request.graph_sha256
            || p.traffic_status != first.traffic_status
            || p.traffic_as_of_ms != first.traffic_as_of_ms
            || p.policy != POLICY
            || p.ranked.len() > p.request.candidate_limit as usize
        {
            return Err(DispatchError::Invalid(
                "inconsistent batch generation or duplicate trip",
            ));
        }
        let mut row = BTreeMap::new();
        for (index, c) in p.ranked.iter().enumerate() {
            if c.quote.pickup_seconds > u64::from(p.request.max_pickup_seconds)
                || c.vehicle_id.is_nil()
                || c.driver_id.is_nil()
                || row.insert(c.vehicle_id, index).is_some()
            {
                return Err(DispatchError::Invalid("invalid or duplicate candidate"));
            }
            if let Some(previous) = drivers.insert(c.driver_id, c.vehicle_id) {
                if previous != c.vehicle_id {
                    return Err(DispatchError::Invalid(
                        "driver has conflicting vehicle identity",
                    ));
                }
            }
            if let Some(previous) = vehicles.insert(c.vehicle_id, c) {
                if previous.driver_id != c.driver_id
                    || previous.session_id != c.session_id
                    || previous.session_revision != c.session_revision
                    || previous.fix_recorded_at_ms != c.fix_recorded_at_ms
                    || previous.coordinate != c.coordinate
                    || previous.fleet_id != c.fleet_id
                    || previous.accuracy_m != c.accuracy_m
                {
                    return Err(DispatchError::Invalid(
                        "vehicle has conflicting supply snapshot",
                    ));
                }
            }
        }
        indexes.push(row);
    }
    let vehicle_ids: Vec<_> = vehicles.keys().copied().collect();
    let costs: Vec<Vec<Option<u32>>> = indexes
        .iter()
        .enumerate()
        .map(|(i, row)| {
            vehicle_ids
                .iter()
                .map(|id| {
                    row.get(id)
                        .map(|k| ordered[i].ranked[*k].quote.pickup_seconds as u32)
                })
                .collect()
        })
        .collect();
    let assignment = minimum_pickup_assignment(&costs)?;
    let mut result = BatchPlan {
        matched: vec![],
        unmatched_trip_ids: vec![],
        total_pickup_seconds: 0,
    };
    for (i, assigned) in assignment.into_iter().enumerate() {
        let p = ordered[i];
        let Some(j) = assigned else {
            result.unmatched_trip_ids.push(p.trip_id);
            continue;
        };
        let k = *indexes[i]
            .get(&vehicle_ids[j])
            .ok_or(DispatchError::Internal)?;
        let seconds = p.ranked[k].quote.pickup_seconds;
        result.total_pickup_seconds += seconds;
        result.matched.push(BatchMatch {
            trip_id: p.trip_id,
            vehicle_id: vehicle_ids[j],
            candidate_index: k,
            pickup_seconds: seconds,
        });
    }
    Ok(result)
}

// Shared bounded assignment primitive used by live dispatch and offline sandbox.
// Rows/columns are stable caller-owned order; None is an impossible edge.
// Each real column is exclusive. Maximize cardinality, then minimize ETA.
pub const MAX_ASSIGNMENT_COLUMNS: usize = 512;
pub fn minimum_pickup_assignment(
    costs: &[Vec<Option<u32>>],
) -> Result<Vec<Option<usize>>, DispatchError> {
    use pathfinding::{kuhn_munkres::kuhn_munkres_min, matrix::Matrix};
    if costs.is_empty() {
        return Ok(vec![]);
    }
    let rows = costs.len();
    let cols = costs[0].len();
    if rows > MAX_BATCH_TRIPS
        || cols > MAX_ASSIGNMENT_COLUMNS
        || costs
            .iter()
            .any(|r| r.len() != cols || r.iter().flatten().any(|&s| s > 1800))
    {
        return Err(DispatchError::Invalid("assignment matrix exceeds bounds"));
    }
    if cols == 0 {
        return Ok(vec![None; rows]);
    }
    // One lost match costs more than the entire feasible ETA sum.
    let unmatched_penalty = 1800_i64 * rows as i64 + 1;
    let blocked_penalty = unmatched_penalty * (rows as i64 + 1);
    let matrix = Matrix::from_fn(rows, cols + rows, |(i, j)| {
        if j >= cols {
            unmatched_penalty
        } else {
            costs[i][j].map_or(blocked_penalty, i64::from)
        }
    });
    let (_, assignment) = kuhn_munkres_min(&matrix);
    assignment
        .into_iter()
        .enumerate()
        .map(|(i, j)| {
            if j >= cols {
                Ok(None)
            } else if costs[i][j].is_some() {
                Ok(Some(j))
            } else {
                Err(DispatchError::Internal)
            }
        })
        .collect()
}
