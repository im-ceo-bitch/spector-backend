//! Detailed, synthetic hybrid fleet sandbox. One exclusive lease and one
//! scheduled event per non-idle vehicle. No production state is accessed.
use crate::{
    engine::{assign_zone, percentile, phase_roads_prepared, PhaseRoads, RoadSet},
    model::{hex, resolve},
    *,
};
use rand::{
    distributions::{Distribution, WeightedIndex},
    SeedableRng,
};
use rand_chacha::ChaCha8Rng;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use spector_core::RuntimeMode;
use spector_road_graph::RoadGraph;
use std::{
    cmp::Reverse,
    collections::{BTreeSet, BinaryHeap, VecDeque},
};

mod replay;
const TRACE_LIMIT: usize = 256;
const REGULAR_INTERVALS: u32 = 240;
const STATES: usize = 5;
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TwinConfig {
    pub street_hail_bps: u32,
    pub driver_reject_bps: u32,
    pub passenger_cancel_bps: u32,
    pub pickup_failure_bps: u32,
    pub initial_offline_bps: u32,
    pub offer_seconds: u32,
    pub patience_seconds: u32,
    pub recovery_seconds: u32,
    pub airport_fifo: bool,
}
impl Default for TwinConfig {
    fn default() -> Self {
        Self {
            street_hail_bps: 3500,
            driver_reject_bps: 500,
            passenger_cancel_bps: 300,
            pickup_failure_bps: 100,
            initial_offline_bps: 800,
            offer_seconds: 15,
            patience_seconds: 600,
            recovery_seconds: 300,
            airport_fifo: true,
        }
    }
}
impl TwinConfig {
    pub fn validate(&self) -> Result<(), SimulationError> {
        if [
            self.street_hail_bps,
            self.driver_reject_bps,
            self.passenger_cancel_bps,
            self.pickup_failure_bps,
            self.initial_offline_bps,
        ]
        .iter()
        .any(|&n| n > 10_000)
            || !(1..=120).contains(&self.offer_seconds)
            || !(1..=3600).contains(&self.patience_seconds)
            || !(1..=86400).contains(&self.recovery_seconds)
        {
            return Err(SimulationError::Invalid("hybrid twin configuration"));
        }
        Ok(())
    }
    pub fn fingerprint(&self) -> Result<String, SimulationError> {
        self.validate()?;
        Ok(hex(Sha256::digest(
            serde_json::to_vec(self).map_err(|_| SimulationError::Internal)?,
        )))
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
#[repr(usize)]
enum VehicleState {
    Idle,
    Offering,
    Pickup,
    Occupied,
    Offline,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Channel {
    App,
    Street,
}
impl Channel {
    fn idx(self) -> usize {
        match self {
            Self::App => 0,
            Self::Street => 1,
        }
    }
}
#[derive(Clone, Copy)]
struct Request {
    id: u64,
    from: usize,
    to: usize,
    arrival: u32,
    channel: Channel,
    reject: bool,
    cancel: bool,
    failure: bool,
}
#[derive(Clone, Copy)]
struct Lease {
    req: Request,
    pickup: Leg,
    ride: Leg,
    recovery_return_seconds: u32,
    fare: Revenue,
}
struct Vehicle {
    zone: usize,
    state: VehicleState,
    since: u32,
    lease: Option<Lease>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
pub struct ChannelCounts {
    pub requests: u64,
    pub offered: u64,
    pub accepted: u64,
    pub boarded: u64,
    pub completed: u64,
    pub no_route: u64,
    pub no_supply: u64,
    pub driver_rejected: u64,
    pub passenger_cancelled: u64,
    pub pickup_failed: u64,
    pub active_at_horizon: u64,
}
impl ChannelCounts {
    fn terminal(&self) -> u64 {
        self.completed
            + self.no_route
            + self.no_supply
            + self.driver_rejected
            + self.passenger_cancelled
            + self.pickup_failed
    }
}
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
pub struct Fleet {
    pub idle: u32,
    pub offering: u32,
    pub pickup: u32,
    pub occupied: u32,
    pub offline: u32,
    pub airport_idle: u32,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Snapshot {
    pub second: u32,
    pub fleet: Fleet,
    pub available_by_zone: Vec<u32>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Transition {
    pub second: u32,
    pub vehicle_id: u32,
    pub request_id: Option<u64>,
    pub zone: usize,
    from: VehicleState,
    to: VehicleState,
    pub reason: &'static str,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TwinPolicy {
    pub policy: &'static str,
    pub app: ChannelCounts,
    pub street: ChannelCounts,
    pub p50_pickup_seconds: Option<u32>,
    pub p95_pickup_seconds: Option<u32>,
    pub airport_offers: u64,
    pub airport_queue_wait_seconds_sum: u64,
    /// Time spent in [idle, offering, pickup, occupied, offline], clipped at horizon.
    pub fleet_state_seconds: [u64; STATES],
    pub horizon_ledger: HorizonLedger,
    pub snapshots: Vec<Snapshot>,
    pub event_count: u64,
    pub event_sha256: String,
    pub trace: Vec<Transition>,
    /// Attached only by the single-run Lab writer. Benchmark fingerprints and
    /// the canonical simulation report serialization must remain stable.
    #[serde(skip)]
    pub replay: replay::Replay,
}
#[derive(Debug, Serialize)]
pub struct TwinReport {
    pub report_kind: &'static str,
    pub schema_version: u32,
    pub engine_version: &'static str,
    pub runtime_mode: RuntimeMode,
    pub synthetic: bool,
    pub scenario_name: String,
    pub scenario_sha256: String,
    pub workload_sha256: String,
    pub od_workload_sha256: String,
    pub seed: u64,
    pub time_zone: &'static str,
    pub horizon_seconds: u32,
    pub fleet_size: u32,
    pub total_requests: u64,
    pub route_evidence: RouteEvidence,
    pub twin: TwinConfig,
    pub twin_sha256: String,
    pub baseline: TwinPolicy,
    pub spector: TwinPolicy,
}
// Independent, policy-independent sampling domain; does not perturb OD RNG.
fn draw(seed: u64, id: u64, domain: u8, bps: u32) -> bool {
    let mut h = Sha256::new();
    h.update(b"spector-twin-v1");
    h.update(seed.to_be_bytes());
    h.update(id.to_be_bytes());
    h.update([domain]);
    let hash = h.finalize();
    u64::from_be_bytes(hash[..8].try_into().expect("eight bytes")) % 10_000 < u64::from(bps)
}
struct Pool {
    vehicles: Vec<Vehicle>,
    idle: Vec<VecDeque<u32>>,
    airport: Vec<bool>,
    // timestamp, monotonically increasing schedule order, vehicle ID.
    events: BinaryHeap<Reverse<(u32, u64, u32)>>,
    seq: u64,
    counts: [ChannelCounts; 2],
    state_seconds: [u64; STATES],
    histogram: Vec<u64>,
    snapshots: Vec<Snapshot>,
    trace: Vec<Transition>,
    digest: Sha256,
    event_count: u64,
    airport_offers: u64,
    airport_wait: u64,
    horizon: u32,
    ledger: HorizonLedger,
    recorder: replay::Recorder,
}
impl Pool {
    fn new(s: &Scenario, c: &TwinConfig) -> Self {
        let mut p = Self {
            vehicles: Vec::with_capacity(s.fleet_size() as usize),
            idle: vec![VecDeque::new(); s.zones.len()],
            airport: s
                .zones
                .iter()
                .map(|z| c.airport_fifo && matches!(z.id.as_str(), "ruh" | "jed" | "med" | "dmm"))
                .collect(),
            events: BinaryHeap::new(),
            seq: 0,
            counts: Default::default(),
            state_seconds: [0; STATES],
            histogram: vec![
                0;
                (s.max_pickup_seconds + s.tick_seconds + c.offer_seconds + 1) as usize
            ],
            snapshots: Vec::new(),
            trace: Vec::new(),
            digest: Sha256::new(),
            event_count: 0,
            airport_offers: 0,
            airport_wait: 0,
            horizon: s.horizon(),
            ledger: HorizonLedger::default(),
            recorder: replay::Recorder::new(s.horizon()),
        };
        for (zone, z) in s.zones.iter().enumerate() {
            for _ in 0..z.initial_vehicles {
                let id = p.vehicles.len() as u32;
                let offline = draw(s.seed, u64::from(id), 4, c.initial_offline_bps);
                p.vehicles.push(Vehicle {
                    zone,
                    state: if offline {
                        VehicleState::Offline
                    } else {
                        VehicleState::Idle
                    },
                    since: 0,
                    lease: None,
                });
                p.recorder.initial(p.vehicles[id as usize].state);
                if offline {
                    p.schedule(c.recovery_seconds, id);
                } else {
                    p.idle[zone].push_back(id);
                }
            }
        }
        p
    }
    fn schedule(&mut self, at: u32, id: u32) {
        self.seq += 1;
        self.events.push(Reverse((at, self.seq, id)));
    }
    fn transition(
        &mut self,
        id: u32,
        at: u32,
        to: VehicleState,
        zone: usize,
        reason: &'static str,
    ) -> Result<(), SimulationError> {
        let v = &mut self.vehicles[id as usize];
        let from = v.state;
        let elapsed = at.checked_sub(v.since).ok_or(SimulationError::Internal)?;
        self.state_seconds[from as usize] += u64::from(elapsed);
        let e = Transition {
            second: at,
            vehicle_id: id,
            request_id: v.lease.map(|l| l.req.id),
            zone,
            from,
            to,
            reason,
        };
        // Streaming digest covers every transition, not just the retained prefix.
        self.digest.update(e.second.to_be_bytes());
        self.digest.update(e.vehicle_id.to_be_bytes());
        self.digest
            .update(e.request_id.unwrap_or(u64::MAX).to_be_bytes());
        self.digest.update((e.zone as u32).to_be_bytes());
        self.digest.update([e.from as u8, e.to as u8]);
        self.digest.update((e.reason.len() as u32).to_be_bytes());
        self.digest.update(e.reason.as_bytes());
        self.event_count += 1;
        self.recorder.transition(&e, v.lease.as_ref())?;
        if self.trace.len() < TRACE_LIMIT {
            self.trace.push(e);
        }
        v.state = to;
        v.zone = zone;
        v.since = at;
        Ok(())
    }
    fn free(
        &mut self,
        id: u32,
        at: u32,
        zone: usize,
        reason: &'static str,
    ) -> Result<(), SimulationError> {
        self.transition(id, at, VehicleState::Idle, zone, reason)?;
        self.vehicles[id as usize].lease = None;
        self.idle[zone].push_back(id);
        Ok(())
    }
    fn release(
        &mut self,
        now: u32,
        c: &TwinConfig,
        control: &Control,
    ) -> Result<(), SimulationError> {
        let mut handled = 0u32;
        while self.events.peek().is_some_and(|e| e.0 .0 <= now) {
            if handled.is_multiple_of(1024) {
                control.check()?;
            }
            handled += 1;
            let Reverse((at, _, id)) = self.events.pop().ok_or(SimulationError::Internal)?;
            let v = &self.vehicles[id as usize];
            let zone = v.zone;
            let state = v.state;
            let lease = v.lease;
            if state == VehicleState::Offline {
                if lease.is_some() {
                    return Err(SimulationError::Internal);
                }
                self.free(id, at, zone, "recovered")?;
                continue;
            }
            let l = lease.ok_or(SimulationError::Internal)?;
            let i = l.req.channel.idx();
            match state {
                VehicleState::Offering => {
                    if l.req.reject {
                        self.counts[i].driver_rejected += 1;
                        self.free(id, at, zone, "driver_rejected")?;
                    } else {
                        self.counts[i].accepted += 1;
                        if l.req.cancel
                            || at - l.req.arrival + l.pickup.seconds > c.patience_seconds
                        {
                            self.counts[i].passenger_cancelled += 1;
                            self.free(id, at, zone, "passenger_cancelled_before_departure")?;
                        } else {
                            self.transition(id, at, VehicleState::Pickup, zone, "driver_accepted")?;
                            self.ledger.movement(l.pickup, at, self.horizon, false)?;
                            self.schedule(at + l.pickup.seconds, id);
                        }
                    }
                }
                VehicleState::Pickup => {
                    if l.req.failure {
                        self.counts[i].pickup_failed += 1;
                        self.transition(
                            id,
                            at,
                            VehicleState::Offline,
                            l.req.from,
                            "pickup_failure",
                        )?;
                        self.vehicles[id as usize].lease = None;
                        self.schedule(at + c.recovery_seconds + l.recovery_return_seconds, id);
                    } else {
                        self.counts[i].boarded += 1;
                        let h = self
                            .histogram
                            .get_mut((at - l.req.arrival) as usize)
                            .ok_or(SimulationError::Internal)?;
                        *h += 1;
                        self.transition(
                            id,
                            at,
                            VehicleState::Occupied,
                            l.req.from,
                            "passenger_boarded",
                        )?;
                        self.ledger.movement(l.ride, at, self.horizon, true)?;
                        self.schedule(at + l.ride.seconds, id);
                    }
                }
                VehicleState::Occupied => {
                    self.counts[i].completed += 1;
                    self.ledger.complete(l.fare)?;
                    self.free(id, at, l.req.to, "trip_completed")?;
                }
                _ => return Err(SimulationError::Internal),
            }
        }
        Ok(())
    }
    fn offer(
        &mut self,
        r: Request,
        zone: usize,
        roads: &PhaseRoads,
        at: u32,
        c: &TwinConfig,
    ) -> Result<(), SimulationError> {
        let id = self.idle[zone]
            .pop_front()
            .ok_or(SimulationError::Internal)?;
        let v = &mut self.vehicles[id as usize];
        if v.state != VehicleState::Idle || v.zone != zone || v.lease.is_some() {
            return Err(SimulationError::Internal);
        }
        let pickup = roads.pickup[zone][r.from].ok_or(SimulationError::Internal)?;
        let passenger = roads.passenger[r.from][r.to]
            .as_ref()
            .ok_or(SimulationError::Internal)?;
        let ride = passenger.leg;
        let recovery_return_seconds = if roads.regional {
            roads.passenger[r.from][r.from]
                .as_ref()
                .ok_or(SimulationError::Internal)?
                .leg
                .seconds
        } else {
            0
        };
        v.lease = Some(Lease {
            req: r,
            pickup,
            ride,
            recovery_return_seconds,
            fare: Revenue::from(&passenger.fare),
        });
        if self.airport[zone] {
            self.airport_offers += 1;
            self.airport_wait += u64::from(at - v.since);
        }
        self.counts[r.channel.idx()].offered += 1;
        self.transition(id, at, VehicleState::Offering, zone, "offer_created")?;
        self.schedule(at + c.offer_seconds, id);
        Ok(())
    }
    fn dispatch(
        &mut self,
        batch: &[Request],
        roads: &PhaseRoads,
        s: &Scenario,
        c: &TwinConfig,
        at: u32,
        optimal: bool,
    ) -> Result<(), SimulationError> {
        let mut app = Vec::with_capacity(batch.len());
        // Shared local curb resources: street hail and airport-origin requests
        // take local FIFO first, in arrival order within each bounded chunk.
        for &r in batch {
            let i = r.channel.idx();
            self.counts[i].requests += 1;
            if roads.passenger[r.from][r.to].is_none() {
                self.counts[i].no_route += 1;
                continue;
            }
            if r.channel == Channel::Street || self.airport[r.from] {
                if !self.idle[r.from].is_empty()
                    && roads.pickup[r.from][r.from]
                        .is_some_and(|l| l.seconds <= s.max_pickup_seconds)
                {
                    self.offer(r, r.from, roads, at, c)?;
                } else {
                    self.counts[i].no_supply += 1;
                }
            } else {
                app.push(r);
            }
        }
        // Airport staging stock is reserved for that local curb. Other app
        // requests compete for the shared non-airport fleet using Core matcher.
        let costs: Vec<Vec<Option<u32>>> = app
            .iter()
            .map(|r| {
                (0..self.idle.len())
                    .map(|z| {
                        if self.airport[z] {
                            None
                        } else {
                            roads.pickup[z][r.from]
                                .filter(|l| l.seconds <= s.max_pickup_seconds)
                                .map(|l| l.seconds)
                        }
                    })
                    .collect()
            })
            .collect();
        let idle: Vec<u32> = self.idle.iter().map(|q| q.len() as u32).collect();
        for (&r, zone) in app.iter().zip(assign_zone(&costs, &idle, optimal)?) {
            if let Some(z) = zone {
                self.offer(r, z, roads, at, c)?;
            } else {
                self.counts[r.channel.idx()].no_supply += 1;
            }
        }
        Ok(())
    }
    fn snapshot(&mut self, second: u32) -> Result<(), SimulationError> {
        let mut fleet = Fleet::default();
        let mut leased_requests = BTreeSet::new();
        for v in &self.vehicles {
            if let Some(l) = v.lease {
                if !leased_requests.insert(l.req.id) {
                    return Err(SimulationError::Internal);
                }
            }
            match v.state {
                VehicleState::Idle => fleet.idle += 1,
                VehicleState::Offering => fleet.offering += 1,
                VehicleState::Pickup => fleet.pickup += 1,
                VehicleState::Occupied => fleet.occupied += 1,
                VehicleState::Offline => fleet.offline += 1,
            }
            if v.state == VehicleState::Idle && self.airport[v.zone] {
                fleet.airport_idle += 1;
            }
            if v.lease.is_some()
                != matches!(
                    v.state,
                    VehicleState::Offering | VehicleState::Pickup | VehicleState::Occupied
                )
            {
                return Err(SimulationError::Internal);
            }
        }
        let available_by_zone: Vec<u32> = self.idle.iter().map(|q| q.len() as u32).collect();
        // Check actual identity ownership, not just aggregate conservation.
        let mut seen = vec![false; self.vehicles.len()];
        for (zone, q) in self.idle.iter().enumerate() {
            let mut last = 0;
            for &id in q {
                let v = &self.vehicles[id as usize];
                if seen[id as usize]
                    || v.state != VehicleState::Idle
                    || v.zone != zone
                    || v.since < last
                {
                    return Err(SimulationError::Internal);
                }
                seen[id as usize] = true;
                last = v.since;
            }
        }
        for Reverse((at, _, id)) in &self.events {
            if seen[*id as usize]
                || *at <= second
                || self.vehicles[*id as usize].state == VehicleState::Idle
            {
                return Err(SimulationError::Internal);
            }
            seen[*id as usize] = true;
        }
        if seen.iter().any(|&v| !v) || available_by_zone.iter().sum::<u32>() != fleet.idle {
            return Err(SimulationError::Internal);
        }
        // Phase boundaries independently reconcile incremental counts against
        // the existing full identity audit. They always get a replay frame.
        if !self.recorder.matches(&fleet) {
            return Err(SimulationError::Internal);
        }
        self.recorder.frame(second, &self.counts, &self.idle)?;
        self.snapshots.push(Snapshot {
            second,
            fleet,
            available_by_zone,
        });
        Ok(())
    }
    fn report(mut self, s: &Scenario, policy: &'static str) -> Result<TwinPolicy, SimulationError> {
        let mut active = [[0u64; STATES]; 2];
        for v in &self.vehicles {
            self.state_seconds[v.state as usize] += u64::from(s.horizon() - v.since);
            if let Some(l) = v.lease {
                let i = l.req.channel.idx();
                self.counts[i].active_at_horizon += 1;
                active[i][v.state as usize] += 1;
            }
        }
        let boarded = self.counts.iter().map(|c| c.boarded).sum::<u64>();
        if self.counts.iter().enumerate().any(|(i, c)| {
            c.requests != c.terminal() + c.active_at_horizon
                || c.offered + c.no_supply + c.no_route != c.requests
                || c.offered
                    != c.driver_rejected + c.accepted + active[i][VehicleState::Offering as usize]
                || c.accepted
                    != c.passenger_cancelled
                        + c.pickup_failed
                        + c.boarded
                        + active[i][VehicleState::Pickup as usize]
                || c.boarded != c.completed + active[i][VehicleState::Occupied as usize]
        }) || self.counts.iter().map(|c| c.requests).sum::<u64>() != s.total_requests()
            || self.state_seconds.iter().sum::<u64>()
                != u64::from(s.fleet_size()) * u64::from(s.horizon())
            || self.histogram.iter().sum::<u64>() != boarded
        {
            return Err(SimulationError::Internal);
        }
        let [app, street] = self.counts;
        self.ledger.finish(
            s,
            self.state_seconds[1..4].iter().sum(),
            app.completed + street.completed,
        )?;
        if self.ledger.occupied_seconds != self.state_seconds[3] {
            return Err(SimulationError::Internal);
        }
        Ok(TwinPolicy {
            policy,
            app,
            street,
            p50_pickup_seconds: percentile(&self.histogram, boarded, 50),
            p95_pickup_seconds: percentile(&self.histogram, boarded, 95),
            airport_offers: self.airport_offers,
            airport_queue_wait_seconds_sum: self.airport_wait,
            fleet_state_seconds: self.state_seconds,
            horizon_ledger: self.ledger,
            snapshots: self.snapshots,
            event_count: self.event_count,
            event_sha256: hex(self.digest.finalize()),
            trace: self.trace,
            replay: self.recorder.finish(),
        })
    }
}
/// Shares route resolution, traffic and capacity-aware matching with coarse
/// sandbox; detailed outcomes are a separate, intentionally different model.
pub fn run_twin(
    s: &Scenario,
    c: &TwinConfig,
    graph: Option<&RoadGraph>,
    control: &Control,
) -> Result<TwinReport, SimulationError> {
    s.validate()?;
    c.validate()?;
    control.check()?;
    let (rows, route_evidence) = resolve(s, graph)?;
    run_prepared(s, c, RoadSet::legacy(s, rows), route_evidence, control)
}
pub(crate) fn run_prepared(
    s: &Scenario,
    c: &TwinConfig,
    rows: RoadSet,
    route_evidence: RouteEvidence,
    control: &Control,
) -> Result<TwinReport, SimulationError> {
    let scenario_sha256 = s.fingerprint()?;
    let twin_sha256 = c.fingerprint()?;
    control.check()?;
    let mut a = Pool::new(s, c);
    let mut b = Pool::new(s, c);
    a.snapshot(0)?;
    b.snapshot(0)?;
    let mut rng = ChaCha8Rng::seed_from_u64(s.seed);
    let mut workload = Sha256::new();
    let mut od_workload = Sha256::new();
    let mut start = 0;
    let mut id = 0u64;
    let mut batch = Vec::with_capacity(s.batch_size);
    let replay_period = (s.horizon() / s.tick_seconds).div_ceil(REGULAR_INTERVALS) * s.tick_seconds;
    for (phase, p) in s.phases.iter().enumerate() {
        let roads = phase_roads_prepared(s, &rows, p.traffic_bps, phase, start)?;
        let weights = WeightedIndex::new(p.flows.iter().map(|f| u64::from(f.weight)))
            .map_err(|_| SimulationError::Invalid("flow weights"))?;
        let ticks = p.duration_seconds / s.tick_seconds;
        for t in 0..ticks {
            control.check()?;
            let n = u64::from(t + 1) * u64::from(p.requests) / u64::from(ticks)
                - u64::from(t) * u64::from(p.requests) / u64::from(ticks);
            let tick_start = start + t * s.tick_seconds;
            let at = tick_start + s.tick_seconds;
            a.release(at, c, control)?;
            b.release(at, c, control)?;
            for j in 0..n {
                let f = p.flows[weights.sample(&mut rng)];
                let arrival = tick_start + (j * u64::from(s.tick_seconds) / n) as u32;
                let r = Request {
                    id,
                    from: f.from,
                    to: f.to,
                    arrival,
                    channel: if draw(s.seed, id, 0, c.street_hail_bps) {
                        Channel::Street
                    } else {
                        Channel::App
                    },
                    reject: draw(s.seed, id, 1, c.driver_reject_bps),
                    cancel: draw(s.seed, id, 2, c.passenger_cancel_bps),
                    failure: draw(s.seed, id, 3, c.pickup_failure_bps),
                };
                od_workload.update((r.from as u32).to_be_bytes());
                od_workload.update((r.to as u32).to_be_bytes());
                od_workload.update(arrival.to_be_bytes());
                workload.update(id.to_be_bytes());
                workload.update((r.from as u32).to_be_bytes());
                workload.update((r.to as u32).to_be_bytes());
                workload.update(arrival.to_be_bytes());
                workload.update([
                    r.channel.idx() as u8,
                    r.reject as u8,
                    r.cancel as u8,
                    r.failure as u8,
                ]);
                batch.push(r);
                id += 1;
                if batch.len() == s.batch_size || j + 1 == n {
                    control.check()?;
                    a.dispatch(&batch, &roads, s, c, at, false)?;
                    b.dispatch(&batch, &roads, s, c, at, true)?;
                    control.set_processed(id);
                    batch.clear();
                }
            }
            // Capture only post-dispatch state, including ticks with zero new
            // requests. Phase-end frames are captured by snapshot() below.
            if t + 1 < ticks && at.is_multiple_of(replay_period) {
                a.recorder.frame(at, &a.counts, &a.idle)?;
                b.recorder.frame(at, &b.counts, &b.idle)?;
            }
        }
        start += p.duration_seconds;
        a.snapshot(start)?;
        b.snapshot(start)?;
    }
    control.check()?;
    let baseline = a.report(s, "greedy_nearest_eta_hybrid")?;
    let spector = b.report(s, "spector_max_cardinality_min_eta_hybrid")?;
    if baseline.app.requests != spector.app.requests
        || baseline.street.requests != spector.street.requests
    {
        return Err(SimulationError::Internal);
    }
    Ok(TwinReport {
        report_kind: "hybrid_twin",
        schema_version: 1,
        engine_version: env!("CARGO_PKG_VERSION"),
        runtime_mode: RuntimeMode::Sandbox,
        synthetic: true,
        scenario_name: s.name.clone(),
        scenario_sha256,
        workload_sha256: hex(workload.finalize()),
        od_workload_sha256: hex(od_workload.finalize()),
        seed: s.seed,
        time_zone: "Asia/Riyadh",
        horizon_seconds: s.horizon(),
        fleet_size: s.fleet_size(),
        total_requests: s.total_requests(),
        route_evidence,
        twin: c.clone(),
        twin_sha256,
        baseline,
        spector,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::phase_roads;
    fn fixture() -> Scenario {
        serde_json::from_str(include_str!(
            "../../../labs/examples/simulation/riyadh-airport.json"
        ))
        .unwrap()
    }
    #[test]
    fn deterministic_and_conserved() {
        let s = fixture();
        let c = TwinConfig::default();
        let a = run_twin(&s, &c, None, &Control::default()).unwrap();
        let b = run_twin(&s, &c, None, &Control::default()).unwrap();
        assert_eq!(
            serde_json::to_vec(&a).unwrap(),
            serde_json::to_vec(&b).unwrap()
        );
        assert_eq!(
            a.baseline.app.requests + a.baseline.street.requests,
            s.total_requests()
        );
        assert!(a.spector.trace.len() <= TRACE_LIMIT);
        assert_eq!(a.spector.snapshots.last().unwrap().second, s.horizon());
    }
    #[test]
    fn coarse_and_twin_have_identical_od_stream() {
        let mut s = fixture();
        for p in &mut s.phases {
            p.requests = 50;
        }
        let coarse = run(&s, None, &Control::default()).unwrap();
        let twin = run_twin(&s, &TwinConfig::default(), None, &Control::default()).unwrap();
        assert_eq!(coarse.workload_sha256, twin.od_workload_sha256);
    }
    #[test]
    fn airport_fifo_and_exclusive_lease() {
        let s = fixture();
        let c = TwinConfig {
            initial_offline_bps: 0,
            ..Default::default()
        };
        let (rows, _) = resolve(&s, None).unwrap();
        let roads = phase_roads(&s, &rows, 10_000, 0).unwrap();
        let mut p = Pool::new(&s, &c);
        let z = s.zones.iter().position(|z| z.id == "ruh").unwrap();
        assert!(p.airport[z]);
        let first = p.idle[z][0];
        let r = Request {
            id: 0,
            from: z,
            to: z,
            arrival: 0,
            channel: Channel::Street,
            reject: true,
            cancel: false,
            failure: false,
        };
        p.offer(r, z, &roads, 0, &c).unwrap();
        assert_eq!(p.vehicles[first as usize].state, VehicleState::Offering);
        p.release(c.offer_seconds, &c, &Control::default()).unwrap();
        assert_eq!(p.idle[z].back(), Some(&first));
        p.snapshot(c.offer_seconds).unwrap();
    }
    #[test]
    fn successful_regional_ride_moves_vehicle_and_pickup_failure_recovers() {
        let mut s: Scenario = serde_json::from_str(include_str!(
            "../../../labs/examples/simulation/jeddah-makkah.json"
        ))
        .unwrap();
        for (i, z) in s.zones.iter_mut().enumerate() {
            z.initial_vehicles = if i == 0 { 2 } else { 0 };
        }
        let c = TwinConfig {
            initial_offline_bps: 0,
            patience_seconds: 3600,
            airport_fifo: false,
            ..Default::default()
        };
        let (rows, _) = resolve(&s, None).unwrap();
        let roads = phase_roads(&s, &rows, 10_000, 0).unwrap();
        let to = (1..s.zones.len())
            .find(|&i| roads.passenger[0][i].is_some())
            .unwrap();
        let mut p = Pool::new(&s, &c);
        let a = Request {
            id: 0,
            from: 0,
            to,
            arrival: 0,
            channel: Channel::App,
            reject: false,
            cancel: false,
            failure: false,
        };
        let b = Request {
            id: 1,
            failure: true,
            ..a
        };
        p.offer(a, 0, &roads, 0, &c).unwrap();
        p.offer(b, 0, &roads, 0, &c).unwrap();
        let ctl = Control::default();
        let pickup = roads.pickup[0][0].unwrap().seconds;
        p.release(c.offer_seconds + pickup, &c, &ctl).unwrap();
        assert_eq!(p.vehicles[0].state, VehicleState::Occupied);
        assert_eq!(p.vehicles[1].state, VehicleState::Offline);
        let end = c.offer_seconds
            + pickup
            + c.recovery_seconds
                .max(roads.passenger[0][to].as_ref().unwrap().leg.seconds);
        p.release(end, &c, &ctl).unwrap();
        assert_eq!(p.idle[to].front(), Some(&0));
        assert_eq!(p.idle[0].front(), Some(&1));
        assert_eq!(p.counts[0].completed, 1);
        assert_eq!(p.counts[0].pickup_failed, 1);
        assert_eq!(p.ledger.completed, 1);
        assert_eq!(
            p.ledger.empty_meters,
            u64::from(roads.pickup[0][0].unwrap().meters) * 2
        );
        assert_eq!(
            p.ledger.occupied_meters,
            u64::from(roads.passenger[0][to].as_ref().unwrap().leg.meters)
        );
        assert_eq!(
            p.ledger.revenue,
            Revenue::from(&roads.passenger[0][to].as_ref().unwrap().fare)
        );
        p.snapshot(end).unwrap();
    }
    #[test]
    fn invalid_twin_config_is_rejected_before_execution() {
        let s = fixture();
        let c = TwinConfig {
            driver_reject_bps: 10001,
            ..Default::default()
        };
        assert!(matches!(
            run_twin(&s, &c, None, &Control::default()),
            Err(SimulationError::Invalid(_))
        ));
    }
    #[test]
    fn extremes_and_cancellation() {
        let s = fixture();
        let c = TwinConfig {
            street_hail_bps: 10_000,
            initial_offline_bps: 10_000,
            recovery_seconds: 86_400,
            ..Default::default()
        };
        let a = run_twin(&s, &c, None, &Control::default()).unwrap();
        assert_eq!(a.spector.app.requests, 0);
        assert_eq!(a.spector.street.offered, 0);
        let stop = Control::default();
        stop.cancel();
        assert!(matches!(
            run_twin(&s, &c, None, &stop),
            Err(SimulationError::Cancelled)
        ));
    }
}
