use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use spector_core::RuntimeMode;
use spector_dispatch::MAX_BATCH_TRIPS;
use spector_pricing::{FareKind, PolicySource, Tariff, MAX_METERS, MAX_SECONDS};
use spector_road_graph::{model::Coordinate, RoadGraph};
use spector_route_matrix::{MatrixEngine, MatrixRequest, TargetCell};
use std::collections::BTreeSet;
use thiserror::Error;

pub const SCHEMA: u32 = 1;
pub const MAX_REQUESTS: u64 = 1_000_000;
pub const MAX_FLEET: u32 = 100_000;
pub const MAX_ZONES: usize = 16;
pub const MAX_PHASES: usize = 24;
pub const MAX_DURATION: u32 = 7 * 24 * 3600;
pub const MAX_SCENARIO_BYTES: usize = 128 * 1024;

#[derive(Debug, Error)]
pub enum SimulationError {
    #[error("invalid scenario: {0}")]
    Invalid(&'static str),
    #[error("pinned Saudi road graph is unavailable")]
    GraphUnavailable,
    #[error("route matrix failed or exceeded its budget")]
    Matrix,
    #[error("simulation cancelled")]
    Cancelled,
    #[error("simulation invariant violated")]
    Internal,
}
pub(crate) fn hex(bytes: impl AsRef<[u8]>) -> String {
    bytes.as_ref().iter().map(|b| format!("{b:02x}")).collect()
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Leg {
    pub meters: u32,
    pub seconds: u32,
}
impl Leg {
    fn valid(self) -> bool {
        self.meters > 0
            && u64::from(self.meters) <= MAX_METERS
            && self.seconds > 0
            && u64::from(self.seconds) <= MAX_SECONDS
    }
    pub(crate) fn scaled(self, bps: u32) -> Option<Self> {
        let sec = (u64::from(self.seconds) * u64::from(bps)).div_ceil(10_000);
        if sec > MAX_SECONDS {
            return None;
        }
        Some(Self {
            seconds: sec as u32,
            ..self
        })
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Zone {
    pub id: String,
    pub name: String,
    pub center: Coordinate,
    pub initial_vehicles: u32,
    /// Within-zone pickup and passenger leg assumptions (never a zero centroid route).
    pub local_pickup: Leg,
    pub local_ride: Leg,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Flow {
    pub from: usize,
    pub to: usize,
    pub weight: u32,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Phase {
    pub name: String,
    pub duration_seconds: u32,
    pub requests: u32,
    pub traffic_bps: u32,
    pub flows: Vec<Flow>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum RouteInput {
    /// Caller assumptions. Directed; null means unreachable; diagonal must be null.
    Assumed { rows: Vec<Vec<Option<Leg>>> },
    /// Native operator-configured graph only; no caller-supplied file path/hash.
    PinnedGraph,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Economics {
    pub cost_per_km_halalas: u32,
    pub cost_per_busy_hour_halalas: u32,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scenario {
    pub name: String,
    pub seed: u64,
    pub start_at_ms: i64,
    pub tick_seconds: u32,
    pub batch_size: usize,
    pub max_pickup_seconds: u32,
    pub pickup_sla_seconds: u32,
    pub zones: Vec<Zone>,
    pub phases: Vec<Phase>,
    pub routes: RouteInput,
    pub tariff: Tariff,
    pub economics: Economics,
}
fn label(s: &str) -> bool {
    !s.trim().is_empty() && s.len() <= 120 && !s.chars().any(char::is_control)
}
impl Scenario {
    pub fn total_requests(&self) -> u64 {
        self.phases.iter().map(|p| u64::from(p.requests)).sum()
    }
    pub fn fleet_size(&self) -> u32 {
        self.zones.iter().map(|z| z.initial_vehicles).sum()
    }
    pub fn horizon(&self) -> u32 {
        self.phases.iter().map(|p| p.duration_seconds).sum()
    }
    pub fn validate(&self) -> Result<(), SimulationError> {
        let bad = SimulationError::Invalid;
        if !label(&self.name)
            || self.seed > 9_007_199_254_740_991
            || !(1_000..=4_102_444_800_000).contains(&self.start_at_ms)
            || !(10..=120).contains(&self.tick_seconds)
            || !(1..=MAX_BATCH_TRIPS).contains(&self.batch_size)
            || !(1..=1800).contains(&self.max_pickup_seconds)
            || !(1..=self.max_pickup_seconds + self.tick_seconds).contains(&self.pickup_sla_seconds)
            || !(1..=MAX_ZONES).contains(&self.zones.len())
            || !(1..=MAX_PHASES).contains(&self.phases.len())
        {
            return Err(bad("name, time, tick, batch, pickup or zone/phase limits"));
        }
        let mut ids = BTreeSet::new();
        let mut fleet = 0u64;
        for z in &self.zones {
            if z.id.is_empty()
                || z.id.len() > 40
                || !z
                    .id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
                || !ids.insert(&z.id)
                || !label(&z.name)
                || z.center.validate().is_err()
                || !z.center.in_saudi_envelope()
                || !z.local_pickup.valid()
                || !z.local_ride.valid()
            {
                return Err(bad("zone identity, Saudi envelope or local legs"));
            }
            fleet += u64::from(z.initial_vehicles);
        }
        if !(1..=u64::from(MAX_FLEET)).contains(&fleet) {
            return Err(bad("fleet must contain 1..100000 vehicles"));
        }
        let mut duration = 0u64;
        let mut requests = 0u64;
        for p in &self.phases {
            if !label(&p.name)
                || p.duration_seconds == 0
                || !p.duration_seconds.is_multiple_of(self.tick_seconds)
                || !(5_000..=30_000).contains(&p.traffic_bps)
                || p.flows.is_empty()
                || p.flows.len() > self.zones.len() * self.zones.len()
            {
                return Err(bad("phase duration alignment, traffic or flow limits"));
            }
            let mut flows = BTreeSet::new();
            for f in &p.flows {
                if f.from >= self.zones.len()
                    || f.to >= self.zones.len()
                    || !(1..=1_000_000).contains(&f.weight)
                    || !flows.insert((f.from, f.to))
                {
                    return Err(bad("flow indices, weights or duplicate OD pair"));
                }
            }
            duration += u64::from(p.duration_seconds);
            requests += u64::from(p.requests);
        }
        if duration > u64::from(MAX_DURATION) || !(1..=MAX_REQUESTS).contains(&requests) {
            return Err(bad("duration <= 7 days; 1..1000000 requests"));
        }
        if let RouteInput::Assumed { rows } = &self.routes {
            let n = self.zones.len();
            if rows.len() != n
                || rows.iter().enumerate().any(|(i, r)| {
                    r.len() != n || r[i].is_some() || r.iter().flatten().any(|l| !l.valid())
                })
            {
                return Err(bad(
                    "directed square matrix with null diagonal and valid legs",
                ));
            }
        }
        // The legacy centroid simulator does not carry per-trip snap/scope
        // evidence. Do not claim v2 tariff eligibility from an assumed matrix.
        if self.tariff.terms.is_some() {
            return Err(bad(
                "v2 scoped tariff requires the route-evidence-aware Core/Hub adapter",
            ));
        }
        if self.tariff.source != PolicySource::Synthetic
            || self.tariff.kind != FareKind::AppUpfront
            || self.tariff.validate(RuntimeMode::Sandbox).is_err()
            || self.tariff.valid_from_ms > self.start_at_ms
            || self.tariff.valid_until_ms <= self.start_at_ms + (duration as i64) * 1000
            || self.economics.cost_per_km_halalas > 100_000
            || self.economics.cost_per_busy_hour_halalas > 100_000
        {
            return Err(bad(
                "synthetic upfront tariff covering horizon and bounded cost assumptions required",
            ));
        }
        Ok(())
    }
    pub fn fingerprint(&self) -> Result<String, SimulationError> {
        self.validate()?;
        let v = serde_json::to_vec(self).map_err(|_| SimulationError::Internal)?;
        Ok(hex(Sha256::digest(v)))
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RouteEvidence {
    Assumed,
    PinnedRegional {
        network: Box<crate::SpatialNetwork>,
        plan: crate::SpatialPlan,
        plan_sha256: String,
        phase_traffic: Vec<crate::SpatialPhase>,
    },
    PinnedGraphCentroids {
        graph_sha256: String,
        reachable_off_diagonal: u32,
        unreachable_off_diagonal: u32,
    },
}
pub(crate) type RoadRows = Vec<Vec<Option<Leg>>>;
pub(crate) fn resolve(
    s: &Scenario,
    graph: Option<&RoadGraph>,
) -> Result<(RoadRows, RouteEvidence), SimulationError> {
    match &s.routes {
        RouteInput::Assumed { rows } => Ok((rows.clone(), RouteEvidence::Assumed)),
        RouteInput::PinnedGraph => {
            let g = graph.ok_or(SimulationError::GraphUnavailable)?;
            let points: Vec<_> = s.zones.iter().map(|z| z.center).collect();
            let mut request = MatrixRequest {
                origins: points.clone(),
                destinations: points,
                options: Default::default(),
            };
            request.options.avoid_tolls = s.tariff.avoid_tolls;
            let matrix = MatrixEngine::new(g)
                .map_err(|_| SimulationError::Matrix)?
                .matrix(request)
                .map_err(|_| SimulationError::Matrix)?;
            let mut reachable = 0;
            let mut unreachable = 0;
            // A pinned scenario's tariff graph must match the actual graph. No silent graph substitution.
            if matrix.graph_sha256 != s.tariff.graph_sha256 {
                return Err(SimulationError::Invalid(
                    "tariff graph differs from pinned graph",
                ));
            }
            let rows = matrix
                .rows
                .iter()
                .enumerate()
                .map(|(i, row)| {
                    row.iter()
                        .enumerate()
                        .map(|(j, cell)| {
                            if i == j {
                                return None;
                            }
                            let leg = match cell {
                                TargetCell::Reachable { metrics }
                                    if metrics.distance_m.is_finite()
                                        && metrics.baseline_duration_s.is_finite()
                                        && metrics.distance_m > 0.
                                        && metrics.baseline_duration_s > 0.
                                        && metrics.distance_m <= MAX_METERS as f64
                                        && metrics.baseline_duration_s <= MAX_SECONDS as f64 =>
                                {
                                    Some(Leg {
                                        meters: metrics.distance_m.ceil() as u32,
                                        seconds: metrics.baseline_duration_s.ceil() as u32,
                                    })
                                }
                                _ => None,
                            };
                            if leg.is_some() {
                                reachable += 1
                            } else {
                                unreachable += 1
                            }
                            leg
                        })
                        .collect()
                })
                .collect();
            Ok((
                rows,
                RouteEvidence::PinnedGraphCentroids {
                    graph_sha256: matrix.graph_sha256,
                    reachable_off_diagonal: reachable,
                    unreachable_off_diagonal: unreachable,
                },
            ))
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Counts {
    pub requests: u64,
    pub assigned: u64,
    pub completed_by_horizon: u64,
    pub in_flight_at_horizon: u64,
    pub no_passenger_route: u64,
    pub no_eligible_supply: u64,
    pub pickup_sla_met: u64,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Money {
    pub gross_halalas: u64,
    pub net_halalas: u64,
    pub vat_halalas: u64,
    pub platform_halalas: u64,
    pub supplier_halalas: u64,
    pub estimated_variable_cost_halalas: u64,
    pub supplier_contribution_halalas: i64,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Metrics {
    pub counts: Counts,
    pub assignment_rate_bps: u32,
    pub pickup_sla_rate_bps: Option<u32>,
    pub mean_pickup_seconds: Option<u32>,
    pub p50_pickup_seconds: Option<u32>,
    pub p95_pickup_seconds: Option<u32>,
    pub deadhead_meters: u64,
    pub passenger_meters: u64,
    pub busy_vehicle_seconds_in_horizon: u64,
    pub utilization_bps: u32,
    /// All assigned rides, including ones finishing after the demand horizon.
    pub projected_money: Money,
    pub completed_money: Money,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub horizon_ledger: Option<crate::HorizonLedger>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ZoneReport {
    pub zone_id: String,
    pub origin_counts: Counts,
    pub available_at_horizon: u32,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhaseReport {
    pub name: String,
    pub start_second: u32,
    pub end_second: u32,
    pub counts: Counts,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StrategyReport {
    pub policy: String,
    pub metrics: Metrics,
    pub zones: Vec<ZoneReport>,
    pub phases: Vec<PhaseReport>,
    pub peak_busy_vehicles: u32,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Delta {
    pub assigned: i64,
    pub completed_by_horizon: i64,
    pub assignment_rate_bps: i32,
    pub p95_pickup_seconds: Option<i64>,
    pub gross_halalas: i64,
    pub supplier_contribution_halalas: i64,
    pub deadhead_meters: i64,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    pub schema_version: u32,
    pub engine_version: String,
    pub runtime_mode: RuntimeMode,
    pub synthetic: bool,
    pub scenario_name: String,
    pub scenario_sha256: String,
    pub workload_sha256: String,
    pub seed: u64,
    pub time_zone: String,
    pub start_at_ms: i64,
    pub horizon_seconds: u32,
    pub fleet_size: u32,
    pub total_requests: u64,
    pub currency: String,
    pub route_evidence: RouteEvidence,
    pub baseline: StrategyReport,
    pub spector: StrategyReport,
    pub delta: Delta,
}
