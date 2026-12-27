//! CORE-06 operator endpoints. Compose existing ETA + Hungarian assignment;
//! no duplicate route search, supply reservation, automatic movement or pricing.
use super::*;
use spector_core::{contracts::RouteEvaluation, RuntimeMode, TenantId};
use spector_demand::*;
use spector_eta::{EtaEngine, EtaError, RouteEtaRequest};
use spector_fleet::Candidate;
use spector_telemetry::{now_ms, FRESH_MS};
use std::{collections::BTreeMap, time::Instant};

pub(super) fn routes() -> Router<App> {
    Router::new()
        .route("/v1/demand/v2/policies", post(publish))
        .route("/v1/demand/v2/offline-observations", post(offline))
        .route("/v1/demand/v2/snapshot", post(snapshot_api))
        .route("/v1/demand/v2/positioning", post(position))
}
async fn publish(
    State(app): State<App>,
    h: HeaderMap,
    v: Result<Json<PositioningPolicy>, JsonRejection>,
) -> Response {
    async {
        let principal = app
            .authenticate(credentials(&h))
            .map_err(|e| ApiError(e).into_response())?;
        principal
            .require_write()
            .map_err(|e| ApiError(e).into_response())?;
        let req = body(v)?;
        let s = store(&app).map_err(IntoResponse::into_response)?;
        let r = timed(
            &app,
            s.positioning_publish(principal.tenant, req, app.runtime_mode),
        )
        .await
        .map_err(IntoResponse::into_response)?;
        Ok::<_, Response>(
            (
                if r.replayed {
                    StatusCode::OK
                } else {
                    StatusCode::CREATED
                },
                Json(r),
            )
                .into_response(),
        )
    }
    .await
    .unwrap_or_else(|r| r)
}
async fn offline(
    State(app): State<App>,
    h: HeaderMap,
    v: Result<Json<OfflineObservation>, JsonRejection>,
) -> Response {
    async {
        let principal = app
            .authenticate(credentials(&h))
            .map_err(|e| ApiError(e).into_response())?;
        principal
            .require_write()
            .map_err(|e| ApiError(e).into_response())?;
        let req = body(v)?;
        let s = store(&app).map_err(IntoResponse::into_response)?;
        let r = timed(
            &app,
            s.positioning_offline(principal.tenant, req, app.runtime_mode),
        )
        .await
        .map_err(IntoResponse::into_response)?;
        Ok::<_, Response>(
            (
                if r.replayed {
                    StatusCode::OK
                } else {
                    StatusCode::CREATED
                },
                Json(r),
            )
                .into_response(),
        )
    }
    .await
    .unwrap_or_else(|r| r)
}
async fn snapshot_api(
    State(app): State<App>,
    h: HeaderMap,
    v: Result<Json<PolicyRef>, JsonRejection>,
) -> Response {
    async {
        let p = app
            .authenticate(credentials(&h))
            .map_err(|e| ApiError(e).into_response())?;
        let req = body(v)?;
        let s = store(&app).map_err(IntoResponse::into_response)?;
        let r = timed(&app, s.positioning_input(p.tenant, req, app.runtime_mode))
            .await
            .map_err(IntoResponse::into_response)?;
        Ok::<_, Response>(Json(r.snapshot).into_response())
    }
    .await
    .unwrap_or_else(|r| r)
}
async fn position(
    State(app): State<App>,
    h: HeaderMap,
    v: Result<Json<PolicyRef>, JsonRejection>,
) -> Response {
    async {
        let p = app
            .authenticate(credentials(&h))
            .map_err(|e| ApiError(e).into_response())?;
        let req = body(v)?;
        let r = app
            .positioning(p.tenant, req)
            .await
            .map_err(|e| ApiError(e).into_response())?;
        Ok::<_, Response>(Json(r).into_response())
    }
    .await
    .unwrap_or_else(|r| r)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
enum Status {
    NoConservativeBalance,
    GraphUnavailable,
    GraphChanged,
    RouteBudget,
    NoFeasibleMove,
    SupplyChanged,
    Expired,
    Advisory,
}
#[derive(Debug, Clone, Copy)]
struct Cell {
    seconds: u32,
    meters: u32,
    cost: u32,
    benefit: u32,
}
#[derive(Debug, Clone)]
struct Origin {
    zone: usize,
    candidate: Candidate,
}
#[derive(Debug)]
struct MatrixWork {
    origins: Vec<Origin>,
    destinations: Vec<usize>,
    slots: Vec<usize>,
}
/// Choose a bounded, deterministic subset of donors without exhausting any
/// donor's conservative headroom. Round-robin recipients and donor zones.
/// No global optimum claim outside this bounded subset.
fn work(input: &PositioningInput, now: i64) -> MatrixWork {
    let zones = &input.snapshot.zones;
    let max = input.policy.max_relocations as usize;
    let mut recipient: Vec<_> = (0..zones.len())
        .filter(|&i| zones[i].conservative_recipient_need > 0)
        .collect();
    recipient.sort_by(|&a, &b| {
        zones[b]
            .conservative_recipient_need
            .cmp(&zones[a].conservative_recipient_need)
            .then(zones[a].zone.id.cmp(&zones[b].zone.id))
    });
    let mut slots = vec![];
    let mut remaining: Vec<_> = zones
        .iter()
        .map(|z| z.conservative_recipient_need)
        .collect();
    while slots.len() < max && recipient.iter().any(|&i| remaining[i] > 0) {
        for &i in &recipient {
            if slots.len() == max {
                break;
            }
            if remaining[i] > 0 {
                slots.push(i);
                remaining[i] -= 1
            }
        }
    }
    recipient.retain(|i| slots.contains(i));
    let max_origins = if recipient.is_empty() {
        0
    } else {
        max.min(MAX_ROUTE_CELLS / recipient.len())
    };
    let mut donors: Vec<_> = (0..zones.len())
        .filter(|&i| zones[i].conservative_donor_budget > 0)
        .collect();
    donors.sort_by(|&a, &b| {
        zones[b]
            .conservative_donor_budget
            .cmp(&zones[a].conservative_donor_budget)
            .then(zones[a].zone.id.cmp(&zones[b].zone.id))
    });
    let mut per_zone: Vec<Vec<Candidate>> = input
        .supply
        .iter()
        .map(|s| {
            s.candidates
                .iter()
                .filter(|c| {
                    (0..FRESH_MS).contains(&now.saturating_sub(c.fix_recorded_at_ms))
                        && c.lease_until_ms > now
                })
                .cloned()
                .collect()
        })
        .collect();
    for &i in &donors {
        // Deterministic bounded sample prioritizes proximity to a target staging point
        // only for candidate selection; it is never substituted for route cost.
        let distance = |c: &Candidate| {
            recipient
                .iter()
                .filter_map(|&j| input.policy.staging_point(&zones[j].zone.id))
                .map(|p| p.coordinate.distance_m(c.coordinate))
                .fold(f64::INFINITY, f64::min)
        };
        per_zone[i].sort_by(|a, b| {
            distance(a)
                .total_cmp(&distance(b))
                .then(a.session_id.cmp(&b.session_id))
        });
        per_zone[i].truncate(zones[i].conservative_donor_budget as usize);
        per_zone[i].reverse();
    }
    let mut origins = vec![];
    while origins.len() < max_origins && donors.iter().any(|&i| !per_zone[i].is_empty()) {
        for &i in &donors {
            if origins.len() == max_origins {
                break;
            }
            if let Some(candidate) = per_zone[i].pop() {
                origins.push(Origin { zone: i, candidate });
            }
        }
    }
    MatrixWork {
        origins,
        destinations: recipient,
        slots,
    }
}
#[derive(Debug, Clone, serde::Serialize)]
struct Recommendation {
    // Operator-private opaque session handle. No driver ID/GPS or raw route geometry.
    session_id: String,
    session_revision: i64,
    from_zone: String,
    to_zone: String,
    driving_seconds: u32,
    road_distance_m: u32,
    scenario_move_cost_halalas: u32,
    scenario_net_benefit_halalas: u32,
}
#[derive(Debug, Clone)]
struct Chosen {
    origin: usize,
    target_zone: usize,
    cost: Cell,
}
#[derive(Debug, Clone, serde::Serialize, Default)]
struct MatrixDiagnostics {
    origins: usize,
    destination_zones: usize,
    route_cells: usize,
    feasible_cells: usize,
    no_route_cells: usize,
    policy_filtered_cells: usize,
}
#[derive(Debug, Clone, serde::Serialize)]
struct Transfer {
    from_zone: String,
    to_zone: String,
    vehicle_count: u32,
    road_distance_m: u64,
    driving_seconds: u64,
    scenario_move_cost_halalas: u64,
    scenario_net_benefit_halalas: u64,
}
#[derive(Debug, Clone, serde::Serialize)]
struct Comparison {
    zones_with_known_target_and_supply: usize,
    no_relocation_point_deficit_vehicles: u32,
    advisory_point_deficit_vehicles: u32,
    advised_vehicles: u32,
    no_relocation_deadhead_distance_m: u64,
    advisory_deadhead_distance_m: u64,
    advisory_deadhead_seconds: u64,
    scenario_move_cost_halalas: u64,
    scenario_net_benefit_halalas: u64,
}
#[derive(Debug, serde::Serialize)]
struct PositioningResponse {
    schema_version: u32,
    runtime_mode: RuntimeMode,
    snapshot: DemandSnapshot,
    status: Status,
    route_evaluation: Option<RouteEvaluation>,
    route_assumption: &'static str,
    diagnostics: MatrixDiagnostics,
    rechecked_at_ms: Option<i64>,
    valid_until_ms: Option<i64>,
    /// Aggregates for Hub. No recommendation reserves a session.
    transfers: Vec<Transfer>,
    recommendations: Vec<Recommendation>,
    comparison: Comparison,
    advisory_only: bool,
}
fn base(input: PositioningInput, status: Status) -> PositioningResponse {
    let deficit = input
        .snapshot
        .zones
        .iter()
        .filter_map(|z| z.point_deficit)
        .sum::<u32>();
    let known = input
        .snapshot
        .zones
        .iter()
        .filter(|z| z.point_deficit.is_some())
        .count();
    PositioningResponse {
        schema_version: POSITIONING_SCHEMA,
        runtime_mode: input.snapshot.runtime_mode,
        snapshot: input.snapshot,
        status,
        route_evaluation: None,
        route_assumption: "static_baseline_avoid_tolls_not_traffic_forecast",
        diagnostics: MatrixDiagnostics::default(),
        rechecked_at_ms: None,
        valid_until_ms: None,
        transfers: vec![],
        recommendations: vec![],
        comparison: Comparison {
            zones_with_known_target_and_supply: known,
            no_relocation_point_deficit_vehicles: deficit,
            advisory_point_deficit_vehicles: deficit,
            advised_vehicles: 0,
            no_relocation_deadhead_distance_m: 0,
            advisory_deadhead_distance_m: 0,
            advisory_deadhead_seconds: 0,
            scenario_move_cost_halalas: 0,
            scenario_net_benefit_halalas: 0,
        },
        advisory_only: true,
    }
}
struct Routed {
    work: MatrixWork,
    chosen: Vec<Chosen>,
    evaluation: Option<RouteEvaluation>,
    diag: MatrixDiagnostics,
}
/// Same Maps ETA engine, directed cost matrix from actual eligible vehicle fixes
/// to individually approved staging points. Static routes intentionally avoid
/// treating current traffic as a forecast for future relocation.
fn route_work(
    input: &PositioningInput,
    w: MatrixWork,
    engine: &EtaEngine,
    eval: i64,
    deadline: Instant,
) -> Result<Routed, DomainError> {
    let p = &input.policy;
    let zones = &input.snapshot.zones;
    let mut diag = MatrixDiagnostics {
        origins: w.origins.len(),
        destination_zones: w.destinations.len(),
        ..Default::default()
    };
    let mut matrix = vec![vec![None; w.destinations.len()]; w.origins.len()];
    let mut evaluation = None;
    for (i, o) in w.origins.iter().enumerate() {
        for (j, &dest) in w.destinations.iter().enumerate() {
            if Instant::now() >= deadline {
                return Err(DomainError::Unavailable);
            }
            let staging = p
                .staging_point(&zones[dest].zone.id)
                .ok_or(DomainError::Internal)?;
            diag.route_cells += 1;
            let routed = match engine.route(
                RouteEtaRequest {
                    graph_sha256: p.graph_sha256.clone(),
                    origin: o.candidate.coordinate,
                    destination: staging.coordinate,
                    avoid_tolls: true,
                },
                None,
                eval,
            ) {
                Ok(r) => r,
                Err(EtaError::NoRoute) => {
                    diag.no_route_cells += 1;
                    continue;
                }
                Err(EtaError::Budget) => return Err(DomainError::Unavailable),
                Err(_) => return Err(DomainError::Internal),
            };
            let e = spector_dispatch::project_route_context(&p.graph_sha256, &routed.context)
                .map_err(|_| DomainError::Internal)?;
            if evaluation.as_ref().is_some_and(|old| old != &e) {
                return Err(DomainError::Internal);
            }
            evaluation = Some(e);
            let r = routed.leg.route;
            let secs =
                u32::try_from(routed.leg.driving_seconds).map_err(|_| DomainError::Internal)?;
            if !r.distance_m.is_finite() || r.distance_m < 0. || r.distance_m > f64::from(u32::MAX)
            {
                return Err(DomainError::Internal);
            }
            let meters = r.distance_m.ceil() as u32;
            if r.uses_toll_road
                || !r.origin_snap.distance_m.is_finite()
                || r.origin_snap.distance_m < 0.
                || !r.destination_snap.distance_m.is_finite()
                || r.destination_snap.distance_m < 0.
                || r.origin_snap.distance_m > STAGING_SNAP_MAX_M
                || r.destination_snap.distance_m > STAGING_SNAP_MAX_M
                || !zones[o.zone].zone.contains(r.origin_snap.coordinate)
                || !zones[dest].zone.contains(r.destination_snap.coordinate)
                || secs > p.max_deadhead_seconds
                || meters > p.max_deadhead_meters
                || eval + i64::from(secs) * 1000 >= input.snapshot.schedule.forecast.start_ms
                || p.economics.cost(meters, secs).is_none()
            {
                diag.policy_filtered_cells += 1;
                continue;
            }
            let (cost, benefit) = p
                .economics
                .cost(meters, secs)
                .ok_or(DomainError::Internal)?;
            matrix[i][j] = Some(Cell {
                seconds: secs,
                meters,
                cost,
                benefit,
            });
            diag.feasible_cells += 1;
        }
    }
    // Recipient demand slots -> unique available vehicles. Reuse CORE-04's
    // cardinality first, total road seconds second bounded Hungarian solver.
    let costs: Vec<Vec<Option<u32>>> = w
        .slots
        .iter()
        .map(|dest| {
            let j = w
                .destinations
                .iter()
                .position(|i| i == dest)
                .ok_or(DomainError::Internal)?;
            Ok(matrix.iter().map(|row| row[j].map(|c| c.seconds)).collect())
        })
        .collect::<Result<_, DomainError>>()?;
    if Instant::now() >= deadline {
        return Err(DomainError::Unavailable);
    }
    let matches =
        spector_dispatch::minimum_pickup_assignment(&costs).map_err(|_| DomainError::Internal)?;
    let mut chosen = vec![];
    for (r, origin) in matches.into_iter().enumerate() {
        if let Some(i) = origin {
            let dest = w.slots[r];
            let j = w
                .destinations
                .iter()
                .position(|&z| z == dest)
                .ok_or(DomainError::Internal)?;
            chosen.push(Chosen {
                origin: i,
                target_zone: dest,
                cost: matrix[i][j].ok_or(DomainError::Internal)?,
            });
        }
    }
    Ok(Routed {
        work: w,
        chosen,
        evaluation,
        diag,
    })
}
fn unchanged(input: &PositioningInput, fresh: &[ZoneSupply], r: &Routed, now: i64) -> bool {
    if fresh.len() != input.supply.len() {
        return false;
    }
    if input.supply.iter().zip(fresh).any(|(a, b)| {
        a.censored != b.censored
            || a.protected != b.protected
            || a.pending_requests != b.pending_requests
            || a.candidates.len() != b.candidates.len()
    }) {
        return false;
    }
    for c in &r.chosen {
        let o = &r.work.origins[c.origin];
        let a = &o.candidate;
        if fresh[o.zone].protected
            || fresh[c.target_zone].protected
            || now + i64::from(c.cost.seconds) * 1000 >= input.snapshot.schedule.forecast.start_ms
            || !fresh[o.zone].candidates.iter().any(|b| {
                a.session_id == b.session_id
                    && a.session_revision == b.session_revision
                    && a.vehicle_id == b.vehicle_id
                    && a.driver_id == b.driver_id
                    && a.fix_recorded_at_ms == b.fix_recorded_at_ms
                    && a.coordinate == b.coordinate
                    && (0..FRESH_MS).contains(&now.saturating_sub(b.fix_recorded_at_ms))
                    && b.lease_until_ms > now
            })
        {
            return false;
        }
    }
    true
}
fn respond(input: PositioningInput, r: Routed, checked: i64) -> PositioningResponse {
    let mut result = base(
        input,
        if r.chosen.is_empty() {
            Status::NoFeasibleMove
        } else {
            Status::Advisory
        },
    );
    result.route_evaluation = r.evaluation;
    result.diagnostics = r.diag;
    result.rechecked_at_ms = Some(checked);
    let mut grouped: BTreeMap<(String, String), Transfer> = BTreeMap::new();
    for c in &r.chosen {
        let o = &r.work.origins[c.origin];
        let from = result.snapshot.zones[o.zone].zone.id.clone();
        let to = result.snapshot.zones[c.target_zone].zone.id.clone();
        let m = c.cost;
        result.recommendations.push(Recommendation {
            session_id: o.candidate.session_id.to_string(),
            session_revision: o.candidate.session_revision,
            from_zone: from.clone(),
            to_zone: to.clone(),
            driving_seconds: m.seconds,
            road_distance_m: m.meters,
            scenario_move_cost_halalas: m.cost,
            scenario_net_benefit_halalas: m.benefit,
        });
        let g = grouped
            .entry((from.clone(), to.clone()))
            .or_insert(Transfer {
                from_zone: from,
                to_zone: to,
                vehicle_count: 0,
                road_distance_m: 0,
                driving_seconds: 0,
                scenario_move_cost_halalas: 0,
                scenario_net_benefit_halalas: 0,
            });
        g.vehicle_count += 1;
        g.road_distance_m += u64::from(m.meters);
        g.driving_seconds += u64::from(m.seconds);
        g.scenario_move_cost_halalas += u64::from(m.cost);
        g.scenario_net_benefit_halalas += u64::from(m.benefit);
        result.comparison.advised_vehicles += 1;
        result.comparison.advisory_point_deficit_vehicles = result
            .comparison
            .advisory_point_deficit_vehicles
            .saturating_sub(1);
        result.comparison.advisory_deadhead_distance_m += u64::from(m.meters);
        result.comparison.advisory_deadhead_seconds += u64::from(m.seconds);
        result.comparison.scenario_move_cost_halalas += u64::from(m.cost);
        result.comparison.scenario_net_benefit_halalas += u64::from(m.benefit);
    }
    result.transfers = grouped.into_values().collect();
    if !r.chosen.is_empty() {
        result.valid_until_ms = r
            .chosen
            .iter()
            .map(|c| {
                let o = &r.work.origins[c.origin];
                (o.candidate.fix_recorded_at_ms + FRESH_MS)
                    .min(o.candidate.lease_until_ms)
                    .min(
                        result.snapshot.schedule.forecast.start_ms
                            - i64::from(c.cost.seconds) * 1000,
                    )
            })
            .min()
            .map(|x| {
                x.min(checked + ADVICE_TTL_MS)
                    .min(result.snapshot.as_of_ms + ADVICE_TTL_MS)
            });
    }
    result
}
impl App {
    async fn positioning(
        &self,
        t: TenantId,
        r: PolicyRef,
    ) -> Result<PositioningResponse, DomainError> {
        let store = self.demand.as_ref().ok_or(DomainError::Unavailable)?;
        let permit = self
            .permits
            .clone()
            .try_acquire_owned()
            .map_err(|_| DomainError::Unavailable)?;
        let deadline = Instant::now() + self.timeout;
        tokio::time::timeout(self.timeout, async {
            let input = store
                .positioning_input(t, r.clone(), self.runtime_mode)
                .await?;
            let Some(engine) = self.eta.as_ref().cloned() else {
                return Ok(base(input, Status::GraphUnavailable));
            };
            if engine.graph_sha() != input.policy.graph_sha256 {
                return Ok(base(input, Status::GraphChanged));
            }
            let eval = now_ms();
            if !(0..ADVICE_TTL_MS).contains(&eval.saturating_sub(input.snapshot.as_of_ms)) {
                return Ok(base(input, Status::Expired));
            }
            let w = work(&input, eval);
            if w.origins.is_empty() || w.slots.is_empty() {
                return Ok(base(input, Status::NoConservativeBalance));
            }
            let cpu = self
                .eta_permits
                .clone()
                .try_acquire_owned()
                .map_err(|_| DomainError::Unavailable)?;
            // Both admission permits remain owned by the worker even if the caller times out.
            let (input, routed, permit) = tokio::task::spawn_blocking(move || {
                let _cpu = cpu;
                let result = route_work(&input, w, &engine, eval, deadline);
                (input, result, permit)
            })
            .await
            .map_err(|_| DomainError::Internal)?;
            let _permit = permit;
            let routed = match routed {
                Ok(r) => r,
                Err(DomainError::Unavailable) => return Ok(base(input, Status::RouteBudget)),
                Err(e) => return Err(e),
            };
            if routed.chosen.is_empty() {
                return Ok(respond(input, routed, now_ms()));
            }
            let (checked, policy, supply) =
                store.positioning_supply(t, r, self.runtime_mode).await?;
            let now = now_ms();
            if !(0..ADVICE_TTL_MS).contains(&now.saturating_sub(input.snapshot.as_of_ms))
                || now >= policy.valid_until_ms
            {
                return Ok(base(input, Status::Expired));
            }
            if policy != input.policy || !unchanged(&input, &supply, &routed, now) {
                return Ok(base(input, Status::SupplyChanged));
            }
            let mut result = respond(input, routed, checked);
            result.valid_until_ms = result.valid_until_ms.map(|x| x.min(policy.valid_until_ms));
            if result.valid_until_ms.is_none_or(|x| x <= now) {
                // Suppress the entire recommendation, not just its expiry label.
                result.status = Status::Expired;
                result.recommendations.clear();
                result.transfers.clear();
                result.valid_until_ms = None;
                result.comparison.advisory_point_deficit_vehicles =
                    result.comparison.no_relocation_point_deficit_vehicles;
                result.comparison.advised_vehicles = 0;
                result.comparison.advisory_deadhead_distance_m = 0;
                result.comparison.advisory_deadhead_seconds = 0;
                result.comparison.scenario_move_cost_halalas = 0;
                result.comparison.scenario_net_benefit_halalas = 0;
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
    fn candidate(n: u128, lon: f64) -> Candidate {
        Candidate {
            session_id: Uuid::from_u128(n),
            session_revision: 1,
            fleet_id: Uuid::from_u128(100),
            driver_id: Uuid::from_u128(200 + n),
            vehicle_id: Uuid::from_u128(300 + n),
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
    fn fixture() -> PositioningInput {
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
        let policy = PositioningPolicy {
            schema_version: POSITIONING_SCHEMA,
            reference: PolicyRef {
                policy_id: "test".into(),
                version: 1,
            },
            graph_sha256: "a".repeat(64),
            source: PolicySource::Synthetic,
            approval_ref: "fixture".into(),
            valid_from_ms: NOW - 10000,
            valid_until_ms: NOW + 1000000,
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
        let sz = schedule(NOW).unwrap();
        let flow = |window| FlowWindow {
            window,
            complete: false,
            flows: vec![],
            suppressed_cells: 0,
        };
        let e = |count, candidates| ZoneEvidence {
            history: [[HistoryCount {
                online: Some(count),
                offline: None,
            }; HISTORY_WEEKS]; HISTORY_SLOTS],
            previous_online: count,
            previous_online_complete: true,
            previous_offline: None,
            current_online: 0,
            supply: ZoneSupply {
                candidates,
                censored: false,
                protected: false,
                pending_requests: Some(0),
            },
        };
        snapshot(
            policy,
            RuntimeMode::Sandbox,
            NOW,
            vec![
                e(
                    0,
                    vec![
                        candidate(1, 46.66),
                        candidate(2, 46.661),
                        candidate(3, 46.662),
                    ],
                ),
                e(4, vec![]),
            ],
            flow(sz.previous),
            flow(sz.current_observed),
        )
        .unwrap()
    }
    #[test]
    fn donor_reserve_is_not_assigned_and_recheck_rejects_changes() {
        let input = fixture();
        let w = work(&input, NOW);
        assert_eq!(w.origins.len(), 2);
        assert_eq!(w.slots.len(), 4);
        assert_eq!(w.destinations, vec![1]);
        let routed = Routed {
            work: w,
            chosen: vec![Chosen {
                origin: 0,
                target_zone: 1,
                cost: Cell {
                    seconds: 2,
                    meters: 100,
                    cost: 20,
                    benefit: 980,
                },
            }],
            evaluation: None,
            diag: MatrixDiagnostics::default(),
        };
        assert!(unchanged(&input, &input.supply, &routed, NOW));
        let mut changed = input.supply.clone();
        changed[0]
            .candidates
            .iter_mut()
            .find(|c| c.session_id == routed.work.origins[0].candidate.session_id)
            .unwrap()
            .session_revision += 1;
        assert!(!unchanged(&input, &changed, &routed, NOW));
        changed = input.supply.clone();
        changed[0].pending_requests = Some(1);
        assert!(!unchanged(&input, &changed, &routed, NOW));
        changed = input.supply.clone();
        changed[1].protected = true;
        assert!(!unchanged(&input, &changed, &routed, NOW));
        changed = input.supply.clone();
        changed[0].candidates.pop();
        assert!(!unchanged(&input, &changed, &routed, NOW));
        assert!(!unchanged(&input, &input.supply, &routed, NOW + FRESH_MS));
        let result = respond(input, routed, NOW);
        assert_eq!(result.comparison.no_relocation_point_deficit_vehicles, 5);
        assert_eq!(result.comparison.advisory_point_deficit_vehicles, 4);
        assert_eq!(result.comparison.scenario_move_cost_halalas, 20);
        assert_eq!(result.transfers[0].vehicle_count, 1);
        assert_eq!(result.valid_until_ms, Some(NOW + ADVICE_TTL_MS));
    }
    #[test]
    fn restricted_and_airport_zones_fail_closed() {
        let mut p = fixture().policy;
        assert!(protected_zone(
            &p,
            &p.analysis.zones[1],
            &[(
                Coordinate {
                    lon: 46.68,
                    lat: 24.7
                },
                10
            )]
        ));
        p.restricted_areas.push(p.analysis.zones[0].clone());
        assert!(protected_zone(&p, &p.analysis.zones[0], &[]));
        assert!(protected_zone(&p, &p.analysis.zones[1], &[])); // shared boundary protected
    }
}
