//! Bounded observations of the live synthetic engine. No dispatch decisions,
//! extra vehicle scans, road geometry, or inferred positions are produced here.
use super::{ChannelCounts, Fleet, Lease, SimulationError, Transition, VehicleState, STATES};
use rand::{Rng, SeedableRng};
use rand_chacha::ChaCha8Rng;
use serde::Serialize;
use std::collections::VecDeque;

const WINDOWS: usize = 256;
const LIMIT: usize = WINDOWS * 2;
// [start, scheduled end, vehicle ID, request ID, pickup=0/occupied=1, origin, destination]
// All values fit u32 by scenario bounds. Scheduled end can exceed the horizon.
type LegRow = [u32; 7];

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Replay {
    version: u8,
    // [second, idle, offering, pickup, occupied, offline, requests, completed,
    //  no_supply, passenger_cancelled, ...idle_by_zone_in_scenario_order]
    frames: Vec<Vec<u32>>,
    legs: Vec<LegRow>,
}

pub(super) struct Recorder {
    horizon: u32,
    states: [u32; STATES],
    frames: Vec<Vec<u32>>,
    // Reserve one observation of each kind in each nonempty time window.
    // Within a window favour inter-zone travel, then proximity to its centre.
    slots: Vec<Option<LegRow>>,
    // Fill unused slots from the remaining observations. Reservoir randomness
    // has its own stream and can never consume the workload's random numbers.
    spare: Vec<LegRow>,
    seen_spare: u32,
    rng: ChaCha8Rng,
}

impl Recorder {
    pub(super) fn new(horizon: u32) -> Self {
        Self {
            horizon,
            states: [0; STATES],
            frames: Vec::new(),
            slots: vec![None; LIMIT],
            spare: Vec::new(),
            seen_spare: 0,
            rng: ChaCha8Rng::seed_from_u64(u64::from_be_bytes(*b"replay01")),
        }
    }

    pub(super) fn initial(&mut self, state: VehicleState) {
        self.states[state as usize] += 1;
    }

    pub(super) fn transition(
        &mut self,
        event: &Transition,
        lease: Option<&Lease>,
    ) -> Result<(), SimulationError> {
        let n = &mut self.states[event.from as usize];
        *n = n.checked_sub(1).ok_or(SimulationError::Internal)?;
        self.states[event.to as usize] += 1;
        if event.second >= self.horizon {
            return Ok(());
        }
        let (kind, duration, destination) = match (event.to, lease) {
            (VehicleState::Pickup, Some(l)) => (0, l.pickup.seconds, l.req.from),
            (VehicleState::Occupied, Some(l)) => (1, l.ride.seconds, l.req.to),
            (VehicleState::Occupied | VehicleState::Pickup, None) => {
                return Err(SimulationError::Internal);
            }
            _ => return Ok(()),
        };
        self.sample([
            event.second,
            event.second + duration,
            event.vehicle_id,
            event.request_id.ok_or(SimulationError::Internal)? as u32,
            kind,
            event.zone as u32,
            destination as u32,
        ]);
        Ok(())
    }

    fn sample(&mut self, mut leg: LegRow) {
        let bin = leg[0] * WINDOWS as u32 / self.horizon;
        let slot = &mut self.slots[bin as usize * 2 + leg[4] as usize];
        let Some(prev) = slot else {
            *slot = Some(leg);
            return;
        };
        let rank = |r: &LegRow| {
            let offset = (r[0] * (2 * WINDOWS) as u32).abs_diff((2 * bin + 1) * self.horizon);
            (r[5] == r[6], offset)
        };
        if rank(&leg) < rank(prev) {
            std::mem::swap(prev, &mut leg);
        }
        // Standard reservoir sampling over only the non-winning observations.
        self.seen_spare += 1;
        if self.spare.len() < LIMIT {
            self.spare.push(leg);
        } else {
            let index = self.rng.gen_range(0..self.seen_spare) as usize;
            if index < LIMIT {
                self.spare[index] = leg;
            }
        }
    }

    pub(super) fn matches(&self, fleet: &Fleet) -> bool {
        self.states
            == [
                fleet.idle,
                fleet.offering,
                fleet.pickup,
                fleet.occupied,
                fleet.offline,
            ]
    }

    pub(super) fn frame(
        &mut self,
        second: u32,
        [app, street]: &[ChannelCounts; 2],
        idle: &[VecDeque<u32>],
    ) -> Result<(), SimulationError> {
        let mut row = Vec::with_capacity(10 + idle.len());
        row.push(second);
        row.extend(self.states);
        row.extend([
            (app.requests + street.requests) as u32,
            (app.completed + street.completed) as u32,
            (app.no_supply + street.no_supply) as u32,
            (app.passenger_cancelled + street.passenger_cancelled) as u32,
        ]);
        row.extend(idle.iter().map(|zone| zone.len() as u32));
        if row[10..].iter().sum::<u32>() != self.states[VehicleState::Idle as usize] {
            return Err(SimulationError::Internal);
        }
        self.frames.push(row);
        Ok(())
    }

    pub(super) fn finish(mut self) -> Replay {
        let mut legs: Vec<_> = self.slots.into_iter().flatten().collect();
        // Uniform subset of the reservoir to fill the remaining capacity.
        while legs.len() < LIMIT && !self.spare.is_empty() {
            let index = self.rng.gen_range(0..self.spare.len() as u32) as usize;
            legs.push(self.spare.swap_remove(index));
        }
        legs.sort_unstable();
        Replay {
            version: 1,
            frames: self.frames,
            legs,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{run_twin, Control, Scenario, TwinConfig, MAX_DURATION, MAX_PHASES};
    use std::collections::BTreeSet;

    fn scenario() -> Scenario {
        serde_json::from_str(include_str!(
            "../../../../labs/examples/simulation/riyadh-airport.json"
        ))
        .unwrap()
    }

    #[test]
    fn canonical_twin_and_transition_hashes_match_retained_report() {
        let mut prior: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../labs/docs/mobility-lab/lab-06-evidence/assumed/twin.json"
        ))
        .unwrap();
        let s: Scenario = serde_json::from_value(prior["scenario"].take()).unwrap();
        let config = serde_json::from_value(prior["twin"].take()).unwrap();
        let twin = run_twin(&s, &config, None, &Control::default()).unwrap();
        // Commercial valuation is attached separately by the service worker.
        let mut report = prior["report"].take();
        report.as_object_mut().unwrap().remove("commercial");
        assert_eq!(serde_json::to_value(&twin).unwrap(), report);
        for p in [&twin.baseline, &twin.spector] {
            let replay = &p.replay;
            assert_eq!(replay.version, 1);
            assert!(replay.legs.len() <= LIMIT);
            for frame in &replay.frames {
                assert_eq!(frame.len(), 10 + s.zones.len());
                assert_eq!(frame[1..6].iter().sum::<u32>(), s.fleet_size());
                assert_eq!(frame[10..].iter().sum::<u32>(), frame[1]);
            }
            for snapshot in &p.snapshots {
                let f = replay
                    .frames
                    .iter()
                    .find(|f| f[0] == snapshot.second)
                    .unwrap();
                assert_eq!(f[10..], snapshot.available_by_zone);
                let v = &snapshot.fleet;
                assert_eq!(
                    f[1..6],
                    [v.idle, v.offering, v.pickup, v.occupied, v.offline]
                );
            }
            let end = replay.frames.last().unwrap();
            assert_eq!(u64::from(end[6]), s.total_requests());
            assert_eq!(u64::from(end[7]), p.app.completed + p.street.completed);
            assert_eq!(u64::from(end[8]), p.app.no_supply + p.street.no_supply);
            assert_eq!(
                u64::from(end[9]),
                p.app.passenger_cancelled + p.street.passenger_cancelled
            );
        }
    }

    #[test]
    fn every_tick_short_run_has_precise_half_open_movement_intervals() {
        let mut s = scenario();
        s.zones[0].local_pickup.seconds = 15;
        s.zones[0].local_ride.seconds = 90;
        s.phases.truncate(1);
        let p = &mut s.phases[0];
        p.requests = 4;
        p.duration_seconds = 120;
        p.traffic_bps = 10_000;
        p.flows.truncate(1);
        p.flows[0].from = 0;
        p.flows[0].to = 0;
        let config = TwinConfig {
            street_hail_bps: 10_000,
            driver_reject_bps: 0,
            passenger_cancel_bps: 0,
            pickup_failure_bps: 0,
            initial_offline_bps: 0,
            offer_seconds: 15,
            ..TwinConfig::default()
        };
        let twin = run_twin(&s, &config, None, &Control::default()).unwrap();
        assert_eq!(twin.baseline.replay, twin.spector.replay);
        let p = &twin.spector;
        let r = &p.replay;
        assert_eq!(
            r.frames.iter().map(|f| (f[0], f[6])).collect::<Vec<_>>(),
            [(0, 0), (30, 1), (60, 2), (90, 3), (120, 4)]
        );
        // Passenger 2 boards at the exact horizon. Its occupied state counts,
        // but no part of that leg is visible inside [0,120).
        assert_eq!(r.frames.last().unwrap()[2..6], [1, 0, 3, 0]);
        assert_eq!(
            r.legs,
            [
                [45, 60, 0, 0, 0, 0, 0],
                [60, 150, 0, 0, 1, 0, 0],
                [75, 90, 1, 1, 0, 0, 0],
                [90, 180, 1, 1, 1, 0, 0],
                [105, 120, 2, 2, 0, 0, 0],
            ]
        );
        for kind in 0..2 {
            let seconds = r
                .legs
                .iter()
                .filter(|l| l[4] == kind)
                .map(|l| u64::from(l[1].min(120) - l[0]))
                .sum::<u64>();
            assert_eq!(seconds, p.fleet_state_seconds[2 + kind as usize]);
        }
    }

    #[test]
    fn week_long_run_samples_idle_ticks_and_preserves_every_boundary() {
        let mut s = scenario();
        s.tick_seconds = 10;
        let mut p = s.phases[0].clone();
        p.duration_seconds = s.tick_seconds;
        p.requests = 0;
        s.phases = vec![p; MAX_PHASES];
        let last = s.phases.last_mut().unwrap();
        last.duration_seconds = MAX_DURATION - (MAX_PHASES - 1) as u32 * s.tick_seconds;
        last.requests = 1;
        let twin = run_twin(&s, &TwinConfig::default(), None, &Control::default()).unwrap();
        let expected: BTreeSet<_> = (0..=MAX_DURATION)
            .step_by(2520)
            .chain((0..MAX_PHASES as u32).map(|n| n * s.tick_seconds))
            .collect();
        for policy in [&twin.baseline, &twin.spector] {
            let frames = &policy.replay.frames;
            assert_eq!(
                frames.iter().map(|f| f[0]).collect::<Vec<_>>(),
                expected.iter().copied().collect::<Vec<_>>()
            );
            assert_eq!(frames.len(), 264);
            assert_eq!(frames.last().unwrap()[6], 1);
            assert!(policy.replay.legs.is_empty());
        }
    }

    #[test]
    fn bounded_deterministic_sample_preserves_time_and_kind_coverage() {
        let dense = |concentrated: bool| {
            let mut rec = Recorder::new(2560);
            for i in 0..256 {
                for kind in 0..2 {
                    for n in 0..10 {
                        let start = if concentrated { 0 } else { i * 10 + n };
                        let id = (i * 2 + kind) * 10 + n;
                        rec.sample([
                            start,
                            start + 10,
                            id,
                            id,
                            kind,
                            0,
                            u32::from(n == 2 || n == 6),
                        ]);
                    }
                }
            }
            rec.finish().legs
        };
        let mixed = dense(false);
        assert_eq!(mixed.len(), LIMIT);
        assert_eq!(mixed, dense(false));
        for (index, row) in mixed.iter().enumerate() {
            assert_eq!(row[0], (index / 2) as u32 * 10 + 6);
            assert_eq!(row[4], (index % 2) as u32);
            assert_eq!(row[6], 1);
        }
        let clustered = dense(true);
        assert_eq!(clustered.len(), LIMIT);
        assert_eq!(clustered, dense(true));
        assert!(clustered.windows(2).all(|pair| pair[0] < pair[1]));
    }
}
