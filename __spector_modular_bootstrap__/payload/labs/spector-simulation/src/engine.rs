use crate::model::{hex, resolve, RoadRows};
use crate::*;
use rand::{
    distributions::{Distribution, WeightedIndex},
    SeedableRng,
};
use rand_chacha::ChaCha8Rng;
use sha2::{Digest, Sha256};
use spector_core::RuntimeMode;
use spector_dispatch::minimum_pickup_assignment;
use spector_pricing::{calculate, Breakdown, CURRENCY};
use spector_road_graph::RoadGraph;
use std::{
    cmp::Reverse,
    collections::BinaryHeap,
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
};

/// Cooperative control checked before matrix construction, during every
/// virtual dispatch chunk, and before publishing a report.
#[derive(Debug, Default)]
pub struct Control {
    cancelled: AtomicBool,
    processed: AtomicU64,
    offset: AtomicU64,
}
impl Control {
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release)
    }
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }
    pub fn processed(&self) -> u64 {
        self.processed.load(Ordering::Acquire)
    }
    pub(crate) fn set_processed(&self, n: u64) {
        self.processed
            .store(self.offset.load(Ordering::Acquire) + n, Ordering::Release);
    }
    pub(crate) fn set_offset(&self, n: u64) {
        self.offset.store(n, Ordering::Release);
    }
    pub(crate) fn check(&self) -> Result<(), SimulationError> {
        if self.is_cancelled() {
            Err(SimulationError::Cancelled)
        } else {
            Ok(())
        }
    }
}
#[derive(Clone, Copy)]
struct Ride {
    from: usize,
    to: usize,
    arrival: u32,
}
#[derive(Clone)]
pub(crate) struct PassengerLeg {
    pub(crate) leg: Leg,
    pub(crate) fare: Breakdown,
}
pub(crate) struct RoadSet {
    pub(crate) pickup: RoadRows,
    pub(crate) passenger: RoadRows,
    pub(crate) corridor: Option<CorridorStress>,
    pub(crate) regional: bool,
}
impl RoadSet {
    pub(crate) fn legacy(s: &Scenario, rows: RoadRows) -> Self {
        let mut pickup = rows.clone();
        let mut passenger = rows;
        for (i, z) in s.zones.iter().enumerate() {
            pickup[i][i] = Some(z.local_pickup);
            passenger[i][i] = Some(z.local_ride);
        }
        Self {
            pickup,
            passenger,
            corridor: None,
            regional: false,
        }
    }
    pub(crate) fn factor(&self, bps: u32, phase: usize, source: usize, dest: usize) -> u32 {
        if let Some(c) = self.corridor {
            if source == c.from && dest == c.to && (c.start_phase..c.end_phase).contains(&phase) {
                return (u64::from(bps) * u64::from(c.extra_bps)).div_ceil(10_000) as u32;
            }
        }
        bps
    }
}
pub(crate) struct PhaseRoads {
    pub(crate) pickup: RoadRows,
    pub(crate) passenger: Vec<Vec<Option<PassengerLeg>>>,
    pub(crate) regional: bool,
}
#[cfg(test)]
pub(crate) fn phase_roads(
    s: &Scenario,
    rows: &RoadRows,
    bps: u32,
    start: u32,
) -> Result<PhaseRoads, SimulationError> {
    phase_roads_prepared(s, &RoadSet::legacy(s, rows.clone()), bps, 0, start)
}
pub(crate) fn phase_roads_prepared(
    s: &Scenario,
    rows: &RoadSet,
    bps: u32,
    phase: usize,
    start: u32,
) -> Result<PhaseRoads, SimulationError> {
    let mut pickup = rows.pickup.clone();
    let mut passenger = vec![vec![None; s.zones.len()]; s.zones.len()];
    for source in 0..s.zones.len() {
        for dest in 0..s.zones.len() {
            let p = rows.pickup[source][dest];
            let r = rows.passenger[source][dest];
            let bps = rows.factor(bps, phase, source, dest);
            pickup[source][dest] = p
                .map(|v| {
                    v.scaled(bps).ok_or(SimulationError::Invalid(
                        "traffic-adjusted pickup exceeds limits",
                    ))
                })
                .transpose()?;
            if let Some(l) = r {
                let leg = l.scaled(bps).ok_or(SimulationError::Invalid(
                    "traffic-adjusted ride exceeds limits",
                ))?;
                let fare = calculate(
                    &s.tariff,
                    RuntimeMode::Sandbox,
                    u64::from(leg.meters),
                    u64::from(leg.seconds),
                    s.start_at_ms + i64::from(start) * 1000,
                )
                .map_err(|_| SimulationError::Invalid("tariff calculation failed"))?;
                passenger[source][dest] = Some(PassengerLeg { leg, fare });
            }
        }
    }
    Ok(PhaseRoads {
        pickup,
        passenger,
        regional: rows.regional,
    })
}

struct State {
    idle: Vec<u32>,
    // release second, destination zone; one outstanding record per busy car.
    busy: BinaryHeap<Reverse<(u32, usize)>>,
    peak_busy: u32,
    counts: Counts,
    zones: Vec<Counts>,
    phases: Vec<Counts>,
    histogram: Vec<u64>,
    wait_sum: u64,
    deadhead: u64,
    passenger: u64,
    busy_seconds: u64,
    projected: Money,
    completed: Money,
    ledger: HorizonLedger,
}
impl State {
    fn new(s: &Scenario) -> Self {
        Self {
            idle: s.zones.iter().map(|z| z.initial_vehicles).collect(),
            busy: BinaryHeap::new(),
            peak_busy: 0,
            counts: Counts::default(),
            zones: vec![Counts::default(); s.zones.len()],
            phases: vec![Counts::default(); s.phases.len()],
            histogram: vec![0; (s.max_pickup_seconds + s.tick_seconds + 1) as usize],
            wait_sum: 0,
            deadhead: 0,
            passenger: 0,
            busy_seconds: 0,
            projected: Money::default(),
            completed: Money::default(),
            ledger: HorizonLedger::default(),
        }
    }
    fn release(&mut self, now: u32) {
        while self.busy.peek().is_some_and(|v| v.0 .0 <= now) {
            let Reverse((_, zone)) = self.busy.pop().expect("peeked");
            self.idle[zone] += 1;
        }
    }
    fn record(&mut self, phase: usize, zone: usize, f: impl Fn(&mut Counts)) {
        f(&mut self.counts);
        f(&mut self.zones[zone]);
        f(&mut self.phases[phase]);
    }
    fn report(mut self, s: &Scenario, policy: &str) -> Result<StrategyReport, SimulationError> {
        self.release(s.horizon());
        if self.idle.iter().sum::<u32>() + self.busy.len() as u32 != s.fleet_size()
            || self.counts.assigned
                != self.counts.completed_by_horizon + self.counts.in_flight_at_horizon
            || self.busy.len() as u64 != self.counts.in_flight_at_horizon
            || self.counts.requests
                != self.counts.assigned
                    + self.counts.no_eligible_supply
                    + self.counts.no_passenger_route
            || self.counts.requests != s.total_requests()
            || self.histogram.iter().sum::<u64>() != self.counts.assigned
            || self.busy_seconds > u64::from(s.fleet_size()) * u64::from(s.horizon())
        {
            return Err(SimulationError::Internal);
        }
        self.ledger
            .finish(s, self.busy_seconds, self.counts.completed_by_horizon)?;
        let assigned = self.counts.assigned;
        let mut start = 0;
        let phases = s
            .phases
            .iter()
            .zip(self.phases)
            .map(|(p, counts)| {
                let prior = start;
                start += p.duration_seconds;
                PhaseReport {
                    name: p.name.clone(),
                    start_second: prior,
                    end_second: start,
                    counts,
                }
            })
            .collect();
        let zones = s
            .zones
            .iter()
            .zip(self.zones)
            .zip(self.idle)
            .map(|((z, origin_counts), available_at_horizon)| ZoneReport {
                zone_id: z.id.clone(),
                origin_counts,
                available_at_horizon,
            })
            .collect();
        let metrics = Metrics {
            assignment_rate_bps: rate(assigned, self.counts.requests).unwrap_or(0),
            pickup_sla_rate_bps: rate(self.counts.pickup_sla_met, assigned),
            mean_pickup_seconds: self.wait_sum.checked_div(assigned).map(|v| v as u32),
            p50_pickup_seconds: percentile(&self.histogram, assigned, 50),
            p95_pickup_seconds: percentile(&self.histogram, assigned, 95),
            deadhead_meters: self.deadhead,
            passenger_meters: self.passenger,
            busy_vehicle_seconds_in_horizon: self.busy_seconds,
            utilization_bps: rate(
                self.busy_seconds,
                u64::from(s.fleet_size()) * u64::from(s.horizon()),
            )
            .unwrap_or(0),
            projected_money: self.projected,
            completed_money: self.completed,
            horizon_ledger: Some(self.ledger),
            counts: self.counts,
        };
        Ok(StrategyReport {
            policy: policy.into(),
            metrics,
            zones,
            phases,
            peak_busy_vehicles: self.peak_busy,
        })
    }
}
fn rate(n: u64, d: u64) -> Option<u32> {
    (n * 10_000).checked_div(d).map(|v| v as u32)
}
pub(crate) fn percentile(h: &[u64], n: u64, p: u64) -> Option<u32> {
    if n == 0 {
        return None;
    }
    let rank = (n * p).div_ceil(100);
    let mut count = 0;
    h.iter()
        .position(|v| {
            count += *v;
            count >= rank
        })
        .map(|v| v as u32)
}
fn money(m: &mut Money, f: &Breakdown, cost: u64) {
    m.gross_halalas += f.total_halalas;
    m.net_halalas += f.net_halalas;
    m.vat_halalas += f.vat_halalas;
    m.platform_halalas += f.indicative_platform_halalas;
    m.supplier_halalas += f.indicative_supplier_halalas;
    m.estimated_variable_cost_halalas += cost;
    m.supplier_contribution_halalas =
        m.supplier_halalas as i64 - m.estimated_variable_cost_halalas as i64;
}
fn variable_cost(e: Economics, meters: u64, seconds: u64) -> u64 {
    (meters * u64::from(e.cost_per_km_halalas) + 500) / 1000
        + (seconds * u64::from(e.cost_per_busy_hour_halalas) + 1800) / 3600
}
// Capacity-aware greedy over zones; columns are expanded only when the
// independent lower bound is not attained. Avoid O(batch²*zones) on easy batches.
pub(crate) fn assign_zone(
    costs: &[Vec<Option<u32>>],
    idle: &[u32],
    optimal: bool,
) -> Result<Vec<Option<usize>>, SimulationError> {
    let mut available = idle.to_vec();
    let mut lower_bound_met = true;
    let mut initial = Vec::with_capacity(costs.len());
    for r in costs {
        let ideal = r
            .iter()
            .enumerate()
            .filter_map(|(z, c)| c.filter(|_| idle[z] > 0))
            .min();
        let chosen = r
            .iter()
            .enumerate()
            .filter_map(|(z, c)| c.filter(|_| available[z] > 0).map(|c| (c, z)))
            .min();
        if ideal != chosen.map(|(c, _)| c) {
            lower_bound_met = false;
        }
        if let Some((_, z)) = chosen {
            available[z] -= 1;
        }
        initial.push(chosen.map(|(_, z)| z));
    }
    if !optimal || lower_bound_met {
        return Ok(initial);
    }
    let cols: Vec<usize> = idle
        .iter()
        .enumerate()
        .flat_map(|(z, &n)| {
            let eligible = costs.iter().filter(|row| row[z].is_some()).count();
            std::iter::repeat_n(z, (n as usize).min(eligible))
        })
        .collect();
    let expanded: Vec<Vec<Option<u32>>> = costs
        .iter()
        .map(|r| cols.iter().map(|&z| r[z]).collect())
        .collect();
    let result = minimum_pickup_assignment(&expanded).map_err(|_| SimulationError::Internal)?;
    Ok(result.into_iter().map(|c| c.map(|i| cols[i])).collect())
}
struct Decision<'a> {
    scenario: &'a Scenario,
    roads: &'a PhaseRoads,
    phase: usize,
    at: u32,
    horizon: u32,
}
impl State {
    fn dispatch(
        &mut self,
        d: &Decision<'_>,
        rides: &[Ride],
        optimal: bool,
    ) -> Result<(), SimulationError> {
        self.release(d.at);
        // Each zone represents a pool of interchangeable vehicles. The exact
        // production matcher expands only eligible units on contested batches.
        let costs: Vec<Vec<Option<u32>>> = rides
            .iter()
            .map(|r| {
                let reachable = d.roads.passenger[r.from][r.to].is_some();
                (0..self.idle.len())
                    .map(|z| {
                        if !reachable {
                            return None;
                        }
                        d.roads.pickup[z][r.from]
                            .filter(|v| v.seconds <= d.scenario.max_pickup_seconds)
                            .map(|v| v.seconds)
                    })
                    .collect()
            })
            .collect();
        let matched = assign_zone(&costs, &self.idle, optimal)?;
        for (ride, chosen) in rides.iter().zip(matched) {
            let f = ride.from;
            self.record(d.phase, f, |c| c.requests += 1);
            let Some(passenger) = &d.roads.passenger[f][ride.to] else {
                self.record(d.phase, f, |c| c.no_passenger_route += 1);
                continue;
            };
            let Some(z) = chosen else {
                self.record(d.phase, f, |c| c.no_eligible_supply += 1);
                continue;
            };
            let pickup = d.roads.pickup[z][f].ok_or(SimulationError::Internal)?;
            if self.idle[z] == 0 {
                return Err(SimulationError::Internal);
            }
            self.idle[z] -= 1;
            let duration = pickup.seconds + passenger.leg.seconds;
            let release = d.at + duration;
            let wait = d.at - ride.arrival + pickup.seconds;
            self.busy.push(Reverse((release, ride.to)));
            self.peak_busy = self.peak_busy.max(self.busy.len() as u32);
            let complete = release <= d.horizon;
            self.record(d.phase, f, |c| {
                c.assigned += 1;
                if complete {
                    c.completed_by_horizon += 1
                } else {
                    c.in_flight_at_horizon += 1
                }
                if wait <= d.scenario.pickup_sla_seconds {
                    c.pickup_sla_met += 1
                }
            });
            *self
                .histogram
                .get_mut(wait as usize)
                .ok_or(SimulationError::Internal)? += 1;
            self.wait_sum += u64::from(wait);
            self.deadhead += u64::from(pickup.meters);
            self.passenger += u64::from(passenger.leg.meters);
            self.busy_seconds += u64::from(release.min(d.horizon) - d.at);
            let cost = variable_cost(
                d.scenario.economics,
                u64::from(pickup.meters) + u64::from(passenger.leg.meters),
                u64::from(duration),
            );
            money(&mut self.projected, &passenger.fare, cost);
            self.ledger.movement(pickup, d.at, d.horizon, false)?;
            self.ledger
                .movement(passenger.leg, d.at + pickup.seconds, d.horizon, true)?;
            if complete {
                self.ledger.complete(Revenue::from(&passenger.fare))?;
                money(&mut self.completed, &passenger.fare, cost);
            }
        }
        Ok(())
    }
}
fn difference(a: u64, b: u64) -> i64 {
    a as i64 - b as i64
}
/// Run both strategies in one streaming pass over the identical workload.
/// Memory is O(fleet + max_batch*zones*max_batch + fixed summary buckets),
/// not O(requests). No real clocks, external stores or network calls.
pub fn run(
    s: &Scenario,
    graph: Option<&RoadGraph>,
    control: &Control,
) -> Result<Report, SimulationError> {
    s.validate()?;
    control.check()?;
    let (rows, route_evidence) = resolve(s, graph)?;
    run_prepared(s, RoadSet::legacy(s, rows), route_evidence, control)
}
pub(crate) fn run_prepared(
    s: &Scenario,
    rows: RoadSet,
    route_evidence: RouteEvidence,
    control: &Control,
) -> Result<Report, SimulationError> {
    let scenario_sha256 = s.fingerprint()?;
    control.check()?;
    let mut a = State::new(s);
    let mut b = State::new(s);
    let mut rng = ChaCha8Rng::seed_from_u64(s.seed);
    let mut workload = Sha256::new();
    let mut phase_start = 0u32;
    let horizon = s.horizon();
    let mut processed = 0u64;
    let mut batch = Vec::with_capacity(s.batch_size);
    for (phase, p) in s.phases.iter().enumerate() {
        let roads = phase_roads_prepared(s, &rows, p.traffic_bps, phase, phase_start)?;
        let weights = WeightedIndex::new(p.flows.iter().map(|f| u64::from(f.weight)))
            .map_err(|_| SimulationError::Invalid("flow weights"))?;
        let ticks = p.duration_seconds / s.tick_seconds;
        for t in 0..ticks {
            control.check()?;
            // Exact total requests per phase, deterministically spread
            // over ticks. Within each tick, arrivals are stratified.
            let n = (u64::from(t + 1) * u64::from(p.requests) / u64::from(ticks))
                - (u64::from(t) * u64::from(p.requests) / u64::from(ticks));
            let tick_start = phase_start + t * s.tick_seconds;
            let decision = Decision {
                scenario: s,
                roads: &roads,
                phase,
                at: tick_start + s.tick_seconds,
                horizon,
            };
            a.release(decision.at);
            b.release(decision.at);
            for j in 0..n {
                let f = p.flows[weights.sample(&mut rng)];
                let arrival = tick_start + (j * u64::from(s.tick_seconds) / n) as u32;
                workload.update((f.from as u32).to_be_bytes());
                workload.update((f.to as u32).to_be_bytes());
                workload.update(arrival.to_be_bytes());
                batch.push(Ride {
                    from: f.from,
                    to: f.to,
                    arrival,
                });
                if batch.len() == s.batch_size || j + 1 == n {
                    control.check()?;
                    a.dispatch(&decision, &batch, false)?;
                    b.dispatch(&decision, &batch, true)?;
                    processed += batch.len() as u64;
                    control.set_processed(processed);
                    batch.clear();
                }
            }
        }
        phase_start += p.duration_seconds;
    }
    control.check()?;
    let baseline = a.report(s, "greedy_nearest_eta")?;
    let spector = b.report(s, "spector_max_cardinality_min_eta")?;
    let (am, bm) = (&baseline.metrics, &spector.metrics);
    let delta = Delta {
        assigned: difference(bm.counts.assigned, am.counts.assigned),
        completed_by_horizon: difference(
            bm.counts.completed_by_horizon,
            am.counts.completed_by_horizon,
        ),
        assignment_rate_bps: bm.assignment_rate_bps as i32 - am.assignment_rate_bps as i32,
        p95_pickup_seconds: bm
            .p95_pickup_seconds
            .zip(am.p95_pickup_seconds)
            .map(|(b, a)| i64::from(b) - i64::from(a)),
        gross_halalas: difference(
            bm.projected_money.gross_halalas,
            am.projected_money.gross_halalas,
        ),
        supplier_contribution_halalas: bm.projected_money.supplier_contribution_halalas
            - am.projected_money.supplier_contribution_halalas,
        deadhead_meters: difference(bm.deadhead_meters, am.deadhead_meters),
    };
    Ok(Report {
        schema_version: SCHEMA,
        engine_version: env!("CARGO_PKG_VERSION").into(),
        runtime_mode: RuntimeMode::Sandbox,
        synthetic: true,
        scenario_name: s.name.clone(),
        scenario_sha256,
        workload_sha256: hex(workload.finalize()),
        seed: s.seed,
        time_zone: "Asia/Riyadh".into(),
        start_at_ms: s.start_at_ms,
        horizon_seconds: horizon,
        fleet_size: s.fleet_size(),
        total_requests: s.total_requests(),
        currency: CURRENCY.into(),
        route_evidence,
        baseline,
        spector,
        delta,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn regional_roadsets_keep_nulls_and_directed_phase_factors() {
        let s: Scenario = serde_json::from_str(include_str!(
            "../../../labs/examples/simulation/riyadh-airport.json"
        ))
        .unwrap();
        let n = s.zones.len();
        let leg = Some(Leg {
            meters: 1000,
            seconds: 100,
        });
        let mut rows = RoadSet {
            pickup: vec![vec![leg; n]; n],
            passenger: vec![vec![leg; n]; n],
            corridor: Some(CorridorStress {
                from: 0,
                to: 1,
                start_phase: 1,
                end_phase: 2,
                extra_bps: 15000,
            }),
            regional: true,
        };
        rows.pickup[1][0] = None;
        rows.passenger[0][2] = None;
        let before = phase_roads_prepared(&s, &rows, 12000, 0, 0).unwrap();
        let peak = phase_roads_prepared(&s, &rows, 12000, 1, 0).unwrap();
        let after = phase_roads_prepared(&s, &rows, 12000, 2, 0).unwrap();
        assert_eq!(before.pickup[0][1].unwrap().seconds, 120);
        assert_eq!(peak.pickup[0][1].unwrap().seconds, 180);
        assert_eq!(peak.passenger[0][1].as_ref().unwrap().leg.seconds, 180);
        assert_eq!(after.pickup[0][1].unwrap().seconds, 120);
        assert!(peak.pickup[1][0].is_none());
        assert!(peak.passenger[0][2].is_none());
        assert_eq!(peak.passenger[1][0].as_ref().unwrap().leg.seconds, 120);
        assert_eq!(peak.pickup[0][0].unwrap().meters, 1000);
    }
    #[test]
    fn shared_matcher_serves_more_on_contested_supply() {
        let costs = vec![vec![Some(10), Some(20)], vec![Some(15), None]];
        assert_eq!(
            assign_zone(&costs, &[1, 1], false).unwrap(),
            vec![Some(0), None]
        );
        assert_eq!(
            assign_zone(&costs, &[1, 1], true).unwrap(),
            vec![Some(1), Some(0)]
        );
    }
    #[test]
    fn independent_pool_capacity_and_impossible_rows() {
        let costs = vec![vec![Some(60), None], vec![Some(60), None], vec![None, None]];
        assert_eq!(
            assign_zone(&costs, &[2, 0], true).unwrap(),
            vec![Some(0), Some(0), None]
        );
        assert_eq!(
            assign_zone(&costs, &[0, 0], true).unwrap(),
            vec![None, None, None]
        );
    }
    #[test]
    fn integer_percentiles_and_costs() {
        assert_eq!(percentile(&[0, 1, 0, 18, 1], 20, 95), Some(3));
        assert_eq!(percentile(&[0, 1, 0, 18, 1], 20, 50), Some(3));
        assert_eq!(
            variable_cost(
                Economics {
                    cost_per_km_halalas: 60,
                    cost_per_busy_hour_halalas: 3600
                },
                1000,
                60
            ),
            120
        );
    }
}
