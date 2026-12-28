//! Location quality policy and transport-neutral, tenant-scoped telemetry contracts.
//! A reported fix is not verified identity, route, availability or proof of movement.
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
pub use spector_core::{DomainError, TenantId};
pub use spector_road_graph::model::Coordinate;
use spector_road_graph::{region::RegionContext, storage, RoadGraph, Snap};
use time::OffsetDateTime;
use uuid::Uuid;

pub const MAX_BATCH: usize = 64;
pub const MAX_HISTORY_PAGE: u32 = 100;
pub const MAX_NEARBY_CANDIDATES: usize = 4096;
pub const MAX_REPORTED_AGE_MS: i64 = 24 * 60 * 60 * 1000;
pub const MAX_FUTURE_MS: i64 = 10_000;
pub const MAX_ACCURACY_M: f64 = 50.0;
pub const FRESH_MS: i64 = 30_000;
pub const STALE_MS: i64 = 120_000;
const REACQUIRE_MS: i64 = 600_000;
const MAX_PLAUSIBLE_SPEED_MPS: f64 = 70.0;

pub fn now_ms() -> i64 {
    (OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000) as i64
}
fn valid_vehicle(id: Uuid) -> Result<(), DomainError> {
    if id.is_nil() {
        Err(DomainError::Invalid("vehicle ID must not be nil"))
    } else {
        Ok(())
    }
}
fn valid_number(value: f64, min: f64, max: f64) -> bool {
    value.is_finite() && (min..=max).contains(&value)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fix {
    pub sample_id: Uuid,
    /// Unix milliseconds UTC from the vehicle device.
    pub recorded_at_ms: i64,
    pub coordinate: Coordinate,
    pub accuracy_m: f64,
    pub speed_mps: Option<f64>,
    pub heading_deg: Option<f64>,
}
impl Fix {
    /// Existing V1 ingestion remains bound to its legacy envelope.
    pub fn validate(&self) -> Result<(), DomainError> {
        self.validate_in(&RegionContext::legacy())
    }
    /// Use the selected graph's trusted context. The sender cannot supply the extent.
    pub fn validate_in(&self, region: &RegionContext) -> Result<(), DomainError> {
        if self.sample_id.is_nil()
            || self.recorded_at_ms <= 0
            || !region.contains(self.coordinate)
            || !valid_number(self.accuracy_m, 0.01, 10_000.0)
            || self.speed_mps.is_some_and(|v| !valid_number(v, 0.0, 100.0))
            || self
                .heading_deg
                .is_some_and(|v| !v.is_finite() || !(0.0..360.0).contains(&v))
        {
            return Err(DomainError::Invalid(if region.is_legacy() {
                "invalid telemetry fix or outside Saudi operational envelope"
            } else {
                "invalid telemetry fix or outside pinned region coverage"
            }));
        }
        Ok(())
    }

    /// Only for a new sample. Retained idempotent replays do not re-run the time window.
    pub fn validate_time(&self, received_at_ms: i64) -> Result<(), DomainError> {
        if self.recorded_at_ms < received_at_ms.saturating_sub(MAX_REPORTED_AGE_MS)
            || self.recorded_at_ms > received_at_ms.saturating_add(MAX_FUTURE_MS)
        {
            Err(DomainError::Invalid(
                "new sample outside 24-hour / 10-second future ingestion window",
            ))
        } else {
            Ok(())
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Batch {
    pub vehicle_id: Uuid,
    pub fixes: Vec<Fix>,
}
impl Batch {
    pub fn validate(&self) -> Result<(), DomainError> {
        self.validate_in(&RegionContext::legacy())
    }
    pub fn validate_in(&self, region: &RegionContext) -> Result<(), DomainError> {
        valid_vehicle(self.vehicle_id)?;
        if !(1..=MAX_BATCH).contains(&self.fixes.len()) {
            return Err(DomainError::Invalid(
                "telemetry batch must contain 1..64 fixes",
            ));
        }
        let mut ids = std::collections::HashSet::with_capacity(self.fixes.len());
        for fix in &self.fixes {
            fix.validate_in(region)?;
            if !ids.insert(fix.sample_id) {
                return Err(DomainError::Invalid(
                    "duplicate sample ID within telemetry batch",
                ));
            }
        }
        Ok(())
    }

    /// Sort by device time, then stable UUID. Reply order is restored by the store.
    pub fn chronological_order(&self) -> Vec<usize> {
        let mut indices: Vec<_> = (0..self.fixes.len()).collect();
        indices.sort_by_key(|&i| (self.fixes[i].recorded_at_ms, self.fixes[i].sample_id));
        indices
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Disposition {
    Published,
    Historical,
    LowAccuracy,
    ImplausibleJump,
}
impl Disposition {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Published => "published",
            Self::Historical => "historical",
            Self::LowAccuracy => "low_accuracy",
            Self::ImplausibleJump => "implausible_jump",
        }
    }
    pub fn parse(value: &str) -> Result<Self, DomainError> {
        match value {
            "published" => Ok(Self::Published),
            "historical" => Ok(Self::Historical),
            "low_accuracy" => Ok(Self::LowAccuracy),
            "implausible_jump" => Ok(Self::ImplausibleJump),
            _ => Err(DomainError::Internal),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Record {
    pub vehicle_id: Uuid,
    pub fix: Fix,
    pub received_at_ms: i64,
    /// Immutable classification at arrival; Published does NOT mean still current.
    pub disposition: Disposition,
    /// Displacement / time between reliable fixes, not a speed-limit or traffic measurement.
    pub inferred_speed_mps: Option<f64>,
}

/// Conservative quality rules; always preserve the original coordinate in history.
/// Movement cannot be independently verified from a GPS report alone.
pub fn classify(
    vehicle_id: Uuid,
    fix: Fix,
    received_at_ms: i64,
    previous: Option<&Record>,
) -> Record {
    let (disposition, inferred_speed_mps) =
        if previous.is_some_and(|p| fix.recorded_at_ms <= p.fix.recorded_at_ms) {
            (Disposition::Historical, None)
        } else if fix.accuracy_m > MAX_ACCURACY_M {
            (Disposition::LowAccuracy, None)
        } else if let Some(p) = previous {
            let dt_ms = fix.recorded_at_ms - p.fix.recorded_at_ms;
            if dt_ms > REACQUIRE_MS {
                // A long offline interval must not permanently strand a vehicle at an old fix.
                (Disposition::Published, None)
            } else {
                let dt = dt_ms as f64 / 1000.0;
                let distance = p.fix.coordinate.distance_m(fix.coordinate);
                let uncertainty = p.fix.accuracy_m + fix.accuracy_m;
                if (distance - uncertainty).max(0.0) / dt > MAX_PLAUSIBLE_SPEED_MPS {
                    (Disposition::ImplausibleJump, None)
                } else {
                    let raw_speed = distance / dt;
                    let inferred = ((1_000..=STALE_MS).contains(&dt_ms)
                        && distance > uncertainty
                        && raw_speed <= MAX_PLAUSIBLE_SPEED_MPS)
                        .then_some(raw_speed);
                    (Disposition::Published, inferred)
                }
            }
        } else {
            (Disposition::Published, None)
        };
    Record {
        vehicle_id,
        fix,
        received_at_ms,
        disposition,
        inferred_speed_mps,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Freshness {
    Fresh,
    Delayed,
    Stale,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Location {
    pub record: Record,
    pub age_ms: i64,
    pub freshness: Freshness,
}
impl Location {
    pub fn at(record: Record, now: i64) -> Self {
        let age_ms = now.saturating_sub(record.fix.recorded_at_ms).max(0);
        let freshness = if age_ms <= FRESH_MS {
            Freshness::Fresh
        } else if age_ms <= STALE_MS {
            Freshness::Delayed
        } else {
            Freshness::Stale
        };
        Self {
            record,
            age_ms,
            freshness,
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Receipt {
    pub record: Record,
    pub created: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IngestResult {
    pub vehicle_id: Uuid,
    /// Same order as request, including idempotent replays.
    pub receipts: Vec<Receipt>,
    pub latest: Option<Location>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistoryCursor {
    pub recorded_at_ms: i64,
    pub sample_id: Uuid,
}
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistoryQuery {
    pub from_ms: i64,
    pub to_ms: i64,
    #[serde(default = "default_limit")]
    pub limit: u32,
    pub after_recorded_at_ms: Option<i64>,
    pub after_sample_id: Option<Uuid>,
}
const fn default_limit() -> u32 {
    50
}
impl HistoryQuery {
    pub fn validate(self, vehicle_id: Uuid) -> Result<Self, DomainError> {
        valid_vehicle(vehicle_id)?;
        if self.from_ms <= 0
            || self.to_ms <= self.from_ms
            || self.to_ms.saturating_sub(self.from_ms) > MAX_REPORTED_AGE_MS
            || !(1..=MAX_HISTORY_PAGE).contains(&self.limit)
        {
            return Err(DomainError::Invalid(
                "history requires a positive time range of at most 24 hours, limit 1..100",
            ));
        }
        match (self.after_recorded_at_ms, self.after_sample_id) {
            (None, None) => Ok(self),
            (Some(t), Some(id)) if t >= self.from_ms && t < self.to_ms && !id.is_nil() => Ok(self),
            _ => Err(DomainError::Invalid(
                "both components of the history cursor are required within the time range",
            )),
        }
    }
    pub fn cursor(self) -> Option<HistoryCursor> {
        self.after_recorded_at_ms
            .zip(self.after_sample_id)
            .map(|(recorded_at_ms, sample_id)| HistoryCursor {
                recorded_at_ms,
                sample_id,
            })
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryPage {
    pub records: Vec<Record>,
    pub next_after: Option<HistoryCursor>,
    pub has_more: bool,
}

fn default_age() -> u32 {
    30
}
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NearbyQuery {
    pub lon: f64,
    pub lat: f64,
    pub radius_m: f64,
    #[serde(default = "default_age")]
    pub max_age_seconds: u32,
    #[serde(default = "default_limit")]
    pub limit: u32,
}
impl NearbyQuery {
    pub fn coordinate(self) -> Coordinate {
        Coordinate {
            lon: self.lon,
            lat: self.lat,
        }
    }
    pub fn validate(self) -> Result<Self, DomainError> {
        self.validate_in(&RegionContext::legacy())
    }
    pub fn validate_in(self, region: &RegionContext) -> Result<Self, DomainError> {
        if !region.contains(self.coordinate())
            || !valid_number(self.radius_m, 1., 10_000.)
            || !(1..=120).contains(&self.max_age_seconds)
            || !(1..=100).contains(&self.limit)
        {
            return Err(DomainError::Invalid(if region.is_legacy() {
                "nearby requires Saudi coordinates, 1..10000 m radius, age 1..120 s and limit 1..100"
            } else {
                "nearby requires covered coordinates, 1..10000 m radius, age 1..120 s and limit 1..100"
            }));
        }
        Ok(self)
    }
    /// Conservative Saudi-area rectangle before exact WGS84 geodesic filtering.
    /// At latitude 15..34 deg, one degree longitude > 90km; use 80km margin.
    pub fn bounds(self) -> [f64; 4] {
        let dx = self.radius_m / 80_000.;
        let dy = self.radius_m / 100_000.;
        [self.lon - dx, self.lat - dy, self.lon + dx, self.lat + dy]
    }
    /// Regional coarse candidate boxes, in west/south/east/north order.
    /// On WGS84, 100 km underestimates the shortest degree of latitude and
    /// 100 km * cos(latitude) underestimates a degree of longitude. Use the
    /// maximum absolute latitude along any path within the search radius.
    /// A dateline crossing returns two boxes to query within the same scope.
    /// Apply one combined candidate budget and exact geodesic ranking.
    pub fn bounds_in(self, region: &RegionContext) -> Result<Vec<[f64; 4]>, DomainError> {
        self.validate_in(region)?;
        if region.is_legacy() {
            return Ok(vec![self.bounds()]);
        }
        let dy = self.radius_m / 100_000.;
        let south = (self.lat - dy).max(-90.);
        let north = (self.lat + dy).min(90.);
        let max_lat = south.abs().max(north.abs());
        let dx = dy / max_lat.to_radians().cos();
        if max_lat >= 90. || dx >= 180. {
            return Ok(vec![[-180., south, 180., north]]);
        }
        let west = self.lon - dx;
        let east = self.lon + dx;
        if east > 180. {
            Ok(vec![
                [west, south, 180., north],
                [-180., south, east - 360., north],
            ])
        } else if west < -180. {
            Ok(vec![
                [west + 360., south, 180., north],
                [-180., south, east, north],
            ])
        } else {
            Ok(vec![[west, south, east, north]])
        }
    }
    pub fn cutoff_ms(self, now: i64) -> i64 {
        now.saturating_sub(i64::from(self.max_age_seconds) * 1000)
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NearbyLocation {
    pub location: Location,
    pub distance_m: f64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NearbyResult {
    pub observed_at_ms: i64,
    pub locations: Vec<NearbyLocation>,
}

/// Exhaustive over bounded candidates; never silently truncate before exact ranking.
pub fn rank_nearby(
    query: NearbyQuery,
    now: i64,
    rows: Vec<Record>,
) -> Result<NearbyResult, DomainError> {
    rank_nearby_in(query, now, rows, &RegionContext::legacy())
}
/// All records must come from the same authorized tenant, mode and release.
/// Reject any cross-coverage row before ranking, even from the graph halo.
pub fn rank_nearby_in(
    query: NearbyQuery,
    now: i64,
    rows: Vec<Record>,
    region: &RegionContext,
) -> Result<NearbyResult, DomainError> {
    let query = query.validate_in(region)?;
    if rows.len() > MAX_NEARBY_CANDIDATES {
        return Err(DomainError::Invalid(
            "nearby candidate budget exceeded; decrease radius",
        ));
    }
    let center = query.coordinate();
    let mut locations = Vec::new();
    for record in rows {
        record.fix.validate_in(region)?;
        if record.disposition != Disposition::Published
            || record.fix.recorded_at_ms < query.cutoff_ms(now)
        {
            continue;
        }
        let distance_m = center.distance_m(record.fix.coordinate);
        if distance_m <= query.radius_m {
            locations.push(NearbyLocation {
                location: Location::at(record, now),
                distance_m,
            });
        }
    }
    locations.sort_by(|a, b| {
        a.distance_m.total_cmp(&b.distance_m).then(
            a.location
                .record
                .vehicle_id
                .cmp(&b.location.record.vehicle_id),
        )
    });
    locations.truncate(query.limit as usize);
    Ok(NearbyResult {
        observed_at_ms: now,
        locations,
    })
}

#[derive(Debug, Clone, Serialize)]
pub struct RoadCandidates {
    pub graph_sha256: String,
    pub sample_id: Uuid,
    pub candidates: Vec<Snap>,
}
/// Reuses Block 03's R-tree and exact distance; returns candidates, never claims a matched path.
/// Caller provides the pinned artifact; expensive graph hashing should be done once per release.
pub struct RoadLookup<'a> {
    graph: &'a RoadGraph,
    graph_sha256: String,
}
impl<'a> RoadLookup<'a> {
    pub fn new(graph: &'a RoadGraph) -> Result<Self, DomainError> {
        let graph_sha256 =
            storage::fingerprint(graph.artifact()).map_err(|_| DomainError::Internal)?;
        Ok(Self {
            graph,
            graph_sha256,
        })
    }
    pub fn candidates(&self, record: &Record) -> Result<RoadCandidates, DomainError> {
        record.fix.validate_in(self.graph.region())?;
        if record.disposition != Disposition::Published {
            return Err(DomainError::Invalid(
                "road candidates require a published fix",
            ));
        }
        let radius = (record.fix.accuracy_m * 2.).clamp(15., 100.);
        let candidates = self
            .graph
            .snap(record.fix.coordinate, radius, 8)
            .map_err(|_| DomainError::Unavailable)?;
        Ok(RoadCandidates {
            graph_sha256: self.graph_sha256.clone(),
            sample_id: record.fix.sample_id,
            candidates,
        })
    }
}

#[async_trait]
pub trait TelemetryStore: Send + Sync + 'static {
    async fn ingest(
        &self,
        tenant: TenantId,
        batch: Batch,
        received_at_ms: i64,
    ) -> Result<IngestResult, DomainError>;
    async fn latest(
        &self,
        tenant: TenantId,
        vehicle_id: Uuid,
        now: i64,
    ) -> Result<Option<Location>, DomainError>;
    async fn history(
        &self,
        tenant: TenantId,
        vehicle_id: Uuid,
        query: HistoryQuery,
    ) -> Result<HistoryPage, DomainError>;
    async fn nearby(
        &self,
        tenant: TenantId,
        query: NearbyQuery,
        now: i64,
    ) -> Result<NearbyResult, DomainError>;
    async fn telemetry_ready(&self) -> Result<(), DomainError>;
}
