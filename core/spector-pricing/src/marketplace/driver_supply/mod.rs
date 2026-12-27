//! CORE-07.3: driver supply response and bounded, completion-only incentive
//! economics. Pure advice; no driver contact, dispatch, payout or budget write.
use super::*;
mod response;
pub use response::*;

pub const SUPPLY_INCENTIVE_SCHEMA: u32 = 1;
pub const SUPPLY_INCENTIVE_CAPABILITY: &str = "driver_supply_incentive_shadow_v1";
const MAX_POOL: u32 = 128;
const MAX_BONUS: u32 = 5_000;
const MAX_GRID: usize = 100;
const MAX_BUDGET: u64 = 10_000_000;
const MAX_PROXY: u64 = 1_000_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IncentivePolicy {
    pub schema_version: u32,
    pub cohort: SupplyCohort,
    pub source: PolicySource,
    pub approval_ref: String,
    pub valid_from_ms: i64,
    pub valid_until_ms: i64,
    /// Contractual pass-through of the supplier's pre-tax share to drivers.
    /// Must be attested; supplier revenue is NOT driver pay.
    pub driver_passthrough_bps: u32,
    pub driver_trip_cost_halalas: u32,
    pub driver_net_floor_halalas: u32,
    pub max_bonus_halalas: u32,
    pub bonus_step_halalas: u32,
    pub max_bonus_change_halalas: u32,
    pub cooldown_ms: u32,
    pub max_reservation_halalas: u64,
    pub min_platform_margin_halalas: u32,
    pub min_incremental_served_milli: u32,
    pub min_incremental_gain_millihalalas: u64,
    pub max_candidate_count: u32,
}
impl IncentivePolicy {
    fn valid(&self, p: &DynamicPricingPolicy, mode: RuntimeMode, now: i64) -> bool {
        self.schema_version == SUPPLY_INCENTIVE_SCHEMA
            && self.cohort.valid()
            && self.cohort.scope == p.scope
            && self.cohort.pricing_policy_id == p.id
            && self.cohort.pricing_policy_version == p.version
            && intelligence::check_source(self.source, mode).is_ok()
            && opaque_ref(&self.approval_ref)
            && valid_window(self.valid_from_ms, self.valid_until_ms, 90 * DAY_MS)
            && (self.valid_from_ms..self.valid_until_ms).contains(&now)
            && (1..=10_000).contains(&self.driver_passthrough_bps)
            && u64::from(self.driver_trip_cost_halalas) <= MAX_PROXY
            && (1..=MAX_PROXY as u32).contains(&self.driver_net_floor_halalas)
            && self.max_bonus_halalas <= MAX_BONUS
            && (50..=1000).contains(&self.bonus_step_halalas)
            && (self.bonus_step_halalas..=MAX_BONUS).contains(&self.max_bonus_change_halalas)
            && (5_000..=300_000).contains(&self.cooldown_ms)
            && (1..=MAX_BUDGET).contains(&self.max_reservation_halalas)
            && u64::from(self.min_platform_margin_halalas) <= MAX_PROXY
            && (1..=MAX_POOL * 1000).contains(&self.min_incremental_served_milli)
            && (1..=MAX_BUDGET * 1000).contains(&self.min_incremental_gain_millihalalas)
            && (1..=MAX_POOL).contains(&self.max_candidate_count)
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DonorGuard {
    pub tenant: TenantId,
    pub market: Market,
    pub source: PolicySource,
    pub origin_zone_id: String,
    pub origin_policy_id: String,
    pub origin_policy_version: u32,
    pub graph_sha256: Sha256Hex,
    pub market_label: String,
    pub service_class: ServiceClass,
    pub evidence_ref: String,
    pub as_of_ms: i64,
    pub valid_until_ms: i64,
    pub protected: bool,
    pub complete_and_route_confirmed: bool,
    /// Confirmed spare after serving local demand, before mandatory reserve.
    pub spare_after_demand: u32,
    pub mandatory_reserve: u32,
    pub already_committed: u32,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SupplyOpportunity {
    pub schema_version: u32,
    pub cohort: SupplyCohort,
    pub source: PolicySource,
    pub opportunity_ref: String,
    pub roster_ref: String,
    pub as_of_ms: i64,
    pub valid_until_ms: i64,
    /// Unique driver/vehicle pairs eligible for current offers (not all offline).
    pub eligible_pairs: u32,
    pub complete_uncensored: bool,
    pub unique_disjoint_from_balance: bool,
    pub qualified_opt_in_no_active_trip_or_offer: bool,
    pub duty_and_location_fresh: bool,
    pub origin_protected: bool,
    pub target_probe_approved: bool,
    /// All included pairs have qualifying frozen routes to the approved target;
    /// max across pairs, including estimated activation delay.
    pub route_ref: String,
    pub route_evaluation: RouteEvaluation,
    pub route_basis: EstimateBasis,
    pub max_deadhead_seconds: u32,
    pub max_activation_seconds: u32,
    pub max_deadhead_meters: u32,
    /// Attested conservative allocated entry/move cost from existing fleet
    /// positioning economics (CORE-06) or activation cost model, per pair.
    pub entry_cost_halalas: u32,
    pub donor: Option<DonorGuard>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IncentiveBudget {
    pub cohort: SupplyCohort,
    pub source: PolicySource,
    pub budget_ref: String,
    pub revision: u64,
    pub as_of_ms: i64,
    pub valid_until_ms: i64,
    pub available_halalas: u64,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreviousIncentive {
    pub cohort: SupplyCohort,
    pub bonus_halalas: u32,
    pub changed_at_ms: i64,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IncentiveReason {
    InvalidPolicy,
    PricingUnavailable,
    IncompleteOpportunity,
    ScopeMismatch,
    Protected,
    StaleOpportunity,
    InvalidDonor,
    TrafficInsufficient,
    ResponseUnavailable,
    NoModelSupport,
    DriverEconomicsInsufficient,
    BudgetUnavailable,
    InvalidPrevious,
    NoEligiblePairs,
    NoRobustImprovement,
    RecommendedCompletionBonus,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DriverSignal {
    pub supplier_share_halalas: u64,
    pub driver_passthrough_halalas: u64,
    pub bonus_halalas: u32,
    pub trip_cost_halalas: u32,
    pub entry_cost_halalas: u32,
    /// Conditional on one future completed trip; not expected hourly income.
    pub driver_net_proxy_halalas: i64,
    pub ready_probability_ppm: Option<Range>,
    pub reachable_pairs_milli: Option<Range>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SupplyScenario {
    pub driver_signal: DriverSignal,
    pub accepted_milli: u64,
    pub pending_backlog_reserved_milli: u64,
    pub new_capacity_proxy_milli: u64,
    pub served_new_milli: u64,
    pub unserved_new_milli: u64,
    /// Conservatively charge every modeled newly reachable pair one bonus,
    /// including natural arrivals and those used on old pending requests.
    /// This is a scenario expense upper proxy, not a payout or a reserve.
    pub estimated_bonus_cost_millihalalas: u64,
    pub platform_contribution_millihalalas: i64,
    pub supplier_proceeds_millihalalas: u64,
    /// Hard worst-case commitment: all eligible pairs complete once.
    pub required_reservation_halalas: u64,
    pub worst_tested_incremental_gain_millihalalas: i64,
    pub worst_tested_gain_vs_neutral_millihalalas: Option<i64>,
    /// Stress-test spending the entire hard reservation at low modeled supply.
    pub worst_tested_gain_after_full_reservation_millihalalas: Option<i64>,
    pub min_tested_incremental_served_milli: i64,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IncentiveDecision {
    pub schema_version: u32,
    pub cohort: SupplyCohort,
    pub mode: RuntimeMode,
    pub evaluated_at_ms: i64,
    pub valid_until_ms: Option<i64>,
    pub reason: IncentiveReason,
    pub pricing_reason: PricingReason,
    pub pricing_factor_bps: Option<u32>,
    pub rider_gross_halalas: Option<u64>,
    pub reference_rider_gross_halalas: Option<u64>,
    pub response_calibrated: Option<bool>,
    pub traffic_basis: Option<PricingTrafficBasis>,
    pub response_ref: Option<String>,
    pub opportunity_ref: Option<String>,
    pub budget_ref: Option<String>,
    pub budget_revision: Option<u64>,
    pub eligible_pairs: Option<u32>,
    pub existing_capacity_proxy: Option<u32>,
    pub global_pending_unmatched: Option<u32>,
    pub neutral_price_signal: Option<DriverSignal>,
    pub pricing_only_signal: Option<DriverSignal>,
    /// Signed interval for price-only change in reachable-pair proxy:
    /// selected low minus neutral high, central minus central, selected high minus neutral low.
    pub price_only_response_delta_milli: Option<[i64; 3]>,
    pub neutral_with_natural_response: Option<SupplyScenario>,
    /// Diagnostic only: central price-only scenario underperforms neutral.
    pub pricing_recheck_recommended: bool,
    pub baseline: Option<SupplyScenario>,
    pub selected: Option<SupplyScenario>,
    pub evaluated_candidates: u32,
    pub advisory_only: bool,
    pub binding: bool,
    pub automatic_driver_contact: bool,
    pub automatic_payout: bool,
    pub automatic_reposition: bool,
    pub requires_atomic_budget_reservation: bool,
}

fn fresh(from: i64, until: i64, now: i64) -> bool {
    valid_window(from, until, BALANCE_TTL_MS) && (from..until).contains(&now)
}

fn opportunity_valid(
    o: &SupplyOpportunity,
    p: &IncentivePolicy,
    m: DynamicPricingInput<'_>,
    now: i64,
) -> Result<i64, IncentiveReason> {
    use IncentiveReason::*;
    if o.cohort != p.cohort {
        return Err(ScopeMismatch);
    }
    if o.origin_protected || !o.target_probe_approved {
        return Err(Protected);
    }
    if o.schema_version != SUPPLY_INCENTIVE_SCHEMA
        || intelligence::check_source(o.source, m.mode).is_err()
        || !opaque_ref(&o.opportunity_ref)
        || !opaque_ref(&o.roster_ref)
        || !opaque_ref(&o.route_ref)
        || !o.complete_uncensored
        || !o.unique_disjoint_from_balance
        || !o.qualified_opt_in_no_active_trip_or_offer
        || !o.duty_and_location_fresh
        || o.eligible_pairs > p.max_candidate_count
        || o.max_deadhead_meters > 10_000
        || o.max_deadhead_seconds
            .checked_add(o.max_activation_seconds)
            .is_none_or(|x| {
                x > 300 || now.saturating_add(i64::from(x) * 1000) > m.forecast.horizon_end_ms
            })
        || u64::from(o.entry_cost_halalas) > MAX_PROXY
    {
        return Err(IncompleteOpportunity);
    }
    if !fresh(o.as_of_ms, o.valid_until_ms, now) || o.as_of_ms.abs_diff(m.balance.as_of_ms) > 1000 {
        return Err(StaleOpportunity);
    }
    if o.eligible_pairs == 0 {
        return Err(NoEligiblePairs);
    }
    let mut until = o.valid_until_ms;
    match (o.cohort.kind, &o.donor) {
        (SupplyKind::Activation, None) => {}
        (SupplyKind::Reposition, Some(d)) => {
            if d.tenant != o.cohort.scope.tenant
                || d.market != o.cohort.scope.market
                || intelligence::check_source(d.source, m.mode).is_err()
                || d.origin_zone_id != o.cohort.origin_zone_id
                || d.origin_zone_id == o.cohort.scope.zone_id
                || d.market_label != o.cohort.scope.market_label
                || d.service_class != o.cohort.scope.service_class
                || d.graph_sha256 != o.cohort.scope.graph_sha256
                || !opaque_ref(&d.origin_policy_id)
                || d.origin_policy_version == 0
                || !opaque_ref(&d.evidence_ref)
                || d.protected
                || !d.complete_and_route_confirmed
                || !fresh(d.as_of_ms, d.valid_until_ms, now)
                || d.as_of_ms.abs_diff(o.as_of_ms) > 1000
                || d.spare_after_demand > MAX_POOL
                || d.mandatory_reserve
                    .checked_add(d.already_committed)
                    .and_then(|v| d.spare_after_demand.checked_sub(v))
                    .is_none_or(|v| v < o.eligible_pairs)
            {
                return Err(InvalidDonor);
            }
            until = until.min(d.valid_until_ms);
        }
        _ => return Err(InvalidDonor),
    }
    let r = &o.route_evaluation;
    if r.require(
        &p.cohort.scope.graph_sha256,
        spector_eta::POLICY,
        spector_eta::SCHEMA,
    )
    .is_err()
        || !(o.as_of_ms..=now).contains(&r.evaluated_at_ms)
        || r.evaluated_at_ms >= o.valid_until_ms
    {
        return Err(TrafficInsufficient);
    }
    // Frozen generation must agree between incoming routes, current balance
    // (when routed), and canonical passenger route, including sandbox absence.
    if let Some(b) = &m.balance.route_evaluation {
        if b.traffic_window != r.traffic_window || b.traffic_status != r.traffic_status {
            return Err(TrafficInsufficient);
        }
    }
    let matches = match (&r.traffic_status, &r.traffic_window) {
        (TrafficValidity::Fresh, Some(w)) => {
            until = until.min(w.expires_at_ms);
            m.route.traffic_status == SnapshotStatus::Fresh
                && m.route.traffic_as_of_ms == Some(w.as_of_ms)
                && (w.as_of_ms..w.expires_at_ms).contains(&m.route.evaluated_at_ms)
                && now < w.expires_at_ms
        }
        (TrafficValidity::Missing, None) => {
            m.route.traffic_status == SnapshotStatus::Missing && m.route.traffic_as_of_ms.is_none()
        }
        (TrafficValidity::Expired, Some(w)) => {
            m.route.traffic_status == SnapshotStatus::Expired
                && m.route.traffic_as_of_ms == Some(w.as_of_ms)
                && m.route.evaluated_at_ms >= w.expires_at_ms
        }
        _ => false,
    };
    let live = r.traffic_status == TrafficValidity::Fresh
        && matches!(
            o.route_basis,
            EstimateBasis::FleetProbes | EstimateBasis::NoRoadTravel
        )
        && m.route.estimate_basis == EstimateBasis::FleetProbes;
    // NoRoadTravel only for same-location activation; no zero-road reposition.
    if !matches
        || !(live || (m.mode == RuntimeMode::Sandbox && m.policy.allow_static_sandbox))
        || (o.route_basis == EstimateBasis::NoRoadTravel
            && (o.cohort.kind != SupplyKind::Activation
                || o.max_deadhead_seconds != 0
                || o.max_deadhead_meters != 0
                || o.cohort.origin_zone_id != o.cohort.scope.zone_id))
        || (o.route_basis != EstimateBasis::NoRoadTravel
            && (o.max_deadhead_seconds == 0 || o.max_deadhead_meters == 0))
    {
        return Err(TrafficInsufficient);
    }
    Ok(until)
}

fn signal(
    fare: &Breakdown,
    p: &IncentivePolicy,
    o: &SupplyOpportunity,
    model: &SupplyResponseModel,
    bonus: u32,
) -> DriverSignal {
    let passthrough =
        (fare.indicative_supplier_halalas * u64::from(p.driver_passthrough_bps)) / 10_000;
    let net = passthrough as i64 + i64::from(bonus)
        - i64::from(p.driver_trip_cost_halalas)
        - i64::from(o.entry_cost_halalas);
    let ready = u32::try_from(net).ok().and_then(|n| model.response_at(n));
    let arrivals = ready.map(|r| {
        let calc = |v: u32, rounding: u64| {
            ((u64::from(v) * u64::from(o.eligible_pairs) + rounding) / 1000) as u32
        };
        Range {
            low: calc(r.low, 0),
            central: calc(r.central, 500),
            high: calc(r.high, 999),
        }
    });
    DriverSignal {
        supplier_share_halalas: fare.indicative_supplier_halalas,
        driver_passthrough_halalas: passthrough,
        bonus_halalas: bonus,
        trip_cost_halalas: p.driver_trip_cost_halalas,
        entry_cost_halalas: o.entry_cost_halalas,
        driver_net_proxy_halalas: net,
        ready_probability_ppm: ready,
        reachable_pairs_milli: arrivals,
    }
}
#[derive(Clone, Copy)]
struct Case {
    accepted: u64,
    arrivals: u32,
    existing: u32,
    backlog: u32,
    margin: i64,
}
impl Case {
    fn reserved_pending(self) -> u64 {
        u64::from(self.arrivals).min(u64::from(self.backlog) * 1000)
    }
    fn capacity(self) -> u64 {
        u64::from(self.existing) * 1000 + u64::from(self.arrivals) - self.reserved_pending()
    }
    fn served(self) -> u64 {
        self.accepted.min(self.capacity())
    }
    fn contribution(self, bonus: u32) -> i64 {
        self.served() as i64 * self.margin - i64::from(self.arrivals) * i64::from(bonus)
    }
}
fn scenario(
    s: DriverSignal,
    fare: &Breakdown,
    case: Case,
    reserve: u64,
    worst: i64,
    min_served: i64,
) -> SupplyScenario {
    SupplyScenario {
        accepted_milli: case.accepted,
        pending_backlog_reserved_milli: case.reserved_pending(),
        new_capacity_proxy_milli: case.capacity(),
        served_new_milli: case.served(),
        unserved_new_milli: case.accepted - case.served(),
        estimated_bonus_cost_millihalalas: u64::from(case.arrivals) * u64::from(s.bonus_halalas),
        platform_contribution_millihalalas: case.contribution(s.bonus_halalas),
        supplier_proceeds_millihalalas: case.served() * fare.indicative_supplier_halalas,
        required_reservation_halalas: reserve,
        worst_tested_incremental_gain_millihalalas: worst,
        worst_tested_gain_vs_neutral_millihalalas: None,
        worst_tested_gain_after_full_reservation_millihalalas: None,
        min_tested_incremental_served_milli: min_served,
        driver_signal: s,
    }
}
pub struct DriverSupplyInput<'a> {
    pub pricing: DynamicPricingInput<'a>,
    pub policy: &'a IncentivePolicy,
    pub opportunity: &'a SupplyOpportunity,
    pub response: &'a SupplyResponseEvidence,
    pub budget: &'a IncentiveBudget,
    pub previous: Option<&'a PreviousIncentive>,
}
/// Read-only, one cohort per evaluation. Never sum across overlapping cohorts.
/// Calculates CORE-07.2 internally to prevent trusting client-supplied prices.
pub fn driver_supply_incentive(input: DriverSupplyInput<'_>) -> IncentiveDecision {
    use IncentiveReason::*;
    let DriverSupplyInput {
        pricing: m,
        policy: p,
        opportunity: o,
        response,
        budget,
        previous,
    } = input;
    let now = m.now_ms;
    let pricing = dynamic_price(m);
    let mut d = IncentiveDecision {
        schema_version: SUPPLY_INCENTIVE_SCHEMA,
        cohort: p.cohort.clone(),
        mode: m.mode,
        evaluated_at_ms: now,
        valid_until_ms: None,
        reason: InvalidPolicy,
        pricing_reason: pricing.reason,
        pricing_factor_bps: None,
        rider_gross_halalas: None,
        reference_rider_gross_halalas: None,
        response_calibrated: None,
        traffic_basis: None,
        response_ref: None,
        opportunity_ref: None,
        budget_ref: None,
        budget_revision: None,
        eligible_pairs: None,
        existing_capacity_proxy: None,
        global_pending_unmatched: None,
        neutral_price_signal: None,
        pricing_only_signal: None,
        price_only_response_delta_milli: None,
        neutral_with_natural_response: None,
        pricing_recheck_recommended: false,
        baseline: None,
        selected: None,
        evaluated_candidates: 0,
        advisory_only: true,
        binding: false,
        automatic_driver_contact: false,
        automatic_payout: false,
        automatic_reposition: false,
        requires_atomic_budget_reservation: true,
    };
    if !p.valid(m.policy, m.mode, now) {
        return d;
    }
    if response.cohort != p.cohort || budget.cohort != p.cohort {
        d.reason = ScopeMismatch;
        return d;
    }
    d.reason = PricingUnavailable;
    if !matches!(
        pricing.reason,
        PricingReason::Balanced
            | PricingReason::RecommendedDiscount
            | PricingReason::RecommendedUplift
            | PricingReason::NoRobustImprovement
            | PricingReason::NoRemainingCapacity
    ) {
        return d;
    }
    let Ok((existing, backlog, balance_until, pool)) =
        balance_counts(m.balance, m.route, m.policy, m.mode, now)
    else {
        return d;
    };
    let mut until = balance_until
        .min(p.valid_until_ms)
        .min(m.policy.valid_until_ms)
        .min(m.tariff.valid_until_ms)
        .min(m.route.evaluated_at_ms + EVIDENCE_TTL_MS);
    // A completely empty validated balance may lack routed cells. Its
    // independent opportunity proof MUST still bind to the fare traffic.
    let mut balance_live = true;
    if m.balance.route_evaluation.is_some() {
        let Ok((u, basis)) =
            balance_traffic(m.balance, m.route, m.policy, m.mode, now, balance_until)
        else {
            d.reason = TrafficInsufficient;
            return d;
        };
        until = until.min(u);
        balance_live = basis == PricingTrafficBasis::LiveFleetProbes;
    } else if pool != 0 || existing != 0 {
        d.reason = TrafficInsufficient;
        return d;
    }
    let Ok(base_fare) = calculate(
        m.tariff,
        m.mode,
        m.route.distance_m,
        m.route.driving_seconds,
        now,
    ) else {
        return d;
    };
    let (current_fare, factor) = if pricing.reason == PricingReason::NoRemainingCapacity {
        // Pricing already checked canonical tariff and scope before this
        // specific early return. No surge is invented to attract drivers.
        if existing != 0 {
            return d;
        }
        (base_fare.clone(), 10_000)
    } else {
        let (Some(s), Some(u)) = (pricing.selected.as_ref(), pricing.valid_until_ms) else {
            return d;
        };
        if pricing.remaining_probe_capacity_lower_bound != Some(existing) {
            return d;
        }
        until = until.min(u);
        (s.fare.clone(), s.factor_bps)
    };
    d.pricing_factor_bps = Some(factor);
    d.rider_gross_halalas = Some(current_fare.total_halalas);
    d.reference_rider_gross_halalas = Some(base_fare.total_halalas);
    d.existing_capacity_proxy = Some(existing);
    d.global_pending_unmatched = Some(backlog);
    let o_until = match opportunity_valid(o, p, m, now) {
        Ok(v) => v,
        Err(r) => {
            d.reason = r;
            return d;
        }
    };
    until = until.min(o_until);
    d.traffic_basis = Some(
        if balance_live
            && o.route_evaluation.traffic_status == TrafficValidity::Fresh
            && matches!(
                o.route_basis,
                EstimateBasis::FleetProbes | EstimateBasis::NoRoadTravel
            )
            && m.route.estimate_basis == EstimateBasis::FleetProbes
        {
            PricingTrafficBasis::LiveFleetProbes
        } else {
            PricingTrafficBasis::SandboxStaticOrMixed
        },
    );
    d.opportunity_ref = Some(o.opportunity_ref.clone());
    d.eligible_pairs = Some(o.eligible_pairs);
    if !m.forecast.valid(m.mode, now) || m.forecast.as_of_ms.abs_diff(m.balance.as_of_ms) > 1000 {
        return d;
    }
    let Some(demand_model) = estimate_elasticity(m.elasticity, m.mode, now) else {
        return d;
    };
    until = until
        .min(m.forecast.as_of_ms + BALANCE_TTL_MS)
        .min(m.elasticity.valid_until_ms);
    let Some(model) = estimate_supply_response(response, m.mode, now) else {
        d.reason = ResponseUnavailable;
        return d;
    };
    until = until.min(response.valid_until_ms);
    d.response_calibrated = Some(model.calibrated);
    d.response_ref = Some(response.evidence_ref.clone());
    let neutral_signal = signal(&base_fare, p, o, &model, 0);
    let current_signal = signal(&current_fare, p, o, &model, 0);
    d.neutral_price_signal = Some(neutral_signal.clone());
    d.pricing_only_signal = Some(current_signal.clone());
    if let (Some(a), Some(b)) = (
        neutral_signal.reachable_pairs_milli,
        current_signal.reachable_pairs_milli,
    ) {
        d.price_only_response_delta_milli = Some(
            if neutral_signal.driver_net_proxy_halalas == current_signal.driver_net_proxy_halalas {
                [0, 0, 0]
            } else {
                [
                    i64::from(b.low) - i64::from(a.high),
                    i64::from(b.central) - i64::from(a.central),
                    i64::from(b.high) - i64::from(a.low),
                ]
            },
        );
    }
    let Some(arrivals) = current_signal.reachable_pairs_milli else {
        d.reason = NoModelSupport;
        return d;
    };
    let Some(neutral_arrivals) = neutral_signal.reachable_pairs_milli else {
        d.reason = NoModelSupport;
        return d;
    };
    if !demand_model.permits(base_fare.total_halalas, current_fare.total_halalas) {
        return d;
    }
    let ratio = current_fare.total_halalas as f64 / base_fare.total_halalas as f64;
    let eps = if ratio < 1.0 {
        demand_model.discount_elasticity_bps
    } else {
        demand_model.uplift_elasticity_bps
    };
    let margin = current_fare.indicative_platform_halalas as i64
        - m.policy.platform_variable_cost_halalas as i64;
    let make_case = |exposures: u32, conv: u32, epsilon: u32, arrival: u32| {
        let conversion = demand_model.conversion(ratio, conv, epsilon);
        // Use the existing pricing projection to obtain accepted demand, not
        // old requests or a second elasticity implementation.
        let accepted =
            projection(&current_fare, m.policy, exposures, conversion, existing).accepted_milli;
        Case {
            accepted,
            arrivals: arrival,
            existing,
            backlog,
            margin,
        }
    };
    let neutral_margin = base_fare.indicative_platform_halalas as i64
        - m.policy.platform_variable_cost_halalas as i64;
    let neutral_case = |exposures: u32, conversion: u32, arrival: u32| Case {
        accepted: projection(&base_fare, m.policy, exposures, conversion, existing).accepted_milli,
        arrivals: arrival,
        existing,
        backlog,
        margin: neutral_margin,
    };
    let f = m.forecast.new_exposures_milli;
    let conv = demand_model.control_conversion_ppm;
    let central_case = |arrival: u32| make_case(f.central, conv.central, eps.central, arrival);
    let price_central = scenario(
        current_signal.clone(),
        &current_fare,
        central_case(arrivals.central),
        0,
        0,
        0,
    );
    let neutral_central = scenario(
        neutral_signal.clone(),
        &base_fare,
        neutral_case(f.central, conv.central, neutral_arrivals.central),
        0,
        0,
        0,
    );
    d.pricing_recheck_recommended = factor != 10_000
        && (current_signal.driver_net_proxy_halalas < i64::from(p.driver_net_floor_halalas)
            || price_central.platform_contribution_millihalalas
                < neutral_central.platform_contribution_millihalalas
            || !retained(
                price_central.served_new_milli,
                neutral_central.served_new_milli,
                m.policy.min_served_retention_bps,
            )
            || !retained(
                price_central.supplier_proceeds_millihalalas,
                neutral_central.supplier_proceeds_millihalalas,
                m.policy.min_supplier_retention_bps,
            ));
    d.neutral_with_natural_response = Some(neutral_central);
    d.baseline = Some(price_central);
    d.selected = d.baseline.clone();
    // Keep only nonnegative unit margins, even after a proposed bonus.
    if margin < i64::from(p.min_platform_margin_halalas) {
        d.reason = DriverEconomicsInsufficient;
        return d;
    }
    if intelligence::check_source(budget.source, m.mode).is_err()
        || !opaque_ref(&budget.budget_ref)
        || budget.revision == 0
        || budget.available_halalas > MAX_BUDGET
        || !fresh(budget.as_of_ms, budget.valid_until_ms, now)
    {
        d.reason = BudgetUnavailable;
        return d;
    }
    until = until.min(budget.valid_until_ms);
    if until <= now {
        d.reason = StaleOpportunity;
        return d;
    }
    d.budget_ref = Some(budget.budget_ref.clone());
    d.budget_revision = Some(budget.revision);
    d.valid_until_ms = Some(until);
    let last = if let Some(prev) = previous {
        if prev.cohort != p.cohort
            || prev.bonus_halalas > p.max_bonus_halalas
            || !(p.valid_from_ms..=now).contains(&prev.changed_at_ms)
        {
            d.reason = InvalidPrevious;
            return d;
        }
        prev.bonus_halalas
    } else {
        0
    };
    let cooling = previous.is_some_and(|prev| now - prev.changed_at_ms < i64::from(p.cooldown_ms));
    d.reason = NoRobustImprovement;
    let cap = p.max_reservation_halalas.min(budget.available_halalas);
    let mut best: Option<SupplyScenario> = None;
    for i in 1..=MAX_GRID {
        let bonus = i as u32 * p.bonus_step_halalas;
        if bonus > p.max_bonus_halalas {
            break;
        }
        if bonus.abs_diff(last) > p.max_bonus_change_halalas
            || (cooling && bonus != last)
            || margin - i64::from(bonus) < i64::from(p.min_platform_margin_halalas)
        {
            continue;
        }
        let reserve = u64::from(o.eligible_pairs) * u64::from(bonus);
        if reserve > cap {
            continue;
        }
        let s = signal(&current_fare, p, o, &model, bonus);
        if s.driver_net_proxy_halalas < i64::from(p.driver_net_floor_halalas) {
            continue;
        }
        let Some(next) = s.reachable_pairs_milli else {
            continue;
        };
        d.evaluated_candidates += 1;
        // Independent conservative response endpoints, paired demand cases.
        // Every modeled reachable pair can claim once; no marginal-only bonus
        // accounting and no expectation used as a hard liability limit.
        let mut worst = i64::MAX;
        let mut least_served = i64::MAX;
        let mut worst_vs_neutral = i64::MAX;
        let mut worst_full_reservation = i64::MAX;
        let mut neutral_retained = true;
        for exposures in f.values() {
            for conversion in conv.values() {
                for epsilon in eps.values() {
                    let old = make_case(exposures, conversion, epsilon, arrivals.high);
                    let new = make_case(exposures, conversion, epsilon, next.low);
                    let gain = (new.served() as i64 - old.served() as i64) * margin
                        - i64::from(next.high) * i64::from(bonus);
                    worst = worst.min(gain);
                    least_served = least_served.min(new.served() as i64 - old.served() as i64);
                    let neutral = neutral_case(exposures, conversion, neutral_arrivals.high);
                    let neutral_gain = new.served() as i64 * margin
                        - i64::from(next.high) * i64::from(bonus)
                        - neutral.served() as i64 * neutral_margin;
                    worst_vs_neutral = worst_vs_neutral.min(neutral_gain);
                    let full_commit_cost = (reserve * 1000) as i64;
                    let full_vs_current =
                        (new.served() as i64 - old.served() as i64) * margin - full_commit_cost;
                    let full_vs_neutral = new.served() as i64 * margin
                        - neutral.served() as i64 * neutral_margin
                        - full_commit_cost;
                    worst_full_reservation = worst_full_reservation
                        .min(full_vs_current)
                        .min(full_vs_neutral);
                    neutral_retained &= retained(
                        new.served(),
                        neutral.served(),
                        m.policy.min_served_retention_bps,
                    ) && retained(
                        new.served() * current_fare.indicative_supplier_halalas,
                        neutral.served() * base_fare.indicative_supplier_halalas,
                        m.policy.min_supplier_retention_bps,
                    );
                }
            }
        }
        if worst < p.min_incremental_gain_millihalalas as i64
            || least_served < i64::from(p.min_incremental_served_milli)
            || worst_vs_neutral < 0
            || worst_full_reservation < p.min_incremental_gain_millihalalas as i64
            || !neutral_retained
        {
            continue;
        }
        let mut next = scenario(
            s,
            &current_fare,
            central_case(next.central),
            reserve,
            worst,
            least_served,
        );
        next.worst_tested_gain_vs_neutral_millihalalas = Some(worst_vs_neutral);
        next.worst_tested_gain_after_full_reservation_millihalalas = Some(worst_full_reservation);
        if best.as_ref().is_none_or(|old| {
            (
                next.worst_tested_gain_after_full_reservation_millihalalas,
                next.worst_tested_incremental_gain_millihalalas,
                std::cmp::Reverse(next.driver_signal.bonus_halalas),
            ) > (
                old.worst_tested_gain_after_full_reservation_millihalalas,
                old.worst_tested_incremental_gain_millihalalas,
                std::cmp::Reverse(old.driver_signal.bonus_halalas),
            )
        }) {
            best = Some(next);
        }
    }
    if let Some(s) = best {
        d.reason = RecommendedCompletionBonus;
        d.selected = Some(s);
    }
    d
}
