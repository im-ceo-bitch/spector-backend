//! Read-only market balance, reusing the same graph-bound ETA and assignment
//! primitive as dispatch. Neither a quote nor a reservation.
use super::*;
use serde::Serialize;
use spector_core::{
    contracts::{RouteEvaluation, TrafficValidity},
    RuntimeMode, TenantId,
};
use spector_demand::*;
use spector_eta::{EstimateBasis, EtaEngine, EtaError, PickupBatchRequest, RouteEtaRequest};
use spector_fleet::Candidate;
use spector_telemetry::{now_ms, FRESH_MS};
use spector_traffic::SnapshotSlice;
use std::{collections::HashSet, time::Instant};

pub(super) fn routes() -> Router<App> {
    Router::new().route("/v1/demand/v3/market-balance", post(balance_api))
}
async fn balance_api(
    State(app): State<App>,
    h: HeaderMap,
    v: Result<Json<PolicyRef>, JsonRejection>,
) -> Response {
    async {
        let p = app
            .authenticate(credentials(&h))
            .map_err(|e| ApiError(e).into_response())?;
        let req = body(v)?;
        let result = app
            .market_balance(p.tenant, req)
            .await
            .map_err(|e| ApiError(e).into_response())?;
        Ok::<_, Response>(Json(result).into_response())
    }
    .await
    .unwrap_or_else(|r| r)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Status {
    Ready,
    PartialRouteEvidence,
    PoolCensored,
    RouteBudget,
    GraphUnavailable,
    GraphChanged,
    EvidenceChanged,
    Expired,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cell {
    Ineligible,
    Unknown,
    Routed(u64),
}
impl Cell {
    fn within(self, horizon: u32) -> Option<u32> {
        match self {
            Self::Routed(s) if s <= u64::from(horizon) => Some(s as u32),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
struct ZoneHorizon {
    pickup_horizon_seconds: u32,
    /// Nonadditive: shared cars may appear in several zones.
    confirmed_reachable_to_probe: Option<u32>,
    /// Nonadditive: at least one eligible open pickup in this zone.
    confirmed_reachable_to_open_pickups: u32,
    /// Exclusive within this horizon, one car/driver per request.
    exclusive_confirmed_matches: u32,
    /// An upper bound on remaining requests, NOT the actual number unserved.
    open_requests_without_confirmed_match: u32,
    /// Exact only within the policy pool and model, when no uncertain cells.
    modeled_unmatched_exact: Option<u32>,
    /// A route cell with no validated snap/path is unknown, not zero ETA.
    uncertain_pickup_cells: u32,
    uncertain_probe_cells: Option<u32>,
}

#[derive(Debug, Serialize)]
struct ZoneBalance {
    zone_id: String,
    protected: bool,
    has_approved_probe: bool,
    observed_eligible_idle_in_zone: Option<u32>,
    idle_census_censored: bool,
    unresolved_online_requests: Option<u32>,
    open_online_requests: Option<u32>,
    observed_online_arrivals_last_5m: Option<u32>,
    observed_online_arrivals_last_15m: Option<u32>,
    observed_online_arrivals_last_30m: Option<u32>,
    /// None if protected, censored, stale, or the calculation could not complete.
    horizons: Option<Vec<ZoneHorizon>>,
}

#[derive(Debug, Serialize)]
struct MarketHorizon {
    pickup_horizon_seconds: u32,
    /// Distinct vehicles across all ordinary policy zones, not sum of zone reachability.
    unique_confirmed_reachable_to_open_pickups: u32,
    exclusive_confirmed_matches: u32,
    open_requests_without_confirmed_match: u32,
    modeled_unmatched_exact: Option<u32>,
}

#[derive(Debug, Default, Serialize)]
struct Diagnostics {
    eligible_pool_vehicles: usize,
    open_pickups: usize,
    planned_cells: usize,
    attempted_cells: usize,
    uncertain_cells: usize,
    static_baseline_cells: usize,
    mixed_traffic_cells: usize,
    fleet_probe_cells: usize,
    zero_road_travel_cells: usize,
}
impl Diagnostics {
    fn basis(&mut self, basis: EstimateBasis) {
        match basis {
            EstimateBasis::StaticBaseline => self.static_baseline_cells += 1,
            EstimateBasis::Mixed => self.mixed_traffic_cells += 1,
            EstimateBasis::FleetProbes => self.fleet_probe_cells += 1,
            EstimateBasis::NoRoadTravel => self.zero_road_travel_cells += 1,
        }
    }
}

#[derive(Debug, Serialize)]
struct Balance {
    schema_version: u32,
    runtime_mode: RuntimeMode,
    market: String,
    policy: PolicyRef,
    service_class: spector_fleet::ServiceClass,
    graph_sha256: String,
    as_of_ms: i64,
    rechecked_at_ms: Option<i64>,
    valid_until_ms: Option<i64>,
    status: Status,
    route_evaluation: Option<RouteEvaluation>,
    demand_scope: &'static str,
    supply_scope: &'static str,
    horizon_semantics: &'static str,
    matching_semantics: &'static str,
    diagnostics: Diagnostics,
    zones: Vec<ZoneBalance>,
    market_horizons: Option<Vec<MarketHorizon>>,
    advisory_only: bool,
    automatic_price_adjustment: bool,
}
fn base(input: &MarketBalanceInput, mode: RuntimeMode, status: Status) -> Balance {
    Balance {
        schema_version: MARKET_BALANCE_SCHEMA,
        runtime_mode: mode,
        market: input.policy.analysis.market.clone(),
        policy: input.policy.reference.clone(),
        service_class: input.policy.analysis.service_class,
        graph_sha256: input.policy.graph_sha256.clone(),
        as_of_ms: input.as_of_ms,
        rechecked_at_ms: None,
        valid_until_ms: None,
        status,
        route_evaluation: None,
        demand_scope: "observed_online_requested_trips_only_not_offline_or_forecast",
        supply_scope:
            "fresh_idle_eligible_single_class_inside_policy_zones_excludes_protected_zones",
        horizon_semantics:
            "independent_driving_eta_thresholds_from_now_not_future_supply_prediction",
        matching_semantics: "maximum_cardinality_then_minimum_eta_on_confirmed_edges_not_dispatch",
        diagnostics: Diagnostics::default(),
        zones: input
            .policy
            .analysis
            .zones
            .iter()
            .zip(&input.supply)
            .enumerate()
            .map(|(i, (z, s))| ZoneBalance {
                zone_id: z.id.clone(),
                protected: s.protected,
                has_approved_probe: input.policy.staging_point(&z.id).is_some(),
                observed_eligible_idle_in_zone: (!s.censored).then_some(s.candidates.len() as u32),
                idle_census_censored: s.censored,
                unresolved_online_requests: s.pending_requests,
                open_online_requests: input.open_counts.as_ref().and_then(|v| v.get(i)).copied(),
                observed_online_arrivals_last_5m: input
                    .recent_online_arrivals
                    .as_ref()
                    .and_then(|v| v.get(i))
                    .map(|a| a[0]),
                observed_online_arrivals_last_15m: input
                    .recent_online_arrivals
                    .as_ref()
                    .and_then(|v| v.get(i))
                    .map(|a| a[1]),
                observed_online_arrivals_last_30m: input
                    .recent_online_arrivals
                    .as_ref()
                    .and_then(|v| v.get(i))
                    .map(|a| a[2]),
                horizons: None,
            })
            .collect(),
        market_horizons: None,
        advisory_only: true,
        automatic_price_adjustment: false,
    }
}

struct Work<'a> {
    cars: Vec<&'a Candidate>,
    pickups: &'a [PendingPickup],
    probes: Vec<usize>,
    cells: usize,
}
fn work(input: &MarketBalanceInput, eval: i64) -> Result<Work<'_>, Status> {
    if input.supply.len() != input.policy.analysis.zones.len()
        || input.supply.iter().any(|s| !s.protected && s.censored)
    {
        return Err(Status::PoolCensored);
    }
    let pickups = input.open_pickups.as_deref().ok_or(Status::PoolCensored)?;
    let mut cars = Vec::new();
    let (mut vehicles, mut drivers, mut sessions) =
        (HashSet::new(), HashSet::new(), HashSet::new());
    for (z, s) in input.policy.analysis.zones.iter().zip(&input.supply) {
        if s.protected {
            continue;
        }
        for c in &s.candidates {
            // No stale, duplicate, future, inaccurate, or out-of-region observation.
            if !(0..FRESH_MS).contains(&eval.saturating_sub(c.fix_recorded_at_ms))
                || c.lease_until_ms <= eval
                || c.accuracy_m <= 0.
                || c.accuracy_m > spector_eta::MAX_VEHICLE_ACCURACY_M
                || !c.accuracy_m.is_finite()
                || !z.contains(c.coordinate)
                || c.service_class != input.policy.analysis.service_class
                || !vehicles.insert(c.vehicle_id)
                || !drivers.insert(c.driver_id)
                || !sessions.insert(c.session_id)
            {
                return Err(Status::EvidenceChanged);
            }
            cars.push(c);
        }
    }
    let Some(counts) = input.open_counts.as_ref() else {
        return Err(Status::PoolCensored);
    };
    if counts.len() != input.supply.len() {
        return Err(Status::EvidenceChanged);
    }
    let mut expected = vec![0u32; input.supply.len()];
    let mut ids = HashSet::new();
    for p in pickups {
        if p.zone_index >= input.supply.len()
            || input.supply[p.zone_index].protected
            || !input.policy.analysis.zones[p.zone_index].contains(p.pickup)
            || !p.open(eval)
            || !ids.insert(&p.id)
        {
            return Err(Status::EvidenceChanged);
        }
        expected[p.zone_index] += 1;
    }
    if counts
        .iter()
        .enumerate()
        .any(|(i, n)| !input.supply[i].protected && *n != expected[i])
    {
        return Err(Status::EvidenceChanged);
    }
    cars.sort_by_key(|c| c.session_id);
    let probes: Vec<_> = input
        .policy
        .analysis
        .zones
        .iter()
        .enumerate()
        .filter(|(i, z)| !input.supply[*i].protected && input.policy.staging_point(&z.id).is_some())
        .map(|(i, _)| i)
        .collect();
    let cells = cars.len().saturating_mul(pickups.len() + probes.len());
    if pickups.len() > MAX_BALANCE_PENDING
        || cars.len() > MAX_BALANCE_VEHICLES
        || cells > MAX_BALANCE_CELLS
    {
        return Err(Status::RouteBudget);
    }
    Ok(Work {
        cars,
        pickups,
        probes,
        cells,
    })
}

struct Routed {
    pickup: Vec<Vec<Cell>>,
    probe: Vec<Vec<Cell>>,
    route_evaluation: Option<RouteEvaluation>,
    diagnostics: Diagnostics,
}
fn remember(
    context: &mut Option<RouteEvaluation>,
    graph: &str,
    c: &spector_eta::EstimateContext,
) -> Result<(), DomainError> {
    let next =
        spector_dispatch::project_route_context(graph, c).map_err(|_| DomainError::Internal)?;
    if context.as_ref().is_some_and(|old| old != &next) {
        return Err(DomainError::Internal);
    }
    *context = Some(next);
    Ok(())
}
fn route_matrix(
    input: &MarketBalanceInput,
    w: &Work<'_>,
    engine: &EtaEngine,
    generation: Option<SnapshotSlice>,
    eval: i64,
    deadline: Instant,
) -> Result<Routed, DomainError> {
    let graph = &input.policy.graph_sha256;
    let mut r = Routed {
        pickup: vec![vec![Cell::Ineligible; w.cars.len()]; w.pickups.len()],
        probe: vec![vec![Cell::Ineligible; w.cars.len()]; w.probes.len()],
        route_evaluation: None,
        diagnostics: Diagnostics {
            eligible_pool_vehicles: w.cars.len(),
            open_pickups: w.pickups.len(),
            planned_cells: w.cells,
            ..Default::default()
        },
    };
    for (i, p) in w.pickups.iter().enumerate() {
        for (j, c) in w.cars.iter().enumerate() {
            if !p.eligible(c) {
                continue;
            }
            if Instant::now() >= deadline {
                return Err(DomainError::Unavailable);
            }
            r.diagnostics.attempted_cells += 1;
            // Reuse the existing route-pair engine: pickup continuity plus a
            // connected passenger leg; do not use straight-line distance as ETA.
            // A single-origin batch permits a strict origin-specific snap guard.
            let v = engine.pickup_batch_with_snap_guard(
                PickupBatchRequest {
                    graph_sha256: graph.clone(),
                    origins: vec![c.coordinate],
                    pickup: p.pickup,
                    destination: p.dropoff,
                    avoid_tolls: true,
                },
                generation.clone(),
                eval,
                |origin, pickup_a, pickup_b| {
                    c.coordinate.distance_m(origin) <= STAGING_SNAP_MAX_M
                        && p.pickup.distance_m(pickup_a) <= STAGING_SNAP_MAX_M
                        && p.pickup.distance_m(pickup_b) <= STAGING_SNAP_MAX_M
                },
            );
            let cell = match v {
                Ok(batch) => {
                    remember(&mut r.route_evaluation, graph, &batch.context)?;
                    match batch.quotes.as_slice() {
                        [Some(q)] => {
                            r.diagnostics.basis(q.pickup_basis);
                            Cell::Routed(q.pickup_seconds)
                        }
                        [None] => Cell::Unknown,
                        _ => return Err(DomainError::Internal),
                    }
                }
                Err(EtaError::NoRoute) => Cell::Unknown,
                Err(EtaError::Budget) => return Err(DomainError::Unavailable),
                Err(_) => return Err(DomainError::Internal),
            };
            r.pickup[i][j] = cell;
            r.diagnostics.uncertain_cells += usize::from(cell == Cell::Unknown);
        }
    }
    for (i, z) in w.probes.iter().enumerate() {
        let point = input
            .policy
            .staging_point(&input.policy.analysis.zones[*z].id)
            .ok_or(DomainError::Internal)?;
        for (j, c) in w.cars.iter().enumerate() {
            if Instant::now() >= deadline {
                return Err(DomainError::Unavailable);
            }
            r.diagnostics.attempted_cells += 1;
            let v = engine.route(
                RouteEtaRequest {
                    graph_sha256: graph.clone(),
                    origin: c.coordinate,
                    destination: point.coordinate,
                    avoid_tolls: true,
                },
                generation.clone(),
                eval,
            );
            let cell = match v {
                Ok(route) => {
                    remember(&mut r.route_evaluation, graph, &route.context)?;
                    if route.leg.route.origin_snap.distance_m <= STAGING_SNAP_MAX_M
                        && route.leg.route.destination_snap.distance_m <= STAGING_SNAP_MAX_M
                        && !route.leg.route.uses_toll_road
                    {
                        r.diagnostics.basis(route.leg.coverage.basis);
                        Cell::Routed(route.leg.driving_seconds)
                    } else {
                        Cell::Unknown
                    }
                }
                Err(EtaError::NoRoute) => Cell::Unknown,
                Err(EtaError::Budget) => return Err(DomainError::Unavailable),
                Err(_) => return Err(DomainError::Internal),
            };
            r.probe[i][j] = cell;
            r.diagnostics.uncertain_cells += usize::from(cell == Cell::Unknown);
        }
    }
    if Instant::now() >= deadline {
        return Err(DomainError::Unavailable);
    }
    Ok(r)
}

fn summarize(result: &mut Balance, w: &Work<'_>, r: &Routed) -> Result<(), DomainError> {
    let n = result.zones.len();
    let mut market = Vec::new();
    for h in PICKUP_HORIZONS_SECONDS {
        let costs: Vec<Vec<Option<u32>>> = r
            .pickup
            .iter()
            .map(|row| row.iter().map(|c| c.within(h)).collect())
            .collect();
        let matches = spector_dispatch::minimum_pickup_assignment(&costs)
            .map_err(|_| DomainError::Internal)?;
        let mut reachable = vec![HashSet::new(); n];
        let mut unique = HashSet::new();
        let mut matched = vec![0u32; n];
        let mut uncertain = vec![0u32; n];
        let mut counts = vec![0u32; n];
        for (i, p) in w.pickups.iter().enumerate() {
            counts[p.zone_index] += 1;
            matched[p.zone_index] += u32::from(matches[i].is_some());
            for (j, cell) in r.pickup[i].iter().enumerate() {
                if cell.within(h).is_some() {
                    reachable[p.zone_index].insert(j);
                    unique.insert(j);
                }
                if *cell == Cell::Unknown {
                    uncertain[p.zone_index] += 1;
                }
            }
        }
        let total_matches: u32 = matched.iter().sum();
        let total_unmatched = w.pickups.len() as u32 - total_matches;
        // Uncertain edges in another zone may change global exclusive assignment;
        // never publish a locally exact unmatched count when any edge is unknown.
        let exact = uncertain.iter().all(|x| *x == 0);
        market.push(MarketHorizon {
            pickup_horizon_seconds: h,
            unique_confirmed_reachable_to_open_pickups: unique.len() as u32,
            exclusive_confirmed_matches: total_matches,
            open_requests_without_confirmed_match: total_unmatched,
            modeled_unmatched_exact: exact.then_some(total_unmatched),
        });
        for (i, z) in result.zones.iter_mut().enumerate() {
            if z.protected {
                continue;
            }
            let probe = w.probes.iter().position(|&x| x == i).map(|j| &r.probe[j]);
            let unmatched = counts[i] - matched[i];
            z.horizons.get_or_insert_with(Vec::new).push(ZoneHorizon {
                pickup_horizon_seconds: h,
                confirmed_reachable_to_probe: probe
                    .map(|row| row.iter().filter(|c| c.within(h).is_some()).count() as u32),
                confirmed_reachable_to_open_pickups: reachable[i].len() as u32,
                exclusive_confirmed_matches: matched[i],
                open_requests_without_confirmed_match: unmatched,
                modeled_unmatched_exact: exact.then_some(unmatched),
                uncertain_pickup_cells: uncertain[i],
                uncertain_probe_cells: probe
                    .map(|row| row.iter().filter(|c| **c == Cell::Unknown).count() as u32),
            });
        }
    }
    result.market_horizons = Some(market);
    Ok(())
}

impl App {
    async fn market_balance(
        &self,
        tenant: TenantId,
        reference: PolicyRef,
    ) -> Result<Balance, DomainError> {
        let store = self.demand.as_ref().ok_or(DomainError::Unavailable)?;
        let permit = self
            .permits
            .clone()
            .try_acquire_owned()
            .map_err(|_| DomainError::Unavailable)?;
        let deadline = Instant::now() + self.timeout;
        tokio::time::timeout(self.timeout, async {
            let input = store
                .market_balance_input(tenant, reference.clone(), self.runtime_mode)
                .await?;
            let Some(engine) = self.eta.as_ref().cloned() else {
                return Ok(base(&input, self.runtime_mode, Status::GraphUnavailable));
            };
            let Some((graph, traffic)) = self.traffic.as_ref() else {
                return Ok(base(&input, self.runtime_mode, Status::GraphUnavailable));
            };
            if engine.graph_sha() != input.policy.graph_sha256
                || graph.sha() != input.policy.graph_sha256
            {
                return Ok(base(&input, self.runtime_mode, Status::GraphChanged));
            }
            let generation = traffic.traffic_generation(tenant, graph.sha()).await?;
            let eval = now_ms();
            if !(0..ADVICE_TTL_MS).contains(&eval.saturating_sub(input.as_of_ms)) {
                return Ok(base(&input, self.runtime_mode, Status::Expired));
            }
            if let Err(status) = work(&input, eval) {
                return Ok(base(&input, self.runtime_mode, status));
            }
            let cpu = self
                .eta_permits
                .clone()
                .try_acquire_owned()
                .map_err(|_| DomainError::Unavailable)?;
            // Keep admission permits alive until CPU work actually completes, even
            // when the HTTP caller times out. No background unbounded work.
            let (input, routed, permit) = tokio::task::spawn_blocking(move || {
                let _cpu = cpu;
                let routed = match work(&input, eval) {
                    Ok(w) => route_matrix(&input, &w, &engine, generation, eval, deadline),
                    Err(_) => Err(DomainError::Internal),
                };
                (input, routed, permit)
            })
            .await
            .map_err(|_| DomainError::Internal)?;
            let _permit = permit;
            let routed = match routed {
                Ok(r) => r,
                Err(DomainError::Unavailable) => {
                    return Ok(base(&input, self.runtime_mode, Status::RouteBudget))
                }
                Err(e) => return Err(e),
            };
            let fresh = store
                .market_balance_input(tenant, reference, self.runtime_mode)
                .await?;
            let now = now_ms();
            if !input.unchanged(&fresh) {
                return Ok(base(&fresh, self.runtime_mode, Status::EvidenceChanged));
            }
            let w = match work(&fresh, now) {
                Ok(w) => w,
                Err(status) => return Ok(base(&fresh, self.runtime_mode, status)),
            };
            let mut until = (input.as_of_ms + ADVICE_TTL_MS).min(input.policy.valid_until_ms);
            for c in &w.cars {
                until = until
                    .min(c.lease_until_ms)
                    .min(c.fix_recorded_at_ms + FRESH_MS);
            }
            for p in w.pickups {
                until = until.min(p.request_deadline_ms);
            }
            if let Some(route) = &routed.route_evaluation {
                if let Some(window) = &route.traffic_window {
                    if route.traffic_status == TrafficValidity::Fresh {
                        until = until.min(window.expires_at_ms);
                    }
                    if route.traffic_status == TrafficValidity::NotYetValid {
                        until = until.min(window.as_of_ms);
                    }
                }
            }
            // Recheck the generation identity, not just the TTL. Do not mix
            // new traffic with results derived from the old generation.
            let current = traffic.traffic_generation(tenant, graph.sha()).await?;
            let current_identity = current
                .as_ref()
                .map(|g| (g.meta.as_of_ms, g.meta.expires_at_ms));
            let earlier_identity = routed
                .route_evaluation
                .as_ref()
                .and_then(|e| e.traffic_window.as_ref())
                .map(|g| (g.as_of_ms, g.expires_at_ms));
            if routed.route_evaluation.is_some() && current_identity != earlier_identity {
                return Ok(base(&fresh, self.runtime_mode, Status::EvidenceChanged));
            }
            if now_ms() >= until || now_ms() < input.as_of_ms {
                return Ok(base(&fresh, self.runtime_mode, Status::Expired));
            }
            let mut result = base(
                &input,
                self.runtime_mode,
                if routed.diagnostics.uncertain_cells == 0 {
                    Status::Ready
                } else {
                    Status::PartialRouteEvidence
                },
            );
            summarize(&mut result, &w, &routed)?;
            result.rechecked_at_ms = Some(fresh.as_of_ms);
            result.valid_until_ms = Some(until);
            result.route_evaluation = routed.route_evaluation;
            result.diagnostics = routed.diagnostics;
            if now_ms() >= until {
                return Ok(base(&fresh, self.runtime_mode, Status::Expired));
            }
            Ok(result)
        })
        .await
        .map_err(|_| DomainError::Unavailable)?
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use spector_fleet::{ProviderKind, ServiceClass};
    use spector_telemetry::Coordinate;
    use uuid::Uuid;
    const NOW: i64 = 1_800_000_012_345;

    fn car(id: u128, lon: f64) -> Candidate {
        Candidate {
            session_id: Uuid::from_u128(id),
            session_revision: 1,
            fleet_id: Uuid::from_u128(100),
            driver_id: Uuid::from_u128(200 + id),
            vehicle_id: Uuid::from_u128(300 + id),
            provider_kind: ProviderKind::Partner,
            service_class: ServiceClass::Comfort,
            passenger_seats: 4,
            wheelchair_accessible: false,
            lease_until_ms: NOW + 60_000,
            coordinate: Coordinate { lon, lat: 24.7 },
            fix_recorded_at_ms: NOW - 100,
            fix_age_ms: 100,
            accuracy_m: 3.,
            distance_m: 10.,
        }
    }
    fn fixture() -> MarketBalanceInput {
        let zones = vec![
            Zone {
                id: "west".into(),
                west: 46.65,
                south: 24.69,
                east: 46.67,
                north: 24.71,
            },
            Zone {
                id: "east".into(),
                west: 46.67,
                south: 24.69,
                east: 46.69,
                north: 24.71,
            },
        ];
        let p = PositioningPolicy {
            schema_version: POSITIONING_SCHEMA,
            reference: PolicyRef {
                policy_id: "test".into(),
                version: 1,
            },
            graph_sha256: "a".repeat(64),
            source: PolicySource::Synthetic,
            approval_ref: "fixture".into(),
            valid_from_ms: NOW - 10_000,
            valid_until_ms: NOW + 1_000_000,
            analysis: AnalysisRequest {
                market: "ruh".into(),
                service_class: ServiceClass::Comfort,
                zones,
                trips_per_vehicle: 1,
                reserve_vehicles_per_zone: 1,
            },
            demand_scope: DemandScope::OnlineOnly,
            staging: vec![StagingPoint {
                zone_id: "east".into(),
                coordinate: Coordinate {
                    lon: 46.68,
                    lat: 24.7,
                },
                approval_ref: "fixture".into(),
            }],
            restricted_areas: vec![],
            max_relocations: 4,
            max_deadhead_seconds: 300,
            max_deadhead_meters: 1000,
            economics: Economics {
                fuel_and_vehicle_halalas_per_km: 100,
                driver_time_halalas_per_minute: 10,
                assumed_incremental_trip_margin_halalas: 1000,
                max_move_cost_halalas: 500,
                min_net_benefit_halalas: 100,
            },
        };
        let pickup = |i: usize, lon: f64| PendingPickup {
            id: format!("p{i}"),
            revision: 1,
            zone_index: i,
            created_at_ms: NOW - 500,
            pickup: Coordinate { lon, lat: 24.7 },
            dropoff: Coordinate {
                lon: 46.68,
                lat: 24.7,
            },
            passenger_count: 1,
            wheelchair_accessible: false,
            request_deadline_ms: NOW + 10_000,
            assignment_attempts: 0,
            previously_offered_driver_ids: vec![],
        };
        MarketBalanceInput {
            as_of_ms: NOW,
            policy: p,
            supply: vec![
                ZoneSupply {
                    candidates: vec![car(1, 46.66)],
                    censored: false,
                    protected: false,
                    pending_requests: Some(1),
                },
                ZoneSupply {
                    candidates: vec![],
                    censored: false,
                    protected: false,
                    pending_requests: Some(1),
                },
            ],
            open_pickups: Some(vec![pickup(0, 46.66), pickup(1, 46.68)]),
            open_counts: Some(vec![1, 1]),
            recent_online_arrivals: Some(vec![[2, 3, 5], [1, 2, 4]]),
        }
    }
    fn solve(input: &MarketBalanceInput, pickup: Vec<Vec<Cell>>, probe: Vec<Vec<Cell>>) -> Balance {
        let w = work(input, NOW).unwrap();
        let mut result = base(input, RuntimeMode::Sandbox, Status::Ready);
        summarize(
            &mut result,
            &w,
            &Routed {
                pickup,
                probe,
                route_evaluation: None,
                diagnostics: Diagnostics::default(),
            },
        )
        .unwrap();
        result
    }
    #[test]
    fn overlapping_reachability_is_not_double_counted() {
        let input = fixture();
        let result = solve(
            &input,
            vec![vec![Cell::Routed(100)], vec![Cell::Routed(200)]],
            vec![vec![Cell::Routed(250)]],
        );
        let m = &result.market_horizons.as_ref().unwrap()[0];
        assert_eq!(m.unique_confirmed_reachable_to_open_pickups, 1);
        assert_eq!(m.exclusive_confirmed_matches, 1);
        assert_eq!(m.modeled_unmatched_exact, Some(1));
        assert_eq!(
            result
                .zones
                .iter()
                .map(|z| z.horizons.as_ref().unwrap()[0].confirmed_reachable_to_open_pickups)
                .sum::<u32>(),
            2
        );
        assert_eq!(
            result.zones[1].horizons.as_ref().unwrap()[0].confirmed_reachable_to_probe,
            Some(1)
        );
        assert_eq!(
            result.zones[0].horizons.as_ref().unwrap()[0].confirmed_reachable_to_probe,
            None
        );
        assert_eq!(result.zones[0].observed_online_arrivals_last_5m, Some(2));
        let json = serde_json::to_string(&result).unwrap();
        assert!(
            !json.contains("session_id") && !json.contains("vehicle_id") && !json.contains("p0")
        );
        assert!(!result.automatic_price_adjustment);
    }
    #[test]
    fn cardinality_first_then_eta_and_boundary() {
        let mut input = fixture();
        input.supply[1].candidates.push(car(2, 46.68));
        let result = solve(
            &input,
            vec![
                vec![Cell::Routed(12), Cell::Routed(300)],
                vec![Cell::Routed(50), Cell::Routed(301)],
            ],
            vec![vec![Cell::Routed(301), Cell::Routed(300)]],
        );
        let m = result.market_horizons.unwrap();
        assert_eq!(m[0].exclusive_confirmed_matches, 2);
        assert_eq!(m[1].exclusive_confirmed_matches, 2);
        assert_eq!(
            result.zones[0].horizons.as_ref().unwrap()[0].exclusive_confirmed_matches,
            1
        );
        assert_eq!(
            result.zones[1].horizons.as_ref().unwrap()[0].confirmed_reachable_to_probe,
            Some(1)
        );
        assert_eq!(
            result.zones[1].horizons.as_ref().unwrap()[1].confirmed_reachable_to_probe,
            Some(2)
        );
    }
    #[test]
    fn unknown_is_not_zero_or_exact_deficit() {
        let input = fixture();
        let result = solve(
            &input,
            vec![vec![Cell::Unknown], vec![Cell::Routed(901)]],
            vec![vec![Cell::Unknown]],
        );
        let m = result.market_horizons.unwrap();
        assert_eq!(m[0].exclusive_confirmed_matches, 0);
        assert_eq!(m[0].open_requests_without_confirmed_match, 2);
        assert_eq!(m[0].modeled_unmatched_exact, None);
        assert_eq!(m[2].exclusive_confirmed_matches, 0);
        assert_eq!(m[3].exclusive_confirmed_matches, 1);
        assert_eq!(
            result.zones[1].horizons.as_ref().unwrap()[0].uncertain_probe_cells,
            Some(1)
        );
        assert_eq!(
            result.zones[1].horizons.as_ref().unwrap()[0].modeled_unmatched_exact,
            None
        );
    }
    #[test]
    fn protected_pool_and_class_eligibility() {
        let mut input = fixture();
        input.supply[0].protected = true;
        input.open_pickups.as_mut().unwrap().remove(0);
        let result = solve(&input, vec![vec![]], vec![vec![]]);
        assert!(result.zones[0].horizons.is_none());
        assert_eq!(result.zones[0].open_online_requests, Some(1));
        assert_eq!(
            result.market_horizons.unwrap()[0].exclusive_confirmed_matches,
            0
        );
        let mut p = input.open_pickups.unwrap().remove(0);
        let c = car(1, 46.66);
        p.wheelchair_accessible = true;
        assert!(!p.eligible(&c));
        p.wheelchair_accessible = false;
        p.passenger_count = 5;
        assert!(!p.eligible(&c));
        p.passenger_count = 4;
        assert!(p.eligible(&c));
        p.previously_offered_driver_ids
            .push(c.driver_id.to_string());
        assert!(!p.eligible(&c));
    }
    #[test]
    fn stale_duplicate_and_censored_fail_closed() {
        let mut a = fixture();
        a.supply[0].candidates[0].fix_recorded_at_ms = NOW - FRESH_MS;
        assert!(matches!(work(&a, NOW), Err(Status::EvidenceChanged)));
        a = fixture();
        let mut dup = car(2, 46.68);
        dup.driver_id = a.supply[0].candidates[0].driver_id;
        a.supply[1].candidates.push(dup);
        assert!(matches!(work(&a, NOW), Err(Status::EvidenceChanged)));
        a = fixture();
        a.supply[1].censored = true;
        assert!(matches!(work(&a, NOW), Err(Status::PoolCensored)));
        a = fixture();
        a.open_pickups = None;
        assert!(matches!(work(&a, NOW), Err(Status::PoolCensored)));
        let result = base(&a, RuntimeMode::Sandbox, Status::PoolCensored);
        assert!(result.market_horizons.is_none());
        assert!(result.zones[0].horizons.is_none());
    }
    #[test]
    fn budget_is_fail_closed_not_biased_sample() {
        let mut a = fixture();
        a.supply[0].candidates = (1..=MAX_BALANCE_VEHICLES as u128 + 1)
            .map(|i| car(i, 46.66))
            .collect();
        assert!(matches!(work(&a, NOW), Err(Status::RouteBudget)));
        a = fixture();
        a.supply[0].candidates = (1..=100).map(|i| car(i, 46.66)).collect();
        let sample = a.open_pickups.as_ref().unwrap()[0].clone();
        a.open_pickups = Some(
            (0..6)
                .map(|i| PendingPickup {
                    id: format!("trip{i}"),
                    ..sample.clone()
                })
                .collect(),
        );
        a.open_counts = Some(vec![6, 0]);
        assert!(matches!(work(&a, NOW), Err(Status::RouteBudget)));
    }
    #[test]
    fn full_recheck_includes_unmatched_supply_and_arrivals() {
        let input = fixture();
        let mut fresh = input.clone();
        assert!(input.unchanged(&fresh));
        fresh.supply[0].candidates[0].session_revision += 1;
        assert!(!input.unchanged(&fresh));
        fresh = input.clone();
        fresh.open_pickups.as_mut().unwrap()[1].revision += 1;
        assert!(!input.unchanged(&fresh));
        fresh = input.clone();
        fresh.recent_online_arrivals.as_mut().unwrap()[0][0] += 1;
        assert!(!input.unchanged(&fresh));
        assert!(matches!(
            work(&input, NOW + 10_000),
            Err(Status::EvidenceChanged)
        ));
    }
}
