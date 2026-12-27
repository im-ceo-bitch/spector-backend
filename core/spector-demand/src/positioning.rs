//! CORE-06: versioned, coverage-aware demand forecasting and advisory supply planning.
//! All history and candidate observations originate in the tenant-scoped store.
use super::*;
use spector_fleet::Candidate;

pub const POSITIONING_SCHEMA: u32 = 2;
pub const POSITIONING_CAPABILITY: &str = "demand_positioning_rest_v2";
pub const HISTORY_SLOTS: usize = 8;
pub const HISTORY_WEEKS: usize = 5;
pub const MAX_RELOCATIONS: usize = 32;
pub const MAX_ROUTE_CELLS: usize = 64;
pub const MAX_HISTORY_ROWS: usize = 100_000;
pub const MIN_EVAL_SAMPLES: usize = 5;
pub const MIN_FLOW_COUNT: u32 = 5;
pub const ADVICE_TTL_MS: i64 = 5_000;
pub const STAGING_SNAP_MAX_M: f64 = 30.;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DemandScope {
    OnlineOnly,
    OnlineAndOffline,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PolicySource {
    Synthetic,
    OperatorApproved,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OfflineCoverage {
    CompleteRequests,
    ServedOnly,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PolicyRef {
    pub policy_id: String,
    pub version: u32,
}
impl PolicyRef {
    pub fn validate(&self) -> Result<(), DomainError> {
        if !identifier(&self.policy_id) || self.version == 0 {
            return Err(DomainError::Invalid("invalid positioning policy reference"));
        }
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StagingPoint {
    pub zone_id: String,
    pub coordinate: Coordinate,
    /// Operator attests permitted staging/parking. Not a Maps or regulator assertion.
    pub approval_ref: String,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Economics {
    /// Operator scenario only; no automatic pricing or actual income claim.
    pub fuel_and_vehicle_halalas_per_km: u32,
    pub driver_time_halalas_per_minute: u32,
    pub assumed_incremental_trip_margin_halalas: u32,
    pub max_move_cost_halalas: u32,
    pub min_net_benefit_halalas: u32,
}
impl Economics {
    fn validate(&self) -> bool {
        (1..=100_000).contains(&self.fuel_and_vehicle_halalas_per_km)
            && (1..=100_000).contains(&self.driver_time_halalas_per_minute)
            && (1..=1_000_000).contains(&self.assumed_incremental_trip_margin_halalas)
            && (1..=1_000_000).contains(&self.max_move_cost_halalas)
            && self.min_net_benefit_halalas <= self.assumed_incremental_trip_margin_halalas
    }
    pub fn cost(&self, meters: u32, seconds: u32) -> Option<(u32, u32)> {
        let cost = (u64::from(meters) * u64::from(self.fuel_and_vehicle_halalas_per_km))
            .div_ceil(1000)
            + (u64::from(seconds) * u64::from(self.driver_time_halalas_per_minute)).div_ceil(60);
        let cost = u32::try_from(cost).ok()?;
        let benefit = self
            .assumed_incremental_trip_margin_halalas
            .checked_sub(cost)?;
        (cost <= self.max_move_cost_halalas && benefit >= self.min_net_benefit_halalas)
            .then_some((cost, benefit))
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PositioningPolicy {
    pub schema_version: u32,
    pub reference: PolicyRef,
    pub graph_sha256: String,
    pub source: PolicySource,
    pub approval_ref: String,
    pub valid_from_ms: i64,
    pub valid_until_ms: i64,
    pub analysis: AnalysisRequest,
    pub demand_scope: DemandScope,
    pub staging: Vec<StagingPoint>,
    /// Conservative operator-defined closed rectangles. No movement into/out of overlapping zones.
    pub restricted_areas: Vec<Zone>,
    pub max_relocations: u32,
    pub max_deadhead_seconds: u32,
    pub max_deadhead_meters: u32,
    pub economics: Economics,
}
impl PositioningPolicy {
    pub fn validate(&self, mode: RuntimeMode) -> Result<(), DomainError> {
        self.reference.validate()?;
        self.analysis.validate()?;
        if self.schema_version != POSITIONING_SCHEMA
            || spector_core::contracts::Sha256Hex::parse(&self.graph_sha256).is_err()
            || !matches!(
                (mode, self.source),
                (RuntimeMode::Sandbox, PolicySource::Synthetic)
                    | (RuntimeMode::Production, PolicySource::OperatorApproved)
            )
            || !identifier(&self.approval_ref)
            || !spector_core::contracts::valid_utc_ms(self.valid_from_ms)
            || !spector_core::contracts::valid_utc_ms(self.valid_until_ms)
            || self
                .valid_until_ms
                .checked_sub(self.valid_from_ms)
                .is_none_or(|x| !(1..=90 * 86_400_000).contains(&x))
            || self.staging.len() > MAX_ZONES
            || self.restricted_areas.len() > MAX_ZONES
            || !(1..=MAX_RELOCATIONS as u32).contains(&self.max_relocations)
            || !(1..=1800).contains(&self.max_deadhead_seconds)
            || !(1..=10_000).contains(&self.max_deadhead_meters)
            || !self.economics.validate()
        {
            return Err(DomainError::Invalid(
                "invalid positioning policy bounds, source, graph or economics",
            ));
        }
        for (i, s) in self.staging.iter().enumerate() {
            let z = self
                .analysis
                .zones
                .iter()
                .find(|z| z.id == s.zone_id)
                .ok_or(DomainError::Invalid("unknown staging zone"))?;
            if !identifier(&s.approval_ref)
                || s.coordinate.validate().is_err()
                || !z.contains(s.coordinate)
                || self.staging[..i].iter().any(|p| p.zone_id == s.zone_id)
            {
                return Err(DomainError::Invalid(
                    "staging must be unique, approved and inside its zone",
                ));
            }
        }
        for z in &self.restricted_areas {
            z.validate()?;
        }
        Ok(())
    }
    pub fn active(&self, mode: RuntimeMode, now: i64) -> Result<(), DomainError> {
        self.validate(mode)?;
        if now < self.valid_from_ms || now >= self.valid_until_ms {
            return Err(DomainError::Conflict);
        }
        Ok(())
    }
    pub fn staging_point(&self, zone: &str) -> Option<&StagingPoint> {
        self.staging.iter().find(|p| p.zone_id == zone)
    }
}
#[derive(Debug, Clone, Serialize)]
pub struct PolicyReceipt {
    pub policy: PositioningPolicy,
    pub replayed: bool,
    pub published_at_ms: i64,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OfflineObservation {
    pub policy: PolicyRef,
    pub zone_id: String,
    pub slot_start_ms: i64,
    pub coverage: OfflineCoverage,
    /// CompleteRequests includes unserved observed requests, never duplicate digital trips.
    /// ServedOnly is a lower bound and never a forecast target.
    pub count: u32,
    pub evidence_ref: String,
}
impl OfflineObservation {
    pub fn validate(&self, now: i64) -> Result<(), DomainError> {
        self.policy.validate()?;
        CoverageRequest {
            slot_start_ms: self.slot_start_ms,
            evidence_ref: self.evidence_ref.clone(),
        }
        .validate(now)?;
        if !identifier(&self.zone_id) || self.count as usize > MAX_REQUESTS_PER_SLOT {
            return Err(DomainError::Invalid("invalid offline aggregate"));
        }
        Ok(())
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfflineCount {
    pub coverage: OfflineCoverage,
    pub count: u32,
}
#[derive(Debug, Clone, Serialize)]
pub struct OfflineReceipt {
    pub observation: OfflineObservation,
    pub runtime_mode: RuntimeMode,
    pub recorded_at_ms: i64,
    pub replayed: bool,
}
#[derive(Debug, Clone, Copy, Default)]
pub struct HistoryCount {
    pub online: Option<u32>,
    pub offline: Option<OfflineCount>,
}
impl HistoryCount {
    pub fn value(self, scope: DemandScope) -> Option<u32> {
        match scope {
            DemandScope::OnlineOnly => self.online,
            DemandScope::OnlineAndOffline => self
                .online
                .zip(
                    self.offline
                        .filter(|c| c.coverage == OfflineCoverage::CompleteRequests),
                )
                .and_then(|(n, o)| n.checked_add(o.count)),
        }
    }
}
/// Column 0 = latest completed comparable week; column 4 = five weeks ago.
/// Row 7 = target Saudi half-hour; rows 0..6 are preceding half-hours.
pub type History = [[HistoryCount; HISTORY_WEEKS]; HISTORY_SLOTS];
pub fn historical_starts(now: i64) -> Result<[[i64; HISTORY_WEEKS]; HISTORY_SLOTS], DomainError> {
    let target = schedule(now)?.forecast.start_ms;
    Ok(std::array::from_fn(|row| {
        std::array::from_fn(|week| {
            target - (HISTORY_SLOTS - 1 - row) as i64 * SLOT_MS - (week + 1) as i64 * WEEK_MS
        })
    }))
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ForecastMethod {
    WeeklyWeightedV1,
    WeeklyMedian,
}
fn estimate(method: ForecastMethod, samples: [Option<u32>; 4]) -> Option<u32> {
    let mut values: Vec<_> = samples.iter().flatten().copied().collect();
    if values.len() < MIN_HISTORY {
        return None;
    }
    match method {
        ForecastMethod::WeeklyWeightedV1 => {
            let (total, weight) = samples
                .iter()
                .enumerate()
                .filter_map(|(i, v)| v.map(|v| (u64::from(v) * (4 - i) as u64, (4 - i) as u64)))
                .fold((0, 0), |(t, w), (x, y)| (t + x, w + y));
            Some(((1000 * total + weight / 2) / weight) as u32)
        }
        ForecastMethod::WeeklyMedian => {
            values.sort_unstable();
            let n = values.len();
            Some((values[n / 2] + values[(n - 1) / 2]) * 500)
        }
    }
}
fn training(h: &[Option<u32>; HISTORY_WEEKS], target: usize) -> [Option<u32>; 4] {
    std::array::from_fn(|i| h.get(target + i + 1).copied().flatten())
}
#[derive(Debug, Clone, Serialize)]
pub struct ErrorScore {
    pub samples: usize,
    pub mae_milli: Option<u32>,
    pub p90_abs_error_milli: Option<u32>,
}
fn p90(mut errors: Vec<u32>) -> Option<u32> {
    errors.sort_unstable();
    let n = errors.len();
    if n == 0 {
        None
    } else {
        Some(errors[(9 * n).div_ceil(10) - 1])
    }
}
fn score(errors: &[u32]) -> ErrorScore {
    let n = errors.len();
    ErrorScore {
        samples: n,
        mae_milli: (n > 0).then(|| {
            ((errors.iter().map(|e| u64::from(*e)).sum::<u64>() + n as u64 / 2) / n as u64) as u32
        }),
        p90_abs_error_milli: p90(errors.to_vec()),
    }
}
#[derive(Debug, Clone, Serialize)]
pub struct Forecast {
    pub method: ForecastMethod,
    pub expected_requests_milli: Option<u32>,
    pub comparable_slots: usize,
    pub comparable_requests: [Option<u32>; 4],
    pub validation_baseline: ErrorScore,
    pub validation_median: ErrorScore,
    pub heldout_baseline: ErrorScore,
    pub heldout_selected: ErrorScore,
    /// Calibration from validation week only; test coverage independent.
    pub validation_residual_p90_milli: Option<u32>,
    pub lower_requests_milli: Option<u32>,
    pub upper_requests_milli: Option<u32>,
    pub heldout_band_samples: usize,
    pub heldout_band_hits: usize,
    /// Independent holdout quality gate only blocks advice; never reselects the model.
    pub quality_gate_passed: bool,
}
/// Validation week -2 uses only weeks -3,-4,-5. Select a candidate only if
/// paired validation >=5 and MAE improves at least 10%. Week -1 is held out,
/// trained using weeks -2..-5; it cannot influence choice or interval.
pub fn forecast(
    values: [[Option<u32>; HISTORY_WEEKS]; HISTORY_SLOTS],
) -> Result<Forecast, DomainError> {
    if values
        .iter()
        .flatten()
        .flatten()
        .any(|n| *n > 2 * MAX_REQUESTS_PER_SLOT as u32)
    {
        return Err(DomainError::Internal);
    }
    let mut base = vec![];
    let mut median = vec![];
    for h in &values {
        if let (Some(actual), Some(a), Some(b)) = (
            h[1],
            estimate(ForecastMethod::WeeklyWeightedV1, training(h, 1)),
            estimate(ForecastMethod::WeeklyMedian, training(h, 1)),
        ) {
            base.push(a.abs_diff(actual * 1000));
            median.push(b.abs_diff(actual * 1000));
        }
    }
    let a = score(&base);
    let b = score(&median);
    let method = if a.samples >= MIN_EVAL_SAMPLES
        && a.mae_milli
            .zip(b.mae_milli)
            .is_some_and(|(a, b)| a > 0 && u64::from(b) * 10 <= u64::from(a) * 9)
    {
        ForecastMethod::WeeklyMedian
    } else {
        ForecastMethod::WeeklyWeightedV1
    };
    let errors = if method == ForecastMethod::WeeklyMedian {
        &median
    } else {
        &base
    };
    let band = if errors.len() >= MIN_EVAL_SAMPLES {
        p90(errors.clone())
    } else {
        None
    };
    let (mut hb, mut hs, mut hits, mut band_samples) = (vec![], vec![], 0, 0);
    for h in &values {
        if let (Some(actual), Some(a), Some(b)) = (
            h[0],
            estimate(ForecastMethod::WeeklyWeightedV1, training(h, 0)),
            estimate(method, training(h, 0)),
        ) {
            hb.push(a.abs_diff(actual * 1000));
            let e = b.abs_diff(actual * 1000);
            hs.push(e);
            if let Some(radius) = band {
                band_samples += 1;
                hits += usize::from(e <= radius);
            }
        }
    }
    let comparable_requests = values[HISTORY_SLOTS - 1][..4]
        .try_into()
        .map_err(|_| DomainError::Internal)?;
    let expected = estimate(method, comparable_requests);
    let heldout_baseline = score(&hb);
    let heldout_selected = score(&hs);
    let quality_gate_passed = band_samples >= MIN_EVAL_SAMPLES
        && hits * 5 >= band_samples * 4
        && heldout_selected
            .mae_milli
            .zip(heldout_baseline.mae_milli)
            .is_some_and(|(selected, base)| selected <= base);
    Ok(Forecast {
        method,
        expected_requests_milli: expected,
        comparable_slots: comparable_requests.iter().flatten().count(),
        comparable_requests,
        validation_baseline: a,
        validation_median: b,
        heldout_baseline,
        heldout_selected,
        validation_residual_p90_milli: band,
        lower_requests_milli: expected.zip(band).map(|(v, b)| v.saturating_sub(b)),
        upper_requests_milli: expected.zip(band).map(|(v, b)| v.saturating_add(b)),
        heldout_band_samples: band_samples,
        heldout_band_hits: hits,
        quality_gate_passed,
    })
}
#[derive(Debug, Clone)]
pub struct ZoneSupply {
    pub candidates: Vec<Candidate>,
    pub censored: bool,
    pub protected: bool,
    /// All unresolved requested trips in the zone, even awaiting review.
    /// None = tenant/class pending census exceeded its budget.
    pub pending_requests: Option<u32>,
}
#[derive(Debug, Clone)]
pub struct ZoneEvidence {
    pub history: History,
    pub previous_online: u32,
    pub previous_online_complete: bool,
    pub previous_offline: Option<OfflineCount>,
    pub current_online: u32,
    pub supply: ZoneSupply,
}
#[derive(Debug, Clone, Serialize)]
pub struct DestinationFlow {
    pub from_zone: String,
    pub to_zone: Option<String>,
    pub requests: u32,
}
#[derive(Debug, Clone, Serialize)]
pub struct FlowWindow {
    pub window: Window,
    pub complete: bool,
    pub flows: Vec<DestinationFlow>,
    pub suppressed_cells: usize,
}
#[derive(Debug, Clone, Serialize)]
pub struct ForecastZone {
    pub zone: Zone,
    pub previous_online: u32,
    pub previous_online_complete: bool,
    pub previous_offline: Option<OfflineCount>,
    pub current_online: u32,
    pub online: Forecast,
    pub offline: Forecast,
    pub planning: Forecast,
    pub available_vehicles: Option<u32>,
    pub supply_censored: bool,
    pub protected: bool,
    pub has_approved_staging: bool,
    pub pending_requests: Option<u32>,
    pub forecast_target_vehicles: Option<u32>,
    pub target_vehicles: Option<u32>,
    pub point_deficit: Option<u32>,
    pub conservative_donor_budget: u32,
    pub conservative_recipient_need: u32,
}
#[derive(Debug, Clone, Serialize)]
pub struct DemandSnapshot {
    pub schema_version: u32,
    pub policy: PolicyRef,
    pub runtime_mode: RuntimeMode,
    pub graph_sha256: String,
    pub market: String,
    pub service_class: ServiceClass,
    pub demand_scope: DemandScope,
    pub as_of_ms: i64,
    pub schedule: Schedule,
    pub saudi_local_weekday: String,
    pub saudi_weekend: bool,
    /// No events/Hajj/Ramadan calendar is fabricated or silently imported.
    pub external_calendar_used: bool,
    pub zones: Vec<ForecastZone>,
    pub previous_destination_flows: FlowWindow,
    pub current_destination_flows: FlowWindow,
    pub advisory_only: bool,
}
#[derive(Debug, Clone)]
pub struct PositioningInput {
    pub policy: PositioningPolicy,
    pub snapshot: DemandSnapshot,
    pub supply: Vec<ZoneSupply>,
}
pub fn snapshot(
    policy: PositioningPolicy,
    mode: RuntimeMode,
    now: i64,
    evidence: Vec<ZoneEvidence>,
    previous_flow: FlowWindow,
    current_flow: FlowWindow,
) -> Result<PositioningInput, DomainError> {
    policy.active(mode, now)?;
    if evidence.len() != policy.analysis.zones.len() {
        return Err(DomainError::Internal);
    }
    let mut zones = vec![];
    let mut supply = vec![];
    let mut vehicles = std::collections::HashSet::new();
    let mut sessions = std::collections::HashSet::new();
    let divisor = 1000 * policy.analysis.trips_per_vehicle;
    let target = |n: u32| n.div_ceil(divisor) + policy.analysis.reserve_vehicles_per_zone;
    for (zone, e) in policy.analysis.zones.iter().zip(evidence) {
        if e.supply.candidates.len() > SUPPLY_LIMIT as usize
            || (e.supply.censored && !e.supply.candidates.is_empty())
            || e.supply.candidates.iter().any(|c| {
                !zone.contains(c.coordinate)
                    || c.service_class != policy.analysis.service_class
                    || !vehicles.insert(c.vehicle_id)
                    || !sessions.insert(c.session_id)
            })
        {
            return Err(DomainError::Internal);
        }
        let online = forecast(e.history.map(|r| r.map(|c| c.online)))?;
        let offline = forecast(e.history.map(|r| {
            r.map(|c| {
                c.offline
                    .filter(|c| c.coverage == OfflineCoverage::CompleteRequests)
                    .map(|c| c.count)
            })
        }))?;
        let planning = forecast(e.history.map(|r| r.map(|c| c.value(policy.demand_scope))))?;
        let available = (!e.supply.censored).then_some(e.supply.candidates.len() as u32);
        let forecast_target_vehicles = planning.expected_requests_milli.map(target);
        let backlog = e
            .supply
            .pending_requests
            .map(|n| n.div_ceil(policy.analysis.trips_per_vehicle));
        let target_vehicles = forecast_target_vehicles.zip(backlog).map(|(t, b)| t + b);
        let approved = policy.staging_point(&zone.id).is_some();
        // Conservative: spare supply only above upper target, need only below lower target.
        // Without independent validation or a usable band, no positioning advice.
        let usable = !e.supply.protected
            && !e.supply.censored
            && backlog.is_some()
            && planning.quality_gate_passed;
        let donor = if usable && e.supply.pending_requests == Some(0) {
            available
                .zip(planning.upper_requests_milli)
                .map_or(0, |(a, n)| a.saturating_sub(target(n)))
        } else {
            0
        };
        let recipient = if usable && approved {
            available
                .zip(planning.lower_requests_milli)
                .map_or(0, |(a, n)| {
                    (target(n) + backlog.unwrap_or(0)).saturating_sub(a)
                })
        } else {
            0
        };
        zones.push(ForecastZone {
            zone: zone.clone(),
            previous_online: e.previous_online,
            previous_online_complete: e.previous_online_complete,
            previous_offline: e.previous_offline,
            current_online: e.current_online,
            online,
            offline,
            planning,
            available_vehicles: available,
            supply_censored: e.supply.censored,
            protected: e.supply.protected,
            has_approved_staging: approved,
            pending_requests: e.supply.pending_requests,
            forecast_target_vehicles,
            target_vehicles,
            point_deficit: available
                .zip(target_vehicles)
                .map(|(a, t)| t.saturating_sub(a)),
            conservative_donor_budget: donor,
            conservative_recipient_need: recipient,
        });
        supply.push(e.supply);
    }
    let schedule = schedule(now)?;
    let weekday = OffsetDateTime::from_unix_timestamp(schedule.forecast.start_ms / 1000)
        .map_err(|_| DomainError::Internal)?
        .to_offset(UtcOffset::from_hms(3, 0, 0).map_err(|_| DomainError::Internal)?)
        .weekday();
    let snap = DemandSnapshot {
        schema_version: POSITIONING_SCHEMA,
        policy: policy.reference.clone(),
        runtime_mode: mode,
        graph_sha256: policy.graph_sha256.clone(),
        market: policy.analysis.market.clone(),
        service_class: policy.analysis.service_class,
        demand_scope: policy.demand_scope,
        as_of_ms: now,
        schedule,
        saudi_local_weekday: weekday.to_string(),
        saudi_weekend: matches!(weekday, time::Weekday::Friday | time::Weekday::Saturday),
        external_calendar_used: false,
        zones,
        previous_destination_flows: previous_flow,
        current_destination_flows: current_flow,
        advisory_only: true,
    };
    Ok(PositioningInput {
        policy,
        snapshot: snap,
        supply,
    })
}
/// Check source/target zone against any operator exclusion and active airport
/// pickup/staging circle. The bounding circle deliberately over-excludes.
pub fn protected_zone(
    policy: &PositioningPolicy,
    zone: &Zone,
    airport_circles: &[(Coordinate, u32)],
) -> bool {
    policy.restricted_areas.iter().any(|z| {
        zone.west <= z.east && z.west <= zone.east && zone.south <= z.north && z.south <= zone.north
    }) || airport_circles
        .iter()
        .any(|(p, r)| zone.center().distance_m(*p) <= zone.radius() + f64::from(*r))
}

#[cfg(test)]
mod tests {
    use super::*;
    const NOW: i64 = 1_800_000_012_345;
    #[test]
    fn weekly_baseline_robust_candidate_and_unseen_holdout() {
        // Deliberately constructed synthetic weekly outlier. Test week is never
        // included in validation model selection or residual calibration.
        let samples = [[Some(5), Some(5), Some(5), Some(100), Some(5)]; HISTORY_SLOTS];
        let r = forecast(samples).unwrap();
        assert_eq!(r.method, ForecastMethod::WeeklyMedian);
        assert_eq!(r.validation_baseline.mae_milli, Some(31_667));
        assert_eq!(r.validation_median.mae_milli, Some(0));
        assert_eq!(r.heldout_baseline.mae_milli, Some(19_000));
        assert_eq!(r.heldout_selected.mae_milli, Some(0));
        assert_eq!(r.heldout_band_hits, HISTORY_SLOTS);
        assert!(r.quality_gate_passed);
        assert_eq!(r.expected_requests_milli, Some(5000));
        let mut changed = samples;
        for h in &mut changed {
            h[0] = Some(200);
        }
        let r2 = forecast(changed).unwrap();
        assert_eq!(r2.method, r.method);
        assert_eq!(
            r2.validation_residual_p90_milli,
            r.validation_residual_p90_milli
        );
        assert_eq!(r2.heldout_band_hits, 0);
        assert!(!r2.quality_gate_passed);
        let stable = forecast([[Some(0); HISTORY_WEEKS]; HISTORY_SLOTS]).unwrap();
        assert_eq!(stable.method, ForecastMethod::WeeklyWeightedV1);
        assert_eq!(stable.expected_requests_milli, Some(0));
        assert!(stable.quality_gate_passed);
    }
    #[test]
    fn incomplete_observations_are_not_zero_and_served_is_not_demand() {
        let h = HistoryCount {
            online: Some(4),
            offline: Some(OfflineCount {
                coverage: OfflineCoverage::ServedOnly,
                count: 10,
            }),
        };
        assert_eq!(h.value(DemandScope::OnlineOnly), Some(4));
        assert_eq!(h.value(DemandScope::OnlineAndOffline), None);
        let h = HistoryCount {
            offline: Some(OfflineCount {
                coverage: OfflineCoverage::CompleteRequests,
                count: 10,
            }),
            ..h
        };
        assert_eq!(h.value(DemandScope::OnlineAndOffline), Some(14));
        assert_eq!(
            HistoryCount { online: None, ..h }.value(DemandScope::OnlineAndOffline),
            None
        );
        let f = forecast([[Some(2), None, Some(2), None, None]; HISTORY_SLOTS]).unwrap();
        assert_eq!(f.expected_requests_milli, None);
        assert_eq!(f.validation_residual_p90_milli, None);
        assert!(!f.quality_gate_passed);
    }
    #[test]
    fn only_live_forecast_target_uses_latest_week_and_all_slots_align() {
        let s = historical_starts(NOW).unwrap();
        let target = schedule(NOW).unwrap().forecast.start_ms;
        for (i, row) in s.iter().enumerate() {
            for (j, start) in row.iter().enumerate() {
                assert_eq!(*start % SLOT_MS, 0);
                assert_eq!(
                    target - *start,
                    ((HISTORY_SLOTS - 1 - i) as i64) * SLOT_MS + (j + 1) as i64 * WEEK_MS
                );
            }
        }
        assert!(schedule(NOW)
            .unwrap()
            .local_forecast_start
            .ends_with("+03:00"));
    }
    #[test]
    fn economics_integer_rounding_caps_and_no_guaranteed_margin() {
        let e = Economics {
            fuel_and_vehicle_halalas_per_km: 101,
            driver_time_halalas_per_minute: 61,
            assumed_incremental_trip_margin_halalas: 500,
            max_move_cost_halalas: 300,
            min_net_benefit_halalas: 100,
        };
        assert_eq!(e.cost(1001, 61), Some((165, 335)));
        assert_eq!(e.cost(100_000, 1800), None);
        assert_eq!(e.cost(u32::MAX, u32::MAX), None);
    }
}
