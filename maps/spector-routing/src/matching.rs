//! MAPS-07. Causal, zero-lookahead matching on a single graph and trip.
//!
//! A hypothesis represents a directed position and a restriction-machine
//! state. Maximum-likelihood prefixes with equivalent continuations merge.
//! Only an interior, unambiguous winner can become the next committed anchor.
//! This deliberately returns nothing at crossings, after loss of signal or
//! when a comparison cannot be completed. Confidence is a relative quality
//! score, **not** a calibrated probability or proof of access or a lane.
//!
//! Hold one matcher per authorized session. Drop it when consent expires.
//! This module performs no logging, publication, storage or network I/O.

use crate::{
    fleet::MAX_HISTORY,
    model::DirectedPoint,
    trace::{Candidate, Path, TraceBudget, MAX_CANDIDATES, MAX_PAIRS},
    RouteError, Router,
};
use serde::{Deserialize, Serialize};
use spector_road_graph::model::Coordinate;
use std::collections::BTreeMap;

pub const MAX_GAP_MS: u64 = 8_000;
const SPEED_BOUND_MPS: f64 = 55.;
const MAX_ACCURACY_M: f64 = 20.;
const MAX_STATES: usize = MAX_PAIRS / MAX_CANDIDATES;
const MIN_SCORE: f64 = 0.55;

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fix {
    pub p: Coordinate,
    /// Strictly increasing elapsed milliseconds within this session.
    pub t_ms: u64,
    pub accuracy_m: f64,
    pub speed_mps: Option<f64>,
    /// True heading of observed travel. Missing or unreliable course is None.
    pub course_deg: Option<f64>,
}

impl Fix {
    fn validate(self, router: &Router<'_>) -> Result<(), RouteError> {
        if self.p.validate().is_err()
            || !router.contains(self.p)
            || !(0.01..=10_000.).contains(&self.accuracy_m)
            || self.speed_mps.is_some_and(|v| !(0.0..=100.).contains(&v))
            || self.course_deg.is_some_and(|v| !(0.0..360.).contains(&v))
        {
            return Err(RouteError::InvalidRequest(
                "invalid or uncovered matching fix",
            ));
        }
        Ok(())
    }
    fn angle(self, c: &Candidate) -> f64 {
        self.course_deg
            .filter(|_| self.speed_mps.is_some_and(|speed| speed >= 2.5))
            .map_or(0., |bearing| {
                ((bearing - c.bearing_deg + 180.).rem_euclid(360.) - 180.).abs()
            })
    }
    fn emission(self, c: &Candidate) -> f64 {
        let error = c.distance_m / self.accuracy_m.max(2.);
        let heading = self.angle(c) / 32.;
        (error * error + heading * heading) * 0.5
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MatchState {
    Acquiring,
    Matched,
    Ambiguous,
    Stationary,
    PoorAccuracy,
    Gap,
    Outlier,
    NoRoad,
    Disconnected,
    Budget,
}

#[derive(Clone, Debug, Serialize)]
pub struct Match {
    pub graph_sha256: String,
    pub state: MatchState,
    pub point: Option<DirectedPoint>,
    /// Contiguous directed suffix *before* point, valid on graph_sha256 only.
    /// For routing continuity only. Do not count this as verified traffic.
    pub preceding_edges: Vec<u32>,
    pub fraction: Option<f64>,
    /// Perpendicular residual between the input fix and its matched point.
    pub offset_m: Option<f64>,
    pub confidence: f64,
}

struct Hypothesis {
    road: Candidate,
    before: Vec<u32>,
    cost: f64,
}

pub struct Matcher {
    pin: String,
    last_seen: Option<u64>,
    anchor: Option<Fix>,
    frontier: Vec<Hypothesis>,
}

impl Matcher {
    pub fn new(router: &Router<'_>) -> Self {
        Self {
            pin: router.graph_sha256().to_owned(),
            last_seen: None,
            anchor: None,
            frontier: Vec::new(),
        }
    }
    /// Forget the entire session. A different graph requires a new matcher.
    pub fn reset(&mut self) {
        self.last_seen = None;
        self.anchor = None;
        self.frontier.clear();
    }
    fn none(&self, state: MatchState) -> Match {
        Match {
            graph_sha256: self.pin.clone(),
            state,
            point: None,
            preceding_edges: vec![],
            fraction: None,
            offset_m: None,
            confidence: 0.,
        }
    }
    fn lost(&mut self, state: MatchState) -> Match {
        self.anchor = None;
        self.frontier.clear();
        self.none(state)
    }
    /// No future fix can change an earlier result. Malformed, cross-graph
    /// and replayed input is rejected before touching the previous frontier.
    pub fn update(&mut self, router: &Router<'_>, fix: Fix) -> Result<Match, RouteError> {
        if self.pin != router.graph_sha256() {
            return Err(RouteError::InvalidRequest("matching graph changed"));
        }
        fix.validate(router)?;
        if self.last_seen.is_some_and(|t| t >= fix.t_ms) {
            return Err(RouteError::InvalidRequest("non-monotonic matching time"));
        }
        let gap = self.last_seen.is_some_and(|t| fix.t_ms - t > MAX_GAP_MS);
        self.last_seen = Some(fix.t_ms);
        match self.advance(router, fix, gap) {
            Err(RouteError::SearchBudget | RouteError::OutputBudget) => {
                Ok(self.lost(MatchState::Budget))
            }
            Err(e) => {
                self.lost(MatchState::Disconnected);
                Err(e)
            }
            Ok(output) => Ok(output),
        }
    }
    fn advance(&mut self, router: &Router<'_>, f: Fix, gap: bool) -> Result<Match, RouteError> {
        use MatchState::*;
        if f.accuracy_m > MAX_ACCURACY_M {
            return Ok(self.lost(PoorAccuracy));
        }
        if f.speed_mps.is_some_and(|v| v > SPEED_BOUND_MPS) {
            return Ok(self.lost(Outlier));
        }
        let stale_anchor = self.anchor.is_some_and(|a| f.t_ms - a.t_ms > MAX_GAP_MS);
        let radius = (2. * f.accuracy_m).max(5.);
        let choices = router.trace_candidates(f.p, radius)?;
        if choices.is_empty() {
            return Ok(self.lost(NoRoad));
        }
        let stopped = f.speed_mps.is_some_and(|v| v < 1.);
        if gap || stale_anchor || self.anchor.is_none() {
            let status = if gap {
                Gap
            } else if stopped {
                Stationary
            } else {
                Acquiring
            };
            return Ok(self.start(router, f, choices, status));
        }
        let a = self
            .anchor
            .ok_or(RouteError::Invariant("missing matching anchor"))?;
        let dt = (f.t_ms - a.t_ms) as f64 / 1000.;
        let chord = a.p.distance_m(f.p);
        let uncertainty = (a.accuracy_m + f.accuracy_m).max(3.);
        let bound = SPEED_BOUND_MPS * dt + uncertainty;
        if chord > bound {
            return Ok(self.lost(Outlier));
        }
        // Freeze the anchor during short pauses. Successive subthreshold
        // movements can then accumulate without inferring a stationary heading.
        if stopped || chord < (uncertainty * 0.33).max(1.5) {
            return Ok(self.none(Stationary));
        }
        let mut work = TraceBudget::default();
        let observation = Interval {
            a,
            f,
            dt,
            chord,
            uncertainty,
        };
        let mut next = BTreeMap::new();
        for prev in &self.frontier {
            for road in &choices {
                let paths =
                    router.trace_paths(&prev.road, road, &prev.before, &[], bound, &mut work)?;
                for path in paths {
                    let cost = prev.cost + f.emission(road) + observation.transition(&path);
                    let mut before = prev.before.clone();
                    before.extend_from_slice(&path.edges[..path.edges.len() - 1]);
                    // The restriction automaton has no rule longer than MAX_HISTORY.
                    before.drain(..before.len().saturating_sub(MAX_HISTORY));
                    let edge = road.point.edge_id;
                    let key = (edge, router.trace_state(&before, edge)?);
                    let best = next.entry(key).or_insert_with(|| Hypothesis {
                        road: road.clone(),
                        before: Vec::new(),
                        cost: f64::INFINITY,
                    });
                    if cost < best.cost {
                        best.cost = cost;
                        best.before = before;
                    }
                    if next.len() > MAX_STATES {
                        return Err(RouteError::SearchBudget);
                    }
                }
            }
        }
        self.frontier = next.into_values().collect();
        self.anchor = Some(f);
        Ok(self.decide(f))
    }
    fn start(
        &mut self,
        router: &Router<'_>,
        f: Fix,
        choices: Vec<Candidate>,
        status: MatchState,
    ) -> Match {
        // A cold start midway through a multi-edge restriction cannot
        // assume that the unobserved prefix was unrestricted.
        if choices.iter().any(|c| router.trace_needs_history(c)) {
            return self.lost(if status == MatchState::Gap {
                status
            } else {
                MatchState::Ambiguous
            });
        }
        self.anchor = Some(f);
        self.frontier = choices
            .into_iter()
            .map(|road| Hypothesis {
                cost: f.emission(&road),
                road,
                before: Vec::new(),
            })
            .collect();
        self.none(status)
    }
    fn decide(&mut self, f: Fix) -> Match {
        self.frontier.sort_by(|a, b| a.cost.total_cmp(&b.cost));
        let Some(first) = self.frontier.first() else {
            return self.lost(MatchState::Disconnected);
        };
        let minimum = first.cost;
        if minimum > 8. {
            return self.lost(MatchState::Outlier);
        }
        for item in &mut self.frontier {
            item.cost -= minimum;
        }
        // A unique reachable edge still needs a good observation fit.
        let best = &self.frontier[0];
        let margin = self
            .frontier
            .get(1)
            .map_or(1., |other| 1. - (-other.cost).exp());
        let fit = (-0.28 * f.emission(&best.road) - 0.07 * minimum).exp();
        let quality = (10. / f.accuracy_m).min(1.);
        let confidence = margin * fit * quality;
        if confidence < MIN_SCORE || !best.road.is_interior() || f.angle(&best.road) > 65. {
            return self.none(MatchState::Ambiguous);
        }
        // Commit to this history. The next interval may not silently
        // originate on a different, previously discarded parallel road.
        self.frontier.truncate(1);
        let best = &self.frontier[0];
        Match {
            graph_sha256: self.pin.clone(),
            state: MatchState::Matched,
            point: Some(best.road.point),
            preceding_edges: best.before.clone(),
            fraction: Some(best.road.fraction()),
            offset_m: Some(best.road.distance_m),
            confidence,
        }
    }
}

struct Interval {
    a: Fix,
    f: Fix,
    dt: f64,
    chord: f64,
    uncertainty: f64,
}
impl Interval {
    /// Compare routed distance with both the observed chord and any valid
    /// speed measurements. Baseline travel time is weak evidence only.
    fn transition(&self, path: &Path) -> f64 {
        let chord_penalty =
            (path.distance_m - self.chord).abs() / (self.uncertainty + 0.18 * self.chord);
        let speed_penalty = if let (Some(s), Some(t)) = (self.a.speed_mps, self.f.speed_mps) {
            (path.distance_m - 0.5 * (s + t) * self.dt).abs()
                / (self.uncertainty + 1.5 * self.dt * self.dt)
        } else {
            0.
        };
        let shortfall = ((path.baseline_duration_s - self.dt) / (self.dt + 0.5)).clamp(0., 5.);
        chord_penalty + 0.65 * speed_penalty + 0.25 * shortfall
    }
}
