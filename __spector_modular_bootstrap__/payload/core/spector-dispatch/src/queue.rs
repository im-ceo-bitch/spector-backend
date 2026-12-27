//! Durable queue contracts. Dispatcher and simulation share the existing
//! cardinality-first Hungarian optimizer; this layer is scheduling, not routing.
use super::*;
use spector_trip::TripState;

pub const QUEUE_POLICY: &str = "saudi-batch-pickup-v1";
pub const QUEUE_CAPABILITY: &str = "dispatch_queue_rest_v1";
pub const QUEUE_MAX_BATCH: u32 = 16;
pub const QUEUE_DEFAULT_BATCH: u32 = 8;
pub const QUEUE_LEASE_MS: i64 = 30_000;
pub const QUEUE_RETRY_MS: i64 = 3_000;
pub const QUEUE_MAX_PENDING: i64 = 10_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QueueRequest {
    pub queue_id: Uuid,
    pub expected_revision: i64,
    pub graph_sha256: String,
    /// Operator-defined partition (e.g. riyadh, jeddah). Not a geofence.
    pub region: String,
    #[serde(default = "super::radius")]
    pub radius_m: u32,
    #[serde(default = "super::limit")]
    pub candidate_limit: u32,
    #[serde(default = "super::pickup_limit")]
    pub max_pickup_seconds: u32,
    #[serde(default)]
    pub avoid_tolls: bool,
}
impl QueueRequest {
    pub fn validate(&self) -> Result<(), DispatchError> {
        self.dispatch(self.queue_id, self.expected_revision)
            .validate()?;
        if self.region.is_empty()
            || self.region.len() > 48
            || !self
                .region
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        {
            return Err(DispatchError::Invalid("invalid regional partition"));
        }
        Ok(())
    }
    pub fn dispatch(&self, attempt_id: Uuid, rev: i64) -> DispatchRequest {
        DispatchRequest {
            dispatch_id: attempt_id,
            expected_revision: rev,
            graph_sha256: self.graph_sha256.clone(),
            radius_m: self.radius_m,
            candidate_limit: self.candidate_limit,
            max_pickup_seconds: self.max_pickup_seconds,
            avoid_tolls: self.avoid_tolls,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QueueResult {
    Assigned,
    NoEligibleSupply,
    NoFeasibleRoute,
    PickupLimitExceeded,
    Contended,
    SupplyChanged,
    AirportPolicy,
    GraphUnavailable,
    PlanningUnavailable,
    TripChanged,
}
impl QueueResult {
    pub fn retry_delay_ms(&self, attempts: i64) -> i64 {
        match self {
            Self::Assigned | Self::TripChanged => 0,
            Self::AirportPolicy | Self::GraphUnavailable | Self::PlanningUnavailable => 15_000,
            _ => QUEUE_RETRY_MS * attempts.clamp(1, 5),
        }
    }
}
impl From<Disposition> for QueueResult {
    fn from(d: Disposition) -> Self {
        match d {
            Disposition::Ranked => Self::Contended,
            Disposition::NoEligibleSupply => Self::NoEligibleSupply,
            Disposition::NoFeasibleRoute => Self::NoFeasibleRoute,
            Disposition::PickupLimitExceeded => Self::PickupLimitExceeded,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QueueView {
    pub trip_id: Uuid,
    pub request: QueueRequest,
    pub enabled: bool,
    pub trip_state: TripState,
    pub trip_revision: i64,
    pub enqueued_at_ms: i64,
    pub next_at_ms: i64,
    pub attempt_count: i64,
    pub lease_until_ms: Option<i64>,
    pub last_result: Option<QueueResult>,
}
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QueueToggle {
    pub queue_id: Uuid,
    pub enabled: bool,
}
#[derive(Debug, Clone)]
pub struct WorkItem {
    pub request: QueueRequest,
    pub attempt_id: Uuid,
    pub trip: Trip,
    pub candidates: Option<CandidateResult>,
    pub blocked: Option<QueueResult>,
    pub prior_offer_exclusions: usize,
}
#[derive(Debug, Clone)]
pub struct WorkBatch {
    pub tenant: TenantId,
    pub batch_id: Uuid,
    pub evaluated_at_ms: i64,
    pub items: Vec<WorkItem>,
}

/// Metrics are explicitly planned, not committed, and compare the same
/// candidate generation. Oldest orders are presented to greedy baseline first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatchEvidence {
    pub policy: String,
    pub batch_id: Uuid,
    pub evaluated_at_ms: i64,
    pub planned_trips: usize,
    pub planned_matches: usize,
    pub planned_pickup_seconds: u64,
    pub greedy_matches: usize,
    pub greedy_pickup_seconds: u64,
}
pub fn evaluate_batch(
    batch_id: Uuid,
    plans: &[Plan],
) -> Result<(BatchPlan, BatchEvidence), DispatchError> {
    let best = match_batch_age_ordered(plans)?;
    let mut used = std::collections::BTreeSet::new();
    let mut greedy_matches = 0;
    let mut greedy_pickup_seconds = 0;
    for p in plans {
        if let Some(c) = p.ranked.iter().find(|c| !used.contains(&c.vehicle_id)) {
            used.insert(c.vehicle_id);
            greedy_matches += 1;
            greedy_pickup_seconds += c.quote.pickup_seconds;
        }
    }
    let evidence = BatchEvidence {
        policy: QUEUE_POLICY.into(),
        batch_id,
        evaluated_at_ms: plans.first().map_or(0, |p| p.evaluated_at_ms),
        planned_trips: plans.len(),
        planned_matches: best.matched.len(),
        planned_pickup_seconds: best.total_pickup_seconds,
        greedy_matches,
        greedy_pickup_seconds,
    };
    Ok((best, evidence))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QueueAttempt {
    pub sequence: i64,
    pub attempt_id: Uuid,
    pub batch_id: Uuid,
    pub trip_id: Uuid,
    pub trip_revision: i64,
    pub graph_sha256: String,
    pub policy: String,
    pub evaluated_at_ms: i64,
    pub committed_at_ms: i64,
    pub result: QueueResult,
    pub plan: Option<Plan>,
    pub selected_index: Option<usize>,
    pub prior_offer_exclusions: usize,
    pub batch: Option<BatchEvidence>,
}
#[derive(Debug, Clone)]
pub struct QueueCompletion {
    pub batch_id: Uuid,
    pub attempt_id: Uuid,
    pub trip_id: Uuid,
    pub expected_revision: i64,
    pub evaluated_at_ms: i64,
    pub result: QueueResult,
    pub plan: Option<Plan>,
    pub selected_index: Option<usize>,
    pub prior_offer_exclusions: usize,
    pub batch: Option<BatchEvidence>,
}
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QueueHistoryQuery {
    pub after_sequence: Option<i64>,
    #[serde(default = "history_limit")]
    pub limit: u32,
}
fn history_limit() -> u32 {
    50
}
#[derive(Debug, Clone, Serialize)]
pub struct QueueHistory {
    pub items: Vec<QueueAttempt>,
    pub next_after_sequence: Option<i64>,
    pub has_more: bool,
}
