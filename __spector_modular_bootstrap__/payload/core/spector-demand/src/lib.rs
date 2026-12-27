//! Saudi mobility demand planning: observable request counts, coverage-aware
//! weekly seasonal baseline and advisory (never automatic) zone rebalancing.
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use spector_core::{DomainError, RuntimeMode, TenantId};
use spector_fleet::{CandidateQuery, ServiceClass};
use spector_telemetry::Coordinate;
use time::{OffsetDateTime, UtcOffset};

mod market_balance;
pub use market_balance::*;
mod positioning;
pub use positioning::*;

pub const SLOT_MS: i64 = 30 * 60 * 1000;
pub const WEEK_MS: i64 = 7 * 24 * 60 * 60 * 1000;
pub const MAX_ZONES: usize = 16;
pub const MAX_REQUESTS_PER_SLOT: usize = 20_000;
pub const SUPPLY_LIMIT: u32 = spector_telemetry::MAX_NEARBY_CANDIDATES as u32;
pub const MAX_COVERAGE_AGE_MS: i64 = 5 * WEEK_MS;
const MAX_TRANSFER_M: f64 = 10_000.;
const MAX_TRANSFER_VEHICLES: u32 = 50;
const MIN_HISTORY: usize = 3;

fn identifier(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 80
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.:-".contains(&b))
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CoverageRequest {
    pub slot_start_ms: i64,
    /// Operator attestation that every request accepted by the tenant's
    /// integrated intake during this slot has been recorded; no personal data.
    pub evidence_ref: String,
}
impl CoverageRequest {
    pub fn validate(&self, now: i64) -> Result<(), DomainError> {
        if !identifier(&self.evidence_ref)
            || self.slot_start_ms <= 0
            || self.slot_start_ms % SLOT_MS != 0
            || self.slot_start_ms < now.saturating_sub(MAX_COVERAGE_AGE_MS)
            || self
                .slot_start_ms
                .checked_add(SLOT_MS)
                .is_none_or(|end| end > now)
        {
            return Err(DomainError::Invalid("coverage requires a completed aligned 30-minute slot within 35 days and an evidence reference"));
        }
        Ok(())
    }
}
#[derive(Debug, Clone, Serialize)]
pub struct CoverageReceipt {
    pub slot_start_ms: i64,
    pub evidence_ref: String,
    pub recorded_at_ms: i64,
    pub runtime_mode: RuntimeMode,
    pub replayed: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Zone {
    pub id: String,
    pub west: f64,
    pub south: f64,
    pub east: f64,
    pub north: f64,
}
impl Zone {
    pub fn center(&self) -> Coordinate {
        Coordinate {
            lon: (self.west + self.east) / 2.,
            lat: (self.south + self.north) / 2.,
        }
    }
    // Half-open rectangles ensure adjacent zones never double count.
    pub fn contains(&self, c: Coordinate) -> bool {
        c.lon >= self.west && c.lon < self.east && c.lat >= self.south && c.lat < self.north
    }
    fn corners(&self) -> [Coordinate; 4] {
        [
            Coordinate {
                lon: self.west,
                lat: self.south,
            },
            Coordinate {
                lon: self.west,
                lat: self.north,
            },
            Coordinate {
                lon: self.east,
                lat: self.south,
            },
            Coordinate {
                lon: self.east,
                lat: self.north,
            },
        ]
    }
    fn radius(&self) -> f64 {
        // Existing GeoRust WGS84 distance; 10 m conservative margin.
        self.corners()
            .into_iter()
            .map(|c| self.center().distance_m(c))
            .fold(0., f64::max)
            .ceil()
            + 10.
    }
    fn validate(&self) -> Result<(), DomainError> {
        if !identifier(&self.id)
            || self.west >= self.east
            || self.south >= self.north
            || self
                .corners()
                .iter()
                .any(|c| c.validate().is_err() || !c.in_saudi_envelope())
            || self.radius() > 5_000.
            || self.east - self.west < 0.001
            || self.north - self.south < 0.001
        {
            return Err(DomainError::Invalid("zone must be a valid Saudi-envelope rectangle, at least 0.001 degrees on each axis and within 5 km of center"));
        }
        Ok(())
    }
    fn overlaps(&self, o: &Self) -> bool {
        self.west < o.east && o.west < self.east && self.south < o.north && o.south < self.north
    }
    pub fn candidate_query(&self, class: ServiceClass) -> CandidateQuery {
        let c = self.center();
        CandidateQuery {
            lon: c.lon,
            lat: c.lat,
            radius_m: self.radius(),
            fleet_id: None,
            provider_kind: None,
            service_class: Some(class),
            min_seats: 1,
            require_wheelchair_accessible: false,
            limit: 100,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AnalysisRequest {
    /// Operator-defined market label, not a claim about official boundaries.
    pub market: String,
    pub service_class: ServiceClass,
    pub zones: Vec<Zone>,
    /// Explicit planning scenario, not measured vehicle productivity.
    pub trips_per_vehicle: u32,
    pub reserve_vehicles_per_zone: u32,
}
impl AnalysisRequest {
    pub fn validate(&self) -> Result<(), DomainError> {
        if !identifier(&self.market)
            || !(1..=MAX_ZONES).contains(&self.zones.len())
            || !(1..=4).contains(&self.trips_per_vehicle)
            || self.reserve_vehicles_per_zone > 20
        {
            return Err(DomainError::Invalid(
                "1..16 zones, trips per vehicle 1..4 and reserve 0..20 required",
            ));
        }
        for (i, z) in self.zones.iter().enumerate() {
            z.validate()?;
            if self.zones[..i]
                .iter()
                .any(|o| o.id == z.id || o.overlaps(z))
            {
                return Err(DomainError::Invalid(
                    "zone ids must be unique and rectangles must not overlap",
                ));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct Window {
    pub start_ms: i64,
    pub end_ms: i64,
}
#[derive(Debug, Clone, Serialize)]
pub struct Schedule {
    pub previous: Window,
    pub current_observed: Window,
    pub forecast: Window,
    /// Latest comparable Saudi weekday/time slot first.
    pub comparable: [Window; 4],
    pub local_forecast_start: String,
}
pub fn schedule(now: i64) -> Result<Schedule, DomainError> {
    if now <= MAX_COVERAGE_AGE_MS {
        return Err(DomainError::Invalid("invalid analysis clock"));
    }
    let start = now.div_euclid(SLOT_MS) * SLOT_MS;
    let target = start.checked_add(SLOT_MS).ok_or(DomainError::Internal)?;
    let window = |s: i64| Window {
        start_ms: s,
        end_ms: s + SLOT_MS,
    };
    let end = target.checked_add(SLOT_MS).ok_or(DomainError::Internal)?;
    let local = OffsetDateTime::from_unix_timestamp(target / 1000)
        .map_err(|_| DomainError::Internal)?
        .to_offset(UtcOffset::from_hms(3, 0, 0).map_err(|_| DomainError::Internal)?)
        .format(&time::format_description::well_known::Rfc3339)
        .map_err(|_| DomainError::Internal)?;
    Ok(Schedule {
        previous: window(start - SLOT_MS),
        current_observed: Window {
            start_ms: start,
            end_ms: now,
        },
        forecast: Window {
            start_ms: target,
            end_ms: end,
        },
        comparable: std::array::from_fn(|i| window(target - (i as i64 + 1) * WEEK_MS)),
        local_forecast_start: local,
    })
}

/// Counts are accepted only from the tenant-scoped trusted storage adapter.
#[derive(Debug, Clone, Copy)]
pub struct ZoneInput {
    pub previous_requests: u32,
    pub previous_complete: bool,
    pub current_requests: u32,
    /// None = incomplete/unattested data, Some(0) = attested zero requests.
    pub comparable_requests: [Option<u32>; 4],
    pub available_vehicles: Option<u32>,
    pub supply_censored: bool,
}
#[derive(Debug, Clone, Serialize)]
pub struct ZoneAnalysis {
    pub zone: Zone,
    pub previous_requests: u32,
    pub previous_complete: bool,
    pub current_requests: u32,
    pub comparable_requests: [Option<u32>; 4],
    pub comparable_slots: usize,
    /// Recency-weighted mean, rounded to nearest thousandth of a trip.
    pub expected_requests_milli: Option<u32>,
    pub observed_min_requests: Option<u32>,
    pub observed_max_requests: Option<u32>,
    pub available_vehicles: Option<u32>,
    pub supply_censored: bool,
    pub target_vehicles: Option<u32>,
    pub deficit_vehicles: Option<u32>,
    pub surplus_vehicles: Option<u32>,
    pub projected_remaining_deficit: Option<u32>,
}
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Transfer {
    pub from_zone: String,
    pub to_zone: String,
    pub vehicle_count: u32,
    /// WGS84 centroid proximity, not a routed road distance or travel time.
    pub centroid_distance_m: u32,
}
#[derive(Debug, Clone, Serialize)]
pub struct Analysis {
    pub schema_version: u32,
    pub runtime_mode: RuntimeMode,
    pub as_of_ms: i64,
    pub market: String,
    pub service_class: ServiceClass,
    pub method: &'static str,
    pub schedule: Schedule,
    pub trips_per_vehicle: u32,
    pub reserve_vehicles_per_zone: u32,
    pub zones: Vec<ZoneAnalysis>,
    pub advisory_transfers: Vec<Transfer>,
    pub advisory_only: bool,
}
pub fn analyze(
    req: AnalysisRequest,
    mode: RuntimeMode,
    now: i64,
    inputs: Vec<ZoneInput>,
) -> Result<Analysis, DomainError> {
    req.validate()?;
    let schedule = schedule(now)?;
    if inputs.len() != req.zones.len() {
        return Err(DomainError::Internal);
    }
    let mut zones = Vec::with_capacity(inputs.len());
    for (zone, input) in req.zones.into_iter().zip(inputs) {
        if [Some(input.previous_requests), Some(input.current_requests)]
            .into_iter()
            .chain(input.comparable_requests)
            .flatten()
            .any(|n| n as usize > MAX_REQUESTS_PER_SLOT)
            || input.available_vehicles.is_some_and(|n| n > SUPPLY_LIMIT)
        {
            return Err(DomainError::Internal);
        }
        let count = input.comparable_requests.iter().flatten().count();
        let (mut total, mut weights) = (0u64, 0u64);
        for (i, n) in input.comparable_requests.iter().enumerate() {
            if let Some(n) = n {
                let w = 4 - i as u64;
                total += u64::from(*n) * w;
                weights += w;
            }
        }
        let (expected, target) = if count >= MIN_HISTORY {
            // Exact integer arithmetic: compute target directly from unrounded mean.
            let milli = ((total * 1000 + weights / 2) / weights) as u32;
            let target = total.div_ceil(weights * u64::from(req.trips_per_vehicle)) as u32
                + req.reserve_vehicles_per_zone;
            (Some(milli), Some(target))
        } else {
            (None, None)
        };
        let balance = if input.supply_censored {
            None
        } else {
            target.zip(input.available_vehicles)
        };
        let deficit = balance.map(|(t, a)| t.saturating_sub(a));
        let surplus = balance.map(|(t, a)| a.saturating_sub(t));
        zones.push(ZoneAnalysis {
            zone,
            previous_requests: input.previous_requests,
            previous_complete: input.previous_complete,
            current_requests: input.current_requests,
            comparable_requests: input.comparable_requests,
            comparable_slots: count,
            expected_requests_milli: expected,
            observed_min_requests: input.comparable_requests.iter().flatten().copied().min(),
            observed_max_requests: input.comparable_requests.iter().flatten().copied().max(),
            available_vehicles: input.available_vehicles,
            supply_censored: input.supply_censored,
            target_vehicles: target,
            deficit_vehicles: deficit,
            surplus_vehicles: surplus,
            projected_remaining_deficit: deficit,
        });
    }
    // Explicit bounded planning heuristic: nearest donor/recipient pair first.
    // No routing or driver placement is invented. Stable tie-break by zone id.
    let mut pairs = Vec::new();
    for (i, from) in zones.iter().enumerate() {
        if from.surplus_vehicles.unwrap_or(0) == 0 {
            continue;
        }
        for (j, to) in zones.iter().enumerate() {
            if to.deficit_vehicles.unwrap_or(0) == 0 {
                continue;
            }
            let d = from.zone.center().distance_m(to.zone.center());
            if d <= MAX_TRANSFER_M {
                pairs.push((d, i, j));
            }
        }
    }
    pairs.sort_by(|a, b| {
        a.0.total_cmp(&b.0)
            .then(zones[a.1].zone.id.cmp(&zones[b.1].zone.id))
            .then(zones[a.2].zone.id.cmp(&zones[b.2].zone.id))
    });
    let mut donors: Vec<_> = zones
        .iter()
        .map(|z| z.surplus_vehicles.unwrap_or(0))
        .collect();
    let mut transfers = Vec::new();
    let mut budget = MAX_TRANSFER_VEHICLES;
    for (distance, i, j) in pairs {
        let n = donors[i]
            .min(zones[j].projected_remaining_deficit.unwrap_or(0))
            .min(budget);
        if n == 0 {
            continue;
        }
        donors[i] -= n;
        budget -= n;
        zones[j].projected_remaining_deficit = zones[j].projected_remaining_deficit.map(|v| v - n);
        transfers.push(Transfer {
            from_zone: zones[i].zone.id.clone(),
            to_zone: zones[j].zone.id.clone(),
            vehicle_count: n,
            centroid_distance_m: distance.ceil() as u32,
        });
    }
    Ok(Analysis {
        schema_version: 1,
        runtime_mode: mode,
        as_of_ms: now,
        market: req.market,
        service_class: req.service_class,
        method: "weekly_recency_weighted_v1",
        schedule,
        trips_per_vehicle: req.trips_per_vehicle,
        reserve_vehicles_per_zone: req.reserve_vehicles_per_zone,
        zones,
        advisory_transfers: transfers,
        advisory_only: true,
    })
}

#[async_trait]
pub trait DemandStore: Send + Sync + 'static {
    async fn demand_coverage(
        &self,
        tenant: TenantId,
        req: CoverageRequest,
        mode: RuntimeMode,
    ) -> Result<CoverageReceipt, DomainError>;
    async fn demand_analysis(
        &self,
        tenant: TenantId,
        req: AnalysisRequest,
        mode: RuntimeMode,
    ) -> Result<Analysis, DomainError>;
    async fn positioning_publish(
        &self,
        tenant: TenantId,
        policy: PositioningPolicy,
        mode: RuntimeMode,
    ) -> Result<PolicyReceipt, DomainError>;
    async fn positioning_offline(
        &self,
        tenant: TenantId,
        observation: OfflineObservation,
        mode: RuntimeMode,
    ) -> Result<OfflineReceipt, DomainError>;
    async fn positioning_input(
        &self,
        tenant: TenantId,
        reference: PolicyRef,
        mode: RuntimeMode,
    ) -> Result<PositioningInput, DomainError>;
    async fn positioning_supply(
        &self,
        tenant: TenantId,
        reference: PolicyRef,
        mode: RuntimeMode,
    ) -> Result<(i64, PositioningPolicy, Vec<ZoneSupply>), DomainError>;
    /// A fresh consistent market view, independent of the historical forecast.
    async fn market_balance_input(
        &self,
        _tenant: TenantId,
        _reference: PolicyRef,
        _mode: RuntimeMode,
    ) -> Result<MarketBalanceInput, DomainError> {
        Err(DomainError::Unavailable)
    }
    async fn demand_ready(&self) -> Result<(), DomainError>;
}

#[cfg(test)]
mod tests {
    use super::*;
    const NOW: i64 = 1_800_000_012_345;
    fn request() -> AnalysisRequest {
        AnalysisRequest {
            market: "riyadh-demo".into(),
            service_class: ServiceClass::Comfort,
            zones: vec![
                Zone {
                    id: "west".into(),
                    west: 46.65,
                    east: 46.67,
                    south: 24.69,
                    north: 24.71,
                },
                Zone {
                    id: "east".into(),
                    west: 46.67,
                    east: 46.69,
                    south: 24.69,
                    north: 24.71,
                },
            ],
            trips_per_vehicle: 1,
            reserve_vehicles_per_zone: 1,
        }
    }
    fn input(history: [Option<u32>; 4], supply: u32) -> ZoneInput {
        ZoneInput {
            previous_requests: 1,
            previous_complete: false,
            current_requests: 2,
            comparable_requests: history,
            available_vehicles: Some(supply),
            supply_censored: false,
        }
    }
    #[test]
    fn next_slot_saudi_time_and_week_alignment() {
        let s = schedule(NOW).unwrap();
        assert_eq!(s.forecast.start_ms % SLOT_MS, 0);
        assert!(s.forecast.start_ms > NOW);
        assert_eq!(s.current_observed.end_ms, NOW);
        assert_eq!(s.previous.end_ms, s.current_observed.start_ms);
        for (i, w) in s.comparable.iter().enumerate() {
            assert_eq!(s.forecast.start_ms - w.start_ms, (i as i64 + 1) * WEEK_MS);
        }
        assert!(s.local_forecast_start.ends_with("+03:00"));
        assert!(schedule(i64::MAX).is_err());
    }
    #[test]
    fn half_open_zones_and_validation() {
        let mut r = request();
        r.validate().unwrap();
        let point = Coordinate {
            lon: 46.67,
            lat: 24.7,
        };
        assert!(!r.zones[0].contains(point));
        assert!(r.zones[1].contains(point));
        r.zones[1].west = 46.66;
        assert!(r.validate().is_err());
        r.zones[1].west = 46.67;
        r.zones[1].id = "west".into();
        assert!(r.validate().is_err());
        r.zones[1].id = "east".into();
        r.zones[1].north = 90.;
        assert!(r.validate().is_err());
    }
    #[test]
    fn missing_is_not_zero_and_weights_are_exact() {
        let r = analyze(
            request(),
            RuntimeMode::Sandbox,
            NOW,
            vec![
                input([Some(0), Some(0), None, Some(0)], 10),
                input([Some(10), None, Some(10), None], 0),
            ],
        )
        .unwrap();
        assert_eq!(r.zones[0].expected_requests_milli, Some(0));
        assert_eq!(r.zones[0].target_vehicles, Some(1));
        assert_eq!(r.zones[1].expected_requests_milli, None);
        assert!(r.advisory_transfers.is_empty());
        let r = analyze(
            request(),
            RuntimeMode::Sandbox,
            NOW,
            vec![
                input([Some(4), Some(3), Some(2), Some(1)], 10),
                input([Some(1); 4], 0),
            ],
        )
        .unwrap();
        assert_eq!(r.zones[0].expected_requests_milli, Some(3000));
        assert_eq!(r.zones[0].target_vehicles, Some(4));
        assert_eq!(r.advisory_transfers[0].vehicle_count, 2);
        assert_eq!(r.zones[1].projected_remaining_deficit, Some(0));
    }
    #[test]
    fn supply_censor_suppresses_recommendations() {
        let mut a = input([Some(0); 4], 50);
        a.supply_censored = true;
        let r = analyze(
            request(),
            RuntimeMode::Sandbox,
            NOW,
            vec![a, input([Some(20); 4], 0)],
        )
        .unwrap();
        assert_eq!(r.zones[0].surplus_vehicles, None);
        assert!(r.advisory_transfers.is_empty());
    }
    #[test]
    fn transfer_cap_reserve_and_determinism() {
        let mut req = request();
        req.trips_per_vehicle = 2;
        let evidence = vec![input([Some(0); 4], 100), input([Some(200); 4], 0)];
        let r = analyze(req.clone(), RuntimeMode::Sandbox, NOW, evidence.clone()).unwrap();
        assert_eq!(r.advisory_transfers[0].vehicle_count, 50);
        assert_eq!(r.zones[0].surplus_vehicles, Some(99));
        assert_eq!(r.zones[1].projected_remaining_deficit, Some(51));
        assert_eq!(
            r.advisory_transfers,
            analyze(req, RuntimeMode::Sandbox, NOW, evidence)
                .unwrap()
                .advisory_transfers
        );
    }
    #[test]
    fn coverage_rejects_future_partial_misaligned_stale_and_bad_reference() {
        let start = schedule(NOW).unwrap().previous.start_ms;
        let mut r = CoverageRequest {
            slot_start_ms: start,
            evidence_ref: "intake:batch-1".into(),
        };
        assert!(r.validate(NOW).is_ok());
        r.slot_start_ms = start + SLOT_MS;
        assert!(r.validate(NOW).is_err());
        r.slot_start_ms = start + 1;
        assert!(r.validate(NOW).is_err());
        r.slot_start_ms = start - 6 * WEEK_MS;
        assert!(r.validate(NOW).is_err());
        r.slot_start_ms = start;
        r.evidence_ref = "personal data".into();
        assert!(r.validate(NOW).is_err());
    }
}
