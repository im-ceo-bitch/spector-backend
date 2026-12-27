//! CORE-08.2: compare replacement offers against an ordinary dispatch batch.
//! Trusted in-process input only. Neither plans for commit nor DB writes escape.
//! A review is indivisible: its protection assumptions depend on the whole cohort.
use super::{
    minimum_pickup_assignment, rank, rank_checked, DispatchError, DispatchRequest, Plan,
    RankedCandidate, MAX_ASSIGNMENT_COLUMNS, MAX_BATCH_TRIPS, PLAN_TTL_MS,
};
use spector_core::{contracts::valid_utc_ms, RuntimeMode, TenantId};
use spector_eta::{EstimateBasis, PickupBatch, PickupBatchRequest, MAX_DISPATCH_ORIGINS};
use spector_fleet::{AvailabilityReason, AvailabilityView, CandidateInput, ChannelSource};
use spector_trip::{
    rescue::{assess, Advice, Alternative, Fix, HANDOVER_S, MIN_GAIN_S},
    Assignment, Trip, TripControl, TripState, MAX_ASSIGNMENT_ATTEMPTS,
};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

pub mod impact;
mod review;
mod snapshot;
pub use review::*;
#[cfg(test)]
mod oracle;
#[cfg(test)]
mod tests;

pub const POLICY: &str = "ride-rescue-batch-shadow-v1";
const MAX_SECONDS: u32 = 1800;

/// One immutable read (or one simulation tick), pinned by the trusted caller.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Stamp {
    pub tenant: TenantId,
    pub mode: RuntimeMode,
    pub graph: [u8; 32],
    pub snapshot_id: Uuid,
    pub at_ms: i64,
}

#[derive(Clone, Debug)]
pub struct Supply {
    pub stamp: Stamp,
    pub fleet: CandidateInput,
    pub availability: AvailabilityView,
}

/// Only an already accepted upfront SAR price. Never used to rank riders.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FareLock {
    pub quote_id: Uuid,
    pub total_halalas: i64,
}

#[derive(Debug, Clone)]
pub struct Pickup {
    pub fixes: Vec<Fix>,
    pub original: FareLock,
    /// The operator must attest unchanged terms. None means no review.
    pub transferable: Option<FareLock>,
}

/// Only ordinary digital demand; the adapter must exclude protected queues.
#[derive(Debug, Clone)]
pub struct RowInput {
    pub stamp: Stamp,
    pub trip: Trip,
    pub enqueued_at_ms: i64,
    pub control: TripControl,
    pub request: DispatchRequest,
    /// Complete journal of earlier offers including the incumbent, in order.
    pub offered_drivers: Vec<Uuid>,
    /// Some for Accepted, None for waiting Requested trips.
    pub pickup: Option<Pickup>,
}

/// Private fields keep quote order tied to the exact request that produced it.
#[derive(Debug, Clone)]
pub struct Row {
    stamp: Stamp,
    trip: Trip,
    enqueued_at_ms: i64,
    control: TripControl,
    request: DispatchRequest,
    sessions: Vec<Uuid>,
    route_request: PickupBatchRequest,
    routes: PickupBatch,
    /// Complete journal of earlier offers including the incumbent, in order.
    offered_drivers: Vec<Uuid>,
    /// Some for Accepted, None for waiting Requested trips.
    pickup: Option<Pickup>,
}

impl RowInput {
    /// Evaluate real paired road routes on the pinned graph with the operator's
    /// snap policy. Pass the complete pool for this cohort, before excluding
    /// prior drivers and before truncation. No detached ETA arrays are accepted.
    pub fn route(
        self,
        engine: &spector_eta::EtaEngine,
        supply: &[&Supply],
        traffic: Option<spector_traffic::SnapshotSlice>,
        guard: impl Fn(
            spector_telemetry::Coordinate,
            spector_telemetry::Coordinate,
            spector_telemetry::Coordinate,
        ) -> bool,
    ) -> Result<Row, DispatchError> {
        self.request.validate()?;
        self.trip.request.validate()?;
        if supply.len() > MAX_BATCH_TRIPS * MAX_DISPATCH_ORIGINS
            || supply.iter().any(|s| s.stamp != self.stamp)
            || self.offered_drivers.len() > MAX_ASSIGNMENT_ATTEMPTS as usize
            || self.stamp.tenant.as_uuid().is_nil()
            || !valid_utc_ms(self.stamp.at_ms)
            || self.request.expected_revision != self.trip.revision
            || self.request.graph_sha256 != engine.graph_sha()
        {
            return Err(DispatchError::Conflict);
        }
        let shortlist = snapshot::shortlist(
            &self.trip,
            &self.request,
            &self.offered_drivers,
            self.stamp.at_ms,
            supply.iter().copied(),
        )?;
        let origins = &shortlist.candidates;
        let route_request = PickupBatchRequest {
            graph_sha256: self.request.graph_sha256.clone(),
            pickup: self.trip.request.pickup,
            destination: self.trip.request.dropoff,
            origins: origins.iter().map(|s| s.coordinate).collect(),
            avoid_tolls: self.request.avoid_tolls,
        };
        let routes = engine.pickup_batch_with_snap_guard(
            route_request.clone(),
            traffic,
            self.stamp.at_ms,
            guard,
        )?;
        Ok(Row {
            stamp: self.stamp,
            trip: self.trip,
            control: self.control,
            request: self.request,
            enqueued_at_ms: self.enqueued_at_ms,
            pickup: self.pickup,
            offered_drivers: self.offered_drivers,
            sessions: origins.iter().map(|s| s.session_id).collect(),
            route_request,
            routes,
        })
    }
}

#[derive(Debug, Clone)]
pub struct Snapshot {
    pub stamp: Stamp,
    pub supply: Vec<Supply>,
    pub rows: Vec<Row>,
    /// False if ordinary demand or shortlist evidence is missing/truncated.
    pub complete: bool,
}

#[derive(Debug)]
struct Allocation {
    baseline: Vec<Option<usize>>,
    protected: Vec<Option<usize>>,
    replacements: Vec<Option<usize>>,
}

/// First solve the original waiting cohort. For the joint optimization,
/// freeze its served identities and per-row ceilings. A rescue has a private
/// 'keep incumbent' column: feasibility is guaranteed even with no free cars.
/// All protected edges cost zero, so the shared solver maximizes total gain.
fn allocate(
    waiting: &[Vec<Option<u32>>],
    gains: &[Vec<Option<u32>>],
) -> Result<Allocation, DispatchError> {
    let cols = waiting.first().or(gains.first()).map_or(0, Vec::len);
    if waiting.len() + gains.len() > MAX_BATCH_TRIPS
        || cols > MAX_ASSIGNMENT_COLUMNS - gains.len()
        || waiting.iter().chain(gains).any(|row| row.len() != cols)
        || gains
            .iter()
            .flatten()
            .flatten()
            .any(|g| !(MIN_GAIN_S..=MAX_SECONDS).contains(g))
    {
        return Err(DispatchError::Invalid(
            "invalid rescue dimensions or advantage",
        ));
    }
    // Match exactly the columns used in ordinary dispatch, including its
    // deterministic tie behavior. Rescue-only columns are invisible here.
    let columns: Vec<_> = (0..cols)
        .filter(|&j| waiting.iter().any(|r| r[j].is_some()))
        .collect();
    let compact: Vec<_> = waiting
        .iter()
        .map(|r| columns.iter().map(|&j| r[j]).collect())
        .collect();
    let baseline: Vec<_> = minimum_pickup_assignment(&compact)?
        .into_iter()
        .map(|col| col.map(|j| columns[j]))
        .collect();
    let mut joint = Vec::new();
    for (row, choice) in waiting.iter().zip(&baseline) {
        let cap = choice.and_then(|j| row[j]);
        let mut costs = vec![None; cols + gains.len()];
        if let Some(cap) = cap {
            for (j, edge) in row.iter().enumerate() {
                if edge.is_some_and(|eta| eta <= cap) {
                    costs[j] = Some(0)
                }
            }
        }
        joint.push(costs);
    }
    for (i, row) in gains.iter().enumerate() {
        let mut costs = vec![None; cols + gains.len()];
        for (j, gain) in row.iter().enumerate() {
            costs[j] = gain.map(|s| MAX_SECONDS - s)
        }
        costs[cols + i] = Some(MAX_SECONDS);
        joint.push(costs);
    }
    let mut protected = minimum_pickup_assignment(&joint)?;
    let assigned = protected.split_off(waiting.len());
    let mut replacements = Vec::with_capacity(gains.len());
    for (i, j) in assigned.into_iter().enumerate() {
        match j {
            Some(j) if j < cols => replacements.push(Some(j)),
            Some(j) if j == cols + i => replacements.push(None),
            _ => return Err(DispatchError::Internal),
        }
    }
    // Keep original ties whenever the winning rescue does not use them.
    if !baseline
        .iter()
        .flatten()
        .any(|j| replacements.contains(&Some(*j)))
    {
        protected.clone_from(&baseline);
    }
    for ((old, new), row) in baseline.iter().zip(&protected).zip(waiting) {
        let a = old.and_then(|j| row[j]);
        let b = new.and_then(|j| row[j]);
        if a.is_some() != b.is_some() || b > a {
            return Err(DispatchError::Internal);
        }
    }
    Ok(Allocation {
        baseline,
        protected,
        replacements,
    })
}
