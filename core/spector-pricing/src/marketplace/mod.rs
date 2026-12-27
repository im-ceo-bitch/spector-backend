//! CORE-07.2: bounded, cohort-level pricing shadow decisions. Only the
//! canonical fare engine calculates money; no tariff, quote, or trip mutation.
use super::*;
use spector_core::contracts::{valid_utc_ms, RouteEvaluation, Sha256Hex, TrafficValidity};
mod elasticity;
pub use elasticity::*;
mod driver_supply;
pub use driver_supply::*;

pub const DYNAMIC_PRICING_SCHEMA: u32 = 1;
pub const DYNAMIC_PRICING_CAPABILITY: &str = "dynamic_pricing_shadow_v1";
const DAY_MS: i64 = 86_400_000;
const HORIZON_MS: i64 = 300_000;
const BALANCE_TTL_MS: i64 = 5_000;
const MAX_CANDIDATES: usize = 61;

fn valid_window(from: i64, until: i64, max: i64) -> bool {
    valid_utc_ms(from)
        && valid_utc_ms(until)
        && until
            .checked_sub(from)
            .is_some_and(|x| (1..=max).contains(&x))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PricingScope {
    pub tenant: TenantId,
    pub market: Market,
    pub market_label: String,
    pub zone_id: String,
    pub service_class: ServiceClass,
    pub graph_sha256: Sha256Hex,
    pub balance_policy_id: String,
    pub balance_policy_version: u32,
    pub tariff_id: Uuid,
    pub tariff_version: u32,
    /// One comparable gross-fare cohort; no aggregation across overlapping cohorts.
    pub cohort_id: String,
    pub reference_gross_halalas: u64,
}
impl PricingScope {
    fn valid(&self) -> bool {
        !self.tenant.as_uuid().is_nil()
            && !self.tariff_id.is_nil()
            && self.tariff_version > 0
            && self.balance_policy_version > 0
            && self.market != Market::SaudiNational
            && [
                &self.market_label,
                &self.zone_id,
                &self.balance_policy_id,
                &self.cohort_id,
            ]
            .into_iter()
            .all(|x| opaque_ref(x))
            && (1..=20_000_000).contains(&self.reference_gross_halalas)
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ZoneBounds {
    pub min_lon: f64,
    pub min_lat: f64,
    pub max_lon: f64,
    pub max_lat: f64,
}
impl ZoneBounds {
    fn contains(self, p: Coordinate) -> bool {
        let a = Coordinate {
            lon: self.min_lon,
            lat: self.min_lat,
        };
        let b = Coordinate {
            lon: self.max_lon,
            lat: self.max_lat,
        };
        a.in_saudi_envelope()
            && b.in_saudi_envelope()
            && p.in_saudi_envelope()
            && self.min_lon < self.max_lon
            && self.min_lat < self.max_lat
            && (self.min_lon..self.max_lon).contains(&p.lon)
            && (self.min_lat..self.max_lat).contains(&p.lat)
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BalanceStatus {
    Ready,
    PartialRouteEvidence,
    PoolCensored,
    RouteBudget,
    GraphUnavailable,
    GraphChanged,
    EvidenceChanged,
    Expired,
}
/// Trusted projection of one CORE-07.1 zone, 300-second horizon and global
/// exclusive matches. Optional fields preserve unknown rather than zero.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PricingBalance {
    pub schema_version: u32,
    pub scope: PricingScope,
    pub mode: RuntimeMode,
    pub status: BalanceStatus,
    pub zone: ZoneBounds,
    pub as_of_ms: i64,
    pub rechecked_at_ms: Option<i64>,
    pub valid_until_ms: Option<i64>,
    pub horizon_seconds: u32,
    pub protected: bool,
    pub approved_probe: bool,
    pub idle_census_censored: bool,
    pub open_online_requests: Option<u32>,
    pub local_modeled_unmatched_exact: Option<u32>,
    pub local_probe_reachable: Option<u32>,
    pub global_exclusive_matches: Option<u32>,
    pub global_modeled_unmatched_exact: Option<u32>,
    pub global_eligible_pool: Option<u32>,
    pub uncertain_cells: u32,
    pub static_baseline_cells: u32,
    pub mixed_traffic_cells: u32,
    pub route_evaluation: Option<RouteEvaluation>,
}

/// New quote opportunities in the next five minutes, in milli-exposures.
/// Must exclude already pending requests; not a forecast of already accepted trips.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuoteExposureForecast {
    pub scope: PricingScope,
    pub source: PolicySource,
    pub evidence_ref: String,
    pub as_of_ms: i64,
    pub horizon_end_ms: i64,
    pub new_exposures_milli: Range,
    /// Held-out rolling five-minute cohort windows (not training samples).
    pub heldout_windows: u32,
    pub model_mae_milli: u32,
    pub naive_mae_milli: u32,
}
impl QuoteExposureForecast {
    fn valid(&self, mode: RuntimeMode, now: i64) -> bool {
        self.scope.valid()
            && opaque_ref(&self.evidence_ref)
            && intelligence::check_source(self.source, mode).is_ok()
            && valid_window(self.as_of_ms, self.horizon_end_ms, HORIZON_MS)
            && self.horizon_end_ms - self.as_of_ms == HORIZON_MS
            && (0..=BALANCE_TTL_MS).contains(&now.saturating_sub(self.as_of_ms))
            && self.new_exposures_milli.valid(1_000_000)
            && (mode == RuntimeMode::Sandbox
                || (self.heldout_windows >= 48
                    && self.naive_mae_milli > 0
                    && self.model_mae_milli < self.naive_mae_milli))
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DynamicPricingPolicy {
    pub schema_version: u32,
    pub id: String,
    pub version: u32,
    pub scope: PricingScope,
    pub source: PolicySource,
    pub approval_ref: String,
    pub valid_from_ms: i64,
    pub valid_until_ms: i64,
    pub min_factor_bps: u32,
    pub max_factor_bps: u32,
    pub grid_step_bps: u32,
    pub max_change_bps: u32,
    pub cooldown_ms: u32,
    /// Baseline accepted exposures / remaining probe capacity, basis points.
    pub surplus_below_bps: u32,
    pub scarcity_above_bps: u32,
    pub min_served_retention_bps: u32,
    pub min_conversion_retention_bps: u32,
    pub min_supplier_retention_bps: u32,
    pub min_gain_millihalalas: u64,
    pub platform_variable_cost_halalas: u64,
    pub supplier_floor_halalas: u64,
    pub allow_static_sandbox: bool,
}
impl DynamicPricingPolicy {
    fn valid(&self, mode: RuntimeMode, now: i64) -> bool {
        self.schema_version == DYNAMIC_PRICING_SCHEMA
            && self.version > 0
            && opaque_ref(&self.id)
            && opaque_ref(&self.approval_ref)
            && self.scope.valid()
            && intelligence::check_source(self.source, mode).is_ok()
            && valid_window(self.valid_from_ms, self.valid_until_ms, 90 * DAY_MS)
            && (self.valid_from_ms..self.valid_until_ms).contains(&now)
            && (7_000..=10_000).contains(&self.min_factor_bps)
            && (10_000..=20_000).contains(&self.max_factor_bps)
            && (250..=2_000).contains(&self.grid_step_bps)
            && (self.grid_step_bps..=3_000).contains(&self.max_change_bps)
            && (5_000..=300_000).contains(&self.cooldown_ms)
            && (1_000..=9_000).contains(&self.surplus_below_bps)
            && (11_000..=50_000).contains(&self.scarcity_above_bps)
            && (9_000..=10_000).contains(&self.min_served_retention_bps)
            && (7_000..=10_000).contains(&self.min_conversion_retention_bps)
            && (9_000..=10_000).contains(&self.min_supplier_retention_bps)
            && (1..=10_000_000_000).contains(&self.min_gain_millihalalas)
            && self.platform_variable_cost_halalas <= MAX_HALALAS
            && (1..=MAX_HALALAS).contains(&self.supplier_floor_halalas)
            && (mode == RuntimeMode::Sandbox || !self.allow_static_sandbox)
    }
}
/// Server-owned previous recommendation, not a client or operator price override.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreviousRecommendation {
    pub scope: PricingScope,
    pub policy_id: String,
    pub policy_version: u32,
    pub factor_bps: u32,
    pub changed_at_ms: i64,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PricingReason {
    RecommendedDiscount,
    RecommendedUplift,
    InvalidPolicy,
    TariffNotEligible,
    ScopeMismatch,
    ProtectedZone,
    IncompleteBalance,
    StaleBalance,
    TrafficInsufficient,
    NoRemainingCapacity,
    ForecastUnavailable,
    ElasticityUnavailable,
    ReferenceFareMismatch,
    InvalidPrevious,
    Balanced,
    NoRobustImprovement,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pressure {
    Surplus,
    Scarcity,
    Balanced,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PricingTrafficBasis {
    LiveFleetProbes,
    SandboxStaticOrMixed,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Projection {
    pub conversion_ppm: u32,
    pub accepted_milli: u64,
    pub served_milli: u64,
    pub unserved_milli: u64,
    pub platform_contribution_millihalalas: i64,
    pub supplier_proceeds_millihalalas: u64,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CandidateScenario {
    pub factor_bps: u32,
    pub fare: Breakdown,
    pub central: Projection,
    pub worst_gain_millihalalas: i64,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PricingDecision {
    pub schema_version: u32,
    pub scope: PricingScope,
    pub mode: RuntimeMode,
    pub policy_id: String,
    pub policy_version: u32,
    pub evaluated_at_ms: i64,
    pub valid_until_ms: Option<i64>,
    pub advisory_only: bool,
    pub binding: bool,
    pub automatic_price_adjustment: bool,
    pub reason: PricingReason,
    pub pressure: Option<Pressure>,
    pub remaining_probe_capacity_lower_bound: Option<u32>,
    pub model: Option<ElasticityModel>,
    pub traffic_basis: Option<PricingTrafficBasis>,
    pub forecast_exposures_milli: Option<Range>,
    pub forecast_ref: Option<String>,
    pub elasticity_ref: Option<String>,
    pub balance_as_of_ms: Option<i64>,
    pub evaluated_candidates: u32,
    pub baseline: Option<CandidateScenario>,
    pub selected: Option<CandidateScenario>,
}
fn retained(value: u64, baseline: u64, bps: u32) -> bool {
    u128::from(value) * 10_000 >= u128::from(baseline) * u128::from(bps)
}
fn projection(
    fare: &Breakdown,
    p: &DynamicPricingPolicy,
    exposures: u32,
    conversion: u32,
    capacity: u32,
) -> Projection {
    let accepted = (u64::from(exposures) * u64::from(conversion) + 500_000) / 1_000_000;
    let served = accepted.min(u64::from(capacity) * 1_000);
    let per_trip =
        fare.indicative_platform_halalas as i64 - p.platform_variable_cost_halalas as i64;
    Projection {
        conversion_ppm: conversion,
        accepted_milli: accepted,
        served_milli: served,
        unserved_milli: accepted - served,
        platform_contribution_millihalalas: served as i64 * per_trip,
        supplier_proceeds_millihalalas: served * fare.indicative_supplier_halalas,
    }
}
fn candidate_fare(
    t: &Tariff,
    base: &Breakdown,
    e: &Evidence,
    p: &DynamicPricingPolicy,
    mode: RuntimeMode,
    now: i64,
    factor: u32,
) -> Option<Breakdown> {
    let mut tariff = t.clone();
    if factor < 10_000 {
        let transport = base.base_halalas + base.distance_halalas + base.time_halalas;
        let discount = rounded(transport, u64::from(10_000 - factor), BPS).ok()?;
        tariff.fixed_discount_halalas = tariff.fixed_discount_halalas.checked_add(discount)?;
    } else if factor > 10_000 {
        tariff.multiplier_bps = factor;
        tariff.terms.as_mut()?.adjustment = Some(AdjustmentAuthorization {
            reason_code: "marketplace-shadow".into(),
            approval_ref: p.approval_ref.clone(),
        });
    }
    calculate(&tariff, mode, e.distance_m, e.driving_seconds, now).ok()
}

fn balance_counts(
    b: &PricingBalance,
    e: &Evidence,
    p: &DynamicPricingPolicy,
    mode: RuntimeMode,
    now: i64,
) -> Result<(u32, u32, i64, u32), PricingReason> {
    use PricingReason::*;
    if b.scope != p.scope || b.mode != mode {
        return Err(ScopeMismatch);
    }
    if b.protected {
        return Err(ProtectedZone);
    }
    if b.schema_version != 1
        || b.status != BalanceStatus::Ready
        || !b.approved_probe
        || b.idle_census_censored
        || b.uncertain_cells != 0
        || b.horizon_seconds != 300
        || !b.zone.contains(e.origin)
        || !e.snaps.as_ref().is_some_and(|s| b.zone.contains(s.origin))
    {
        return Err(IncompleteBalance);
    }
    let (Some(rechecked), Some(until)) = (b.rechecked_at_ms, b.valid_until_ms) else {
        return Err(StaleBalance);
    };
    if !valid_window(b.as_of_ms, until, BALANCE_TTL_MS)
        || !(b.as_of_ms..=now).contains(&rechecked)
        || now >= until
        || rechecked >= until
    {
        return Err(StaleBalance);
    }
    let (
        Some(open),
        Some(unmatched),
        Some(probe),
        Some(matches),
        Some(global_unmatched),
        Some(pool),
    ) = (
        b.open_online_requests,
        b.local_modeled_unmatched_exact,
        b.local_probe_reachable,
        b.global_exclusive_matches,
        b.global_modeled_unmatched_exact,
        b.global_eligible_pool,
    )
    else {
        return Err(IncompleteBalance);
    };
    if pool > 128
        || open > 32
        || matches > pool
        || probe > pool
        || unmatched > open
        || unmatched > global_unmatched
        || global_unmatched > 32
        || matches + global_unmatched > 32
        || open > matches + global_unmatched
        || open - unmatched > matches
    {
        return Err(IncompleteBalance);
    }
    Ok((probe.saturating_sub(matches), global_unmatched, until, pool))
}

fn capacity(
    b: &PricingBalance,
    e: &Evidence,
    p: &DynamicPricingPolicy,
    mode: RuntimeMode,
    now: i64,
) -> Result<(u32, u32, i64, PricingTrafficBasis), PricingReason> {
    use PricingReason::*;
    let (remaining, global_unmatched, until, _) = balance_counts(b, e, p, mode, now)?;
    // No cars: never raise prices assuming new drivers will appear.
    if remaining == 0 {
        return Err(NoRemainingCapacity);
    }
    let (traffic_until, basis) = balance_traffic(b, e, p, mode, now, until)?;
    Ok((remaining, global_unmatched, traffic_until, basis))
}

fn balance_traffic(
    b: &PricingBalance,
    e: &Evidence,
    p: &DynamicPricingPolicy,
    mode: RuntimeMode,
    now: i64,
    until: i64,
) -> Result<(i64, PricingTrafficBasis), PricingReason> {
    use PricingReason::*;
    let Some(route) = &b.route_evaluation else {
        return Err(TrafficInsufficient);
    };
    if route
        .require(
            &p.scope.graph_sha256,
            spector_eta::POLICY,
            spector_eta::SCHEMA,
        )
        .is_err()
        || !(b.as_of_ms..until).contains(&route.evaluated_at_ms)
        || route.evaluated_at_ms > now
    {
        return Err(TrafficInsufficient);
    }
    let traffic_until = if route.traffic_status == TrafficValidity::Fresh {
        route
            .traffic_window
            .as_ref()
            .ok_or(TrafficInsufficient)?
            .expires_at_ms
    } else {
        until
    };
    // The fare route and balance must refer to the same traffic generation,
    // including explicit absence. Even sandbox cannot mix generations.
    let actual_traffic_matches = match (&route.traffic_status, &route.traffic_window) {
        (TrafficValidity::Fresh, Some(w)) => {
            e.traffic_status == SnapshotStatus::Fresh
                && e.traffic_as_of_ms == Some(w.as_of_ms)
                && (w.as_of_ms..w.expires_at_ms).contains(&e.evaluated_at_ms)
                && now < w.expires_at_ms
        }
        (TrafficValidity::Expired, Some(w)) => {
            e.traffic_status == SnapshotStatus::Expired
                && e.traffic_as_of_ms == Some(w.as_of_ms)
                && e.evaluated_at_ms >= w.expires_at_ms
        }
        (TrafficValidity::Missing, None) => {
            e.traffic_status == SnapshotStatus::Missing && e.traffic_as_of_ms.is_none()
        }
        _ => false,
    };
    let has_live_coverage = route.traffic_status == TrafficValidity::Fresh
        && b.static_baseline_cells == 0
        && b.mixed_traffic_cells == 0
        && e.estimate_basis == EstimateBasis::FleetProbes;
    if !(actual_traffic_matches
        && (has_live_coverage || (mode == RuntimeMode::Sandbox && p.allow_static_sandbox)))
    {
        return Err(TrafficInsufficient);
    }
    // Competing unmatched online demand anywhere in the policy union inhibits
    // discounts, even if this zone has no unmatched request itself.
    Ok((
        until.min(traffic_until),
        if has_live_coverage {
            PricingTrafficBasis::LiveFleetProbes
        } else {
            PricingTrafficBasis::SandboxStaticOrMixed
        },
    ))
}

#[derive(Clone, Copy)]
pub struct DynamicPricingInput<'a> {
    pub policy: &'a DynamicPricingPolicy,
    pub tariff: &'a Tariff,
    pub route: &'a Evidence,
    pub balance: &'a PricingBalance,
    pub forecast: &'a QuoteExposureForecast,
    pub elasticity: &'a ElasticityEvidence,
    pub previous: Option<&'a PreviousRecommendation>,
    pub tenant: TenantId,
    pub mode: RuntimeMode,
    pub now_ms: i64,
}

/// Pure shadow evaluation. Bounded (at most 61 candidates * 27 sensitivity
/// cases); never accesses storage or writes prices. Neutral fallback is a
/// decision not to apply dynamic pricing, not a replacement binding quote.
pub fn dynamic_price(input: DynamicPricingInput<'_>) -> PricingDecision {
    let DynamicPricingInput {
        policy: p,
        tariff: t,
        route: e,
        balance: b,
        forecast: f,
        elasticity,
        previous,
        tenant,
        mode,
        now_ms: now,
    } = input;
    let mut d = PricingDecision {
        schema_version: DYNAMIC_PRICING_SCHEMA,
        scope: p.scope.clone(),
        mode,
        policy_id: p.id.clone(),
        policy_version: p.version,
        evaluated_at_ms: now,
        valid_until_ms: None,
        advisory_only: true,
        binding: false,
        automatic_price_adjustment: false,
        reason: PricingReason::InvalidPolicy,
        pressure: None,
        remaining_probe_capacity_lower_bound: None,
        model: None,
        traffic_basis: None,
        forecast_exposures_milli: None,
        forecast_ref: None,
        elasticity_ref: None,
        balance_as_of_ms: None,
        evaluated_candidates: 0,
        baseline: None,
        selected: None,
    };
    if !p.valid(mode, now) {
        return d;
    }
    if tenant != p.scope.tenant
        || t.id != p.scope.tariff_id
        || t.version != p.scope.tariff_version
        || t.market != p.scope.market
        || t.service_class != p.scope.service_class
        || t.graph_sha256 != p.scope.graph_sha256.as_str()
        || e.graph_sha256 != t.graph_sha256
        || f.scope != p.scope
        || elasticity.scope != p.scope
    {
        d.reason = PricingReason::ScopeMismatch;
        return d;
    }
    d.reason = PricingReason::TariffNotEligible;
    let Some(terms) = &t.terms else {
        return d;
    };
    if t.kind != FareKind::AppUpfront
        || t.multiplier_bps != 10_000
        || t.fixed_discount_halalas != 0
        || !matches!(terms.scope, FareScope::Local { .. })
        || terms.price_model != PriceModel::DistanceTime
        || terms.match_route(e).is_err()
        || intelligence::check_source(t.source, mode).is_err()
        || (t.avoid_tolls && e.uses_toll_road)
        || e.distance_m == 0
        || e.driving_seconds == 0
        || e.estimate_basis == EstimateBasis::NoRoadTravel
        || !valid_utc_ms(e.evaluated_at_ms)
        || !(0..=EVIDENCE_TTL_MS).contains(&now.saturating_sub(e.evaluated_at_ms))
    {
        return d;
    }
    let Ok(base) = calculate(t, mode, e.distance_m, e.driving_seconds, now) else {
        return d;
    };
    if base.total_halalas != p.scope.reference_gross_halalas {
        d.reason = PricingReason::ReferenceFareMismatch;
        return d;
    }
    let (remaining, unmatched, until, traffic_basis) = match capacity(b, e, p, mode, now) {
        Ok(v) => v,
        Err(reason) => {
            d.reason = reason;
            return d;
        }
    };
    d.remaining_probe_capacity_lower_bound = Some(remaining);
    d.traffic_basis = Some(traffic_basis);
    d.balance_as_of_ms = Some(b.as_of_ms);
    if !f.valid(mode, now) || f.as_of_ms.abs_diff(b.as_of_ms) > 1_000 {
        d.reason = PricingReason::ForecastUnavailable;
        return d;
    }
    let Some(model) = estimate_elasticity(elasticity, mode, now) else {
        d.reason = PricingReason::ElasticityUnavailable;
        return d;
    };
    d.forecast_ref = Some(f.evidence_ref.clone());
    d.forecast_exposures_milli = Some(f.new_exposures_milli);
    d.elasticity_ref = Some(elasticity.evidence_ref.clone());
    d.model = Some(model.clone());
    let baseline = |exposures, conversion| projection(&base, p, exposures, conversion, remaining);
    let central = baseline(
        f.new_exposures_milli.central,
        model.control_conversion_ppm.central,
    );
    d.baseline = Some(CandidateScenario {
        factor_bps: 10_000,
        fare: base.clone(),
        central,
        worst_gain_millihalalas: 0,
    });
    d.selected = d.baseline.clone();
    d.valid_until_ms = Some(
        until
            .min(t.valid_until_ms)
            .min(p.valid_until_ms)
            .min(elasticity.valid_until_ms)
            .min(f.as_of_ms + BALANCE_TTL_MS)
            .min(e.evaluated_at_ms + EVIDENCE_TTL_MS),
    );
    if d.valid_until_ms.is_some_and(|u| u <= now) {
        d.reason = PricingReason::StaleBalance;
        d.valid_until_ms = None;
        d.selected = None;
        return d;
    }
    let low = baseline(f.new_exposures_milli.low, model.control_conversion_ppm.low).accepted_milli;
    let high = baseline(
        f.new_exposures_milli.high,
        model.control_conversion_ppm.high,
    )
    .accepted_milli;
    let capacity_milli = u64::from(remaining) * 1000;
    let pressure = if low * 10_000 > capacity_milli * u64::from(p.scarcity_above_bps) {
        Pressure::Scarcity
    } else if unmatched == 0 && high * 10_000 < capacity_milli * u64::from(p.surplus_below_bps) {
        Pressure::Surplus
    } else {
        Pressure::Balanced
    };
    d.pressure = Some(pressure);
    d.reason = PricingReason::Balanced;
    if pressure == Pressure::Balanced {
        return d;
    }
    let last = if let Some(prev) = previous {
        if prev.scope != p.scope
            || prev.policy_id != p.id
            || prev.policy_version != p.version
            || !(p.min_factor_bps..=p.max_factor_bps.min(t.max_multiplier_bps))
                .contains(&prev.factor_bps)
            || !valid_utc_ms(prev.changed_at_ms)
            || !(p.valid_from_ms..=now).contains(&prev.changed_at_ms)
        {
            d.reason = PricingReason::InvalidPrevious;
            return d;
        }
        prev.factor_bps
    } else {
        10_000
    };
    let cooling = previous.is_some_and(|prev| now - prev.changed_at_ms < i64::from(p.cooldown_ms));
    let (lo, hi, eps) = match pressure {
        Pressure::Scarcity => (
            10_001,
            p.max_factor_bps.min(t.max_multiplier_bps),
            model.uplift_elasticity_bps,
        ),
        Pressure::Surplus => (p.min_factor_bps, 9_999, model.discount_elasticity_bps),
        Pressure::Balanced => unreachable!(),
    };
    d.reason = PricingReason::NoRobustImprovement;
    let mut best: Option<CandidateScenario> = None;
    // Grid anchored to neutral, not the lower policy bound. Never allow a
    // nonneutral change during cooldown; neutral abstention is always allowed.
    for i in 1..=MAX_CANDIDATES {
        let delta = i as u32 * p.grid_step_bps;
        let factor = if pressure == Pressure::Scarcity {
            10_000 + delta
        } else {
            10_000_u32.saturating_sub(delta)
        };
        if !(lo..=hi).contains(&factor) {
            if (pressure == Pressure::Scarcity && factor > hi)
                || (pressure == Pressure::Surplus && factor < lo)
            {
                break;
            }
            continue;
        }
        if factor.abs_diff(last) > p.max_change_bps || (cooling && factor != last) {
            continue;
        }
        let Some(fare) = candidate_fare(t, &base, e, p, mode, now, factor) else {
            continue;
        };
        if fare.total_halalas == 0
            || (pressure == Pressure::Scarcity && fare.total_halalas <= base.total_halalas)
            || (pressure == Pressure::Surplus && fare.total_halalas >= base.total_halalas)
            || !model.permits(base.total_halalas, fare.total_halalas)
            || fare.indicative_supplier_halalas < p.supplier_floor_halalas
            || fare.indicative_platform_halalas < p.platform_variable_cost_halalas
        {
            continue;
        }
        d.evaluated_candidates += 1;
        let ratio = fare.total_halalas as f64 / base.total_halalas as f64;
        let mut worst = i64::MAX;
        let mut valid = true;
        for exposures in f.new_exposures_milli.values() {
            for conversion in model.control_conversion_ppm.values() {
                let neutral = baseline(exposures, conversion);
                for epsilon in eps.values() {
                    let next = projection(
                        &fare,
                        p,
                        exposures,
                        model.conversion(ratio, conversion, epsilon),
                        remaining,
                    );
                    let gain = next.platform_contribution_millihalalas
                        - neutral.platform_contribution_millihalalas;
                    worst = worst.min(gain);
                    valid &= retained(
                        next.served_milli,
                        neutral.served_milli,
                        p.min_served_retention_bps,
                    ) && retained(
                        u64::from(next.conversion_ppm),
                        u64::from(conversion),
                        p.min_conversion_retention_bps,
                    ) && retained(
                        next.supplier_proceeds_millihalalas,
                        neutral.supplier_proceeds_millihalalas,
                        p.min_supplier_retention_bps,
                    ) && (pressure != Pressure::Scarcity
                        || next.unserved_milli <= neutral.unserved_milli)
                        && gain >= p.min_gain_millihalalas as i64;
                }
            }
        }
        if !valid {
            continue;
        }
        let central = projection(
            &fare,
            p,
            f.new_exposures_milli.central,
            model.conversion(ratio, model.control_conversion_ppm.central, eps.central),
            remaining,
        );
        let next = CandidateScenario {
            factor_bps: factor,
            fare,
            central,
            worst_gain_millihalalas: worst,
        };
        if best.as_ref().is_none_or(|old| {
            (
                next.worst_gain_millihalalas,
                std::cmp::Reverse(factor.abs_diff(10_000)),
            ) > (
                old.worst_gain_millihalalas,
                std::cmp::Reverse(old.factor_bps.abs_diff(10_000)),
            )
        }) {
            best = Some(next);
        }
    }
    if let Some(selected) = best {
        d.reason = if pressure == Pressure::Scarcity {
            PricingReason::RecommendedUplift
        } else {
            PricingReason::RecommendedDiscount
        };
        d.selected = Some(selected);
    }
    d
}
