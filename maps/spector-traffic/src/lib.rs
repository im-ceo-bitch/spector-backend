//! Conservative directional fleet-probe traffic intelligence.
//! No location identifiers survive aggregation. Unknown is not free-flow.
use anyhow::{ensure, Result};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use spector_core::{DomainError, TenantId};
use spector_road_graph::{storage, RoadGraph, Snap};
use spector_telemetry::{Disposition, Record};
use std::{collections::BTreeMap, path::Path, sync::Arc};
use uuid::Uuid;

pub const SCHEMA: u32 = 1;
pub const POLICY: &str = "saudi-fleet-same-edge-v1";
pub const REGIONAL_SCHEMA: u32 = 2;
pub const REGIONAL_POLICY: &str = "regional-fleet-same-edge-v2";
pub const WINDOW_MS: i64 = 300_000;
pub const TTL_MS: i64 = 120_000;
pub const MAX_INPUT: usize = 100_000;
pub const MAX_QUERY_EDGES: usize = 100;
pub const MIN_VEHICLES: usize = 3;
const MAX_ACCURACY: f64 = 25.;
const MAX_SPEED_KMH: f64 = 180.;
const MIN_SPEED_KMH: f64 = 1.;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnapshotMeta {
    pub schema_version: u32,
    pub policy: String,
    pub graph_sha256: String,
    pub window_start_ms: i64,
    /// Exclusive device-time end; only records received by this instant are used.
    pub as_of_ms: i64,
    pub expires_at_ms: i64,
    pub input_records: u32,
    pub eligible_pairs: u32,
    pub observed_edges: u32,
    pub graph_edges: u32,
}
impl SnapshotMeta {
    pub fn validate(&self, sha: &str, graph_edges: u32) -> Result<()> {
        ensure!(
            matches!(
                (self.schema_version, self.policy.as_str()),
                (SCHEMA, POLICY) | (REGIONAL_SCHEMA, REGIONAL_POLICY)
            ) && self.graph_sha256 == sha
                && self.graph_edges == graph_edges
                && self.window_start_ms > 0
                && self.as_of_ms.checked_sub(WINDOW_MS) == Some(self.window_start_ms)
                && self.as_of_ms.checked_add(TTL_MS) == Some(self.expires_at_ms)
                && self.input_records as usize <= MAX_INPUT
                && self.eligible_pairs <= self.input_records.saturating_sub(1)
                && self.observed_edges <= self.graph_edges
                && self.observed_edges <= self.eligible_pairs / MIN_VEHICLES as u32,
            "invalid traffic snapshot metadata"
        );
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Observation {
    pub speed_kmh: f64,
    pub distinct_vehicles: u32,
    pub sample_pairs: u32,
}
impl Observation {
    pub fn validate(&self, meta: &SnapshotMeta) -> Result<()> {
        ensure!(
            self.speed_kmh.is_finite()
                && (MIN_SPEED_KMH..=MAX_SPEED_KMH).contains(&self.speed_kmh)
                && self.distinct_vehicles >= MIN_VEHICLES as u32
                && self.sample_pairs >= self.distinct_vehicles
                && self.sample_pairs <= meta.eligible_pairs,
            "invalid fleet observation"
        );
        Ok(())
    }
}

/// Only the engine constructs a publishable snapshot. Tenant scope comes from
/// the trusted operator/DB read, not from a GPS payload.
pub struct Snapshot {
    tenant: TenantId,
    meta: SnapshotMeta,
    observations: BTreeMap<u32, Observation>,
}
impl Snapshot {
    pub fn tenant(&self) -> TenantId {
        self.tenant
    }
    pub fn meta(&self) -> &SnapshotMeta {
        &self.meta
    }
    pub fn observations(&self) -> &BTreeMap<u32, Observation> {
        &self.observations
    }
}

/// One consistent DB read for a bounded set of directed edges.
#[derive(Debug, Clone)]
pub struct SnapshotSlice {
    pub meta: SnapshotMeta,
    pub observations: BTreeMap<u32, Observation>,
}
#[async_trait]
pub trait TrafficStore: Send + Sync + 'static {
    async fn traffic_read(
        &self,
        tenant: TenantId,
        graph_sha: &str,
        edge_ids: &[u32],
    ) -> Result<Option<SnapshotSlice>, DomainError>;
    /// Complete immutable generation for a trusted server-side route planner;
    /// unlike an edge query, never expose this via a public bulk HTTP route.
    async fn traffic_generation(
        &self,
        tenant: TenantId,
        graph_sha: &str,
    ) -> Result<Option<SnapshotSlice>, DomainError>;
    async fn traffic_ready(&self) -> Result<(), DomainError>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SnapshotStatus {
    Missing,
    Fresh,
    Expired,
    NotYetValid,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Condition {
    Unknown,
    NearBaseline,
    Moderate,
    Slow,
    Severe,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SpeedSource {
    StaticBaseline,
    FleetProbes,
}
#[derive(Debug, Clone, Serialize)]
pub struct EdgeTraffic {
    pub edge_id: u32,
    pub baseline_speed_kmh: f64,
    pub effective_speed_kmh: f64,
    pub full_edge_seconds: f64,
    pub speed_source: SpeedSource,
    pub condition: Condition,
    /// Suppressed if expired, future-dated or below three distinct fleet vehicles.
    pub observation: Option<Observation>,
}
#[derive(Debug, Clone, Serialize)]
pub struct TrafficReport {
    pub graph_sha256: String,
    pub region: String,
    pub graph_edges: u32,
    pub evaluated_at_ms: i64,
    pub snapshot_status: SnapshotStatus,
    pub snapshot: Option<SnapshotMeta>,
    pub edges: Vec<EdgeTraffic>,
}

/// Immutable verified graph shared with routing. Hash once, never per request.
pub struct TrafficGraph {
    graph: Arc<RoadGraph>,
    sha: String,
}
impl TrafficGraph {
    /// The existing V1 publisher reads from a Saudi-only raw telemetry store.
    /// Regional callers select a release first and use from_shared instead.
    pub fn load(path: &Path) -> Result<Self> {
        let graph = storage::load(path)?;
        ensure!(
            graph.region().is_legacy(),
            "legacy traffic loader requires a legacy graph"
        );
        Self::new(graph)
    }
    pub fn new(graph: RoadGraph) -> Result<Self> {
        Self::from_shared(Arc::new(graph))
    }
    pub fn from_shared(graph: Arc<RoadGraph>) -> Result<Self> {
        let sha = graph.fingerprint().to_owned();
        Ok(Self { graph, sha })
    }
    fn model(&self) -> (u32, &'static str) {
        if self.graph.region().is_legacy() {
            (SCHEMA, POLICY)
        } else {
            (REGIONAL_SCHEMA, REGIONAL_POLICY)
        }
    }
    /// The canonical graph digest includes source region, release, policy and
    /// coverage. A legacy policy must not be substituted on the same graph.
    pub fn validate_meta(&self, meta: &SnapshotMeta) -> Result<()> {
        ensure!(
            (meta.schema_version, meta.policy.as_str()) == self.model(),
            "traffic generation policy mismatch"
        );
        meta.validate(&self.sha, self.graph.artifact().edges.len() as u32)
    }
    pub fn sha(&self) -> &str {
        &self.sha
    }
    pub fn graph(&self) -> &RoadGraph {
        &self.graph
    }
    pub fn shared_graph(&self) -> Arc<RoadGraph> {
        self.graph.clone()
    }
    pub fn validate_ids(&self, ids: &[u32]) -> Result<(), DomainError> {
        if ids.len() > MAX_QUERY_EDGES || ids.iter().any(|id| self.graph.edge(*id).is_none()) {
            return Err(DomainError::Invalid(
                "traffic query requires up to 100 valid directed graph edge IDs",
            ));
        }
        let mut sorted = ids.to_vec();
        sorted.sort_unstable();
        if sorted.windows(2).any(|w| w[0] == w[1]) {
            return Err(DomainError::Invalid("duplicate traffic edge ID"));
        }
        Ok(())
    }

    /// Same window and same graph, deterministic with respect to the input order.
    /// All dispositions are retained until pairing: an intervening rejected fix
    /// breaks continuity. The caller must provide an untruncated window from a
    /// single authorized tenant, data mode and region. Graph-bound validation
    /// supplements upstream scope isolation, which coordinates alone cannot prove.
    pub fn build(&self, tenant: TenantId, as_of_ms: i64, records: Vec<Record>) -> Result<Snapshot> {
        self.build_supported(tenant, as_of_ms, records, |_, _, _| true)
    }

    /// Additional opt-in evidence filter. It may veto an otherwise valid
    /// measured pair, never add a speed, change its identity or relax the
    /// distinct-vehicle threshold. Keep the complete window for continuity.
    pub fn build_supported(
        &self,
        tenant: TenantId,
        as_of_ms: i64,
        mut records: Vec<Record>,
        supports: impl Fn(&Record, &Record, u32) -> bool,
    ) -> Result<Snapshot> {
        let start = as_of_ms
            .checked_sub(WINDOW_MS)
            .filter(|v| *v > 0)
            .ok_or_else(|| anyhow::anyhow!("invalid traffic window"))?;
        let expires = as_of_ms
            .checked_add(TTL_MS)
            .ok_or_else(|| anyhow::anyhow!("traffic expiry overflow"))?;
        ensure!(
            !tenant.as_uuid().is_nil() && records.len() <= MAX_INPUT,
            "invalid tenant or traffic input budget exceeded"
        );
        for r in &records {
            ensure!(
                !r.vehicle_id.is_nil()
                    && r.fix.validate_in(self.graph.region()).is_ok()
                    && (start..as_of_ms).contains(&r.fix.recorded_at_ms)
                    && (1..=as_of_ms).contains(&r.received_at_ms),
                "invalid record outside selected traffic window"
            );
        }
        records.sort_by_key(|r| (r.vehicle_id, r.fix.recorded_at_ms, r.fix.sample_id));
        let input_records = records.len() as u32;
        // Compute one snap per fix rather than twice per pair. Reject ambiguous
        // timestamps on both adjacent intervals, including duplicated fixes.
        let mut probes: BTreeMap<u32, BTreeMap<Uuid, Vec<f64>>> = BTreeMap::new();
        let mut eligible_pairs = 0;
        let mut previous: Option<(&Record, Vec<Snap>)> = None;
        for (i, r) in records.iter().enumerate() {
            let same_time = |other: &Record| {
                r.vehicle_id == other.vehicle_id && r.fix.recorded_at_ms == other.fix.recorded_at_ms
            };
            let duplicate_time = i.checked_sub(1).is_some_and(|j| same_time(&records[j]))
                || records.get(i + 1).is_some_and(same_time);
            if duplicate_time || !eligible(r) {
                previous = None;
                continue;
            }
            let candidates = self.candidates(r)?;
            if let Some((p, snaps)) = previous.take() {
                if let Some((edge_id, speed)) = self
                    .pair(p, &snaps, r, &candidates)
                    .filter(|(id, _)| supports(p, r, *id))
                {
                    probes
                        .entry(edge_id)
                        .or_default()
                        .entry(r.vehicle_id)
                        .or_default()
                        .push(speed);
                    eligible_pairs += 1;
                }
            }
            previous = Some((r, candidates));
        }
        let mut observations = BTreeMap::new();
        for (edge, by_vehicle) in probes {
            if by_vehicle.len() < MIN_VEHICLES {
                continue;
            }
            let distinct_vehicles = by_vehicle.len() as u32;
            let mut sample_pairs = 0;
            let mut vehicle_medians = Vec::with_capacity(by_vehicle.len());
            for (_, mut speeds) in by_vehicle {
                sample_pairs += speeds.len() as u32;
                vehicle_medians.push(median(&mut speeds));
            }
            observations.insert(
                edge,
                Observation {
                    speed_kmh: median(&mut vehicle_medians),
                    distinct_vehicles,
                    sample_pairs,
                },
            );
        }
        let (schema_version, policy) = self.model();
        let meta = SnapshotMeta {
            schema_version,
            policy: policy.into(),
            graph_sha256: self.sha.clone(),
            window_start_ms: start,
            as_of_ms,
            expires_at_ms: expires,
            input_records,
            eligible_pairs,
            observed_edges: observations.len() as u32,
            graph_edges: self.graph.artifact().edges.len() as u32,
        };
        self.validate_meta(&meta)?;
        Ok(Snapshot {
            tenant,
            meta,
            observations,
        })
    }

    fn candidates(&self, r: &Record) -> Result<Vec<Snap>> {
        // GeoRust + the existing R*-tree; no custom geometry or path search.
        let radius = (r.fix.accuracy_m * 1.5).clamp(8., 37.5);
        let snaps = self.graph.snap(r.fix.coordinate, radius, 100)?;
        // Do not silently truncate a dense junction/overpass. A same-physical
        // segment's two directed edges are not an ambiguity.
        if snaps.is_empty() || snaps.len() == 100 {
            return Ok(Vec::new());
        }
        let first = &snaps[0];
        let first_edge = self
            .graph
            .edge(first.edge_id)
            .expect("validated graph snap");
        if snaps.iter().any(|s| {
            let edge = self.graph.edge(s.edge_id).expect("validated graph snap");
            (edge.osm_way, edge.segment) != (first_edge.osm_way, first_edge.segment)
                && s.distance_m <= first.distance_m + r.fix.accuracy_m
        }) {
            return Ok(Vec::new());
        }
        Ok(snaps
            .into_iter()
            .filter(|s| {
                let edge = self.graph.edge(s.edge_id).expect("validated graph snap");
                (edge.osm_way, edge.segment) == (first_edge.osm_way, first_edge.segment)
            })
            .collect())
    }

    fn pair(
        &self,
        a: &Record,
        a_snaps: &[Snap],
        b: &Record,
        b_snaps: &[Snap],
    ) -> Option<(u32, f64)> {
        let dt = b.fix.recorded_at_ms - a.fix.recorded_at_ms;
        if a.vehicle_id != b.vehicle_id || !(2_000..=90_000).contains(&dt) {
            return None;
        }
        let uncertainty = a.fix.accuracy_m + b.fix.accuracy_m;
        let displacement = a.fix.coordinate.distance_m(b.fix.coordinate);
        if displacement <= uncertainty + 5. {
            return None;
        }
        let mut match_speed = None;
        for left in a_snaps {
            let Some(right) = b_snaps.iter().find(|s| s.edge_id == left.edge_id) else {
                continue;
            };
            let edge = self.graph.edge(left.edge_id)?;
            let progress = (right.fraction - left.fraction) * edge.length_m;
            if progress <= uncertainty + 5. {
                continue;
            }
            // Protect against projected progress inconsistent with the raw fixes.
            if (progress - displacement).abs()
                > uncertainty + left.distance_m + right.distance_m + 1.
            {
                continue;
            }
            let speed = progress * 3600. / dt as f64;
            if !(MIN_SPEED_KMH..=MAX_SPEED_KMH).contains(&speed) {
                continue;
            }
            if match_speed.is_some() {
                return None;
            }
            match_speed = Some((left.edge_id, speed));
        }
        match_speed
    }

    /// Safe per-edge cost for ETA/routing consumers. Never interpret fallback or
    /// near-baseline as proof of a clear road, a closure, or a signed speed limit.
    pub fn report(
        &self,
        ids: &[u32],
        now_ms: i64,
        slice: Option<SnapshotSlice>,
    ) -> Result<TrafficReport, DomainError> {
        self.validate_ids(ids)?;
        let graph_edges = self.graph.artifact().edges.len() as u32;
        let status = if let Some(s) = &slice {
            self.validate_meta(&s.meta)
                .map_err(|_| DomainError::Internal)?;
            if s.observations.len() > s.meta.observed_edges as usize {
                return Err(DomainError::Internal);
            }
            for (id, o) in &s.observations {
                if !ids.contains(id) {
                    return Err(DomainError::Internal);
                }
                o.validate(&s.meta).map_err(|_| DomainError::Internal)?;
            }
            if now_ms < s.meta.as_of_ms {
                SnapshotStatus::NotYetValid
            } else if now_ms >= s.meta.expires_at_ms {
                SnapshotStatus::Expired
            } else {
                SnapshotStatus::Fresh
            }
        } else {
            SnapshotStatus::Missing
        };
        let edges = ids
            .iter()
            .map(|&id| {
                let edge = self.graph.edge(id).expect("validated ID");
                let baseline = edge.baseline_speed_kmh;
                let observation = if status == SnapshotStatus::Fresh {
                    slice
                        .as_ref()
                        .and_then(|s| s.observations.get(&id))
                        .cloned()
                } else {
                    None
                };
                let (effective, speed_source, condition) = match &observation {
                    None => (baseline, SpeedSource::StaticBaseline, Condition::Unknown),
                    Some(o) => {
                        let ratio = o.speed_kmh / baseline;
                        let condition = if ratio < 0.35 {
                            Condition::Severe
                        } else if ratio < 0.65 {
                            Condition::Slow
                        } else if ratio < 0.85 {
                            Condition::Moderate
                        } else {
                            Condition::NearBaseline
                        };
                        (
                            o.speed_kmh.min(baseline),
                            SpeedSource::FleetProbes,
                            condition,
                        )
                    }
                };
                EdgeTraffic {
                    edge_id: id,
                    baseline_speed_kmh: baseline,
                    effective_speed_kmh: effective,
                    full_edge_seconds: edge.length_m * 3.6 / effective,
                    speed_source,
                    condition,
                    observation,
                }
            })
            .collect();
        Ok(TrafficReport {
            graph_sha256: self.sha.clone(),
            region: self.graph.artifact().source.region.clone(),
            graph_edges,
            evaluated_at_ms: now_ms,
            snapshot_status: status,
            snapshot: slice.map(|s| s.meta),
            edges,
        })
    }
}
fn eligible(r: &Record) -> bool {
    r.disposition == Disposition::Published
        && r.fix.accuracy_m <= MAX_ACCURACY
        && (-10_000..=120_000).contains(&(r.received_at_ms - r.fix.recorded_at_ms))
}
fn median(values: &mut [f64]) -> f64 {
    values.sort_by(f64::total_cmp);
    let mid = values.len() / 2;
    if values.len().is_multiple_of(2) {
        (values[mid - 1] + values[mid]) / 2.
    } else {
        values[mid]
    }
}
