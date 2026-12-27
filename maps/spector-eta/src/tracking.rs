//! Conservative streaming map matching on a pinned graph. Receives only
//! published measurements, never a planned route or an extrapolated position.
//! One owner serializes the accepted stream per assignment and route revision.
//! All coordinates and identifiers here are internal, not passenger DTOs.

use super::*;
use crate::live::{LiveError, Scope};
use spector_routing::{
    fleet::{MAX_DRIVER_OFFSET_M, MAX_HISTORY},
    trace::{Candidate, Path, TraceBudget},
};
use std::collections::VecDeque;
mod duty;
mod handoff;
mod motion;
pub mod passenger;
pub use duty::{Duty, DutyTracker};
pub use motion::{DisplayPoint, Motion, Playback};

pub const MAX_GAP_MS: i64 = 10_000;
pub const MAX_INTERVALS: usize = 8;
const MAX_SPEED_MPS: f64 = 45.;
const MAX_MATCH_ERROR_M: f64 = 15.;

fn valid_interval(ms: i64) -> bool {
    (500..=MAX_GAP_MS).contains(&ms)
}

#[derive(Clone, Copy)]
pub struct Sample<'a, S = Scope> {
    pub scope: S,
    /// Positive, contiguous server sequence within this scope. Advance even
    /// for skipped or unusable observations. Never number HTTP polls.
    pub sequence: u64,
    pub location: &'a Location,
    pub now_ms: i64,
}

#[derive(Debug, Error)]
pub enum TrackingError {
    #[error("unrelated assignment, graph or stream")]
    Scope,
    #[error("out of order or conflicting tracking observation")]
    Sequence,
    #[error("unusable observation: {0:?}")]
    Observation(fleet::Status),
    #[error(transparent)]
    Graph(#[from] RouteError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// Single observation, no motion. Only a unique, oriented projection
    /// can be used for ETA. A road point never establishes lane identity.
    Acquired,
    Matched,
    BelowResolution,
    Ambiguous,
    Junction,
    NoRoad,
    HeadingConflict,
    LowAccuracy,
    MissingHistory,
    Gap,
    NoTransition,
    InconsistentMotion,
    OverBudget,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Source {
    Assigned(Scope),
    Duty(Duty),
}
impl Source {
    fn vehicle(self) -> Uuid {
        match self {
            Self::Assigned(s) => s.vehicle_id,
            Self::Duty(s) => s.vehicle_id,
        }
    }
    fn start(self) -> i64 {
        match self {
            Self::Assigned(s) => s.started_at_ms,
            Self::Duty(s) => s.started_at_ms,
        }
    }
}

/// Private correlation data. The application must issue opaque, scoped tokens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cursor {
    source: Source,
    pub graph_sha256: String,
    pub sequence: u64,
    pub sample_id: Uuid,
    pub recorded_at_ms: i64,
}

#[derive(Clone, Debug)]
struct Projection {
    road: Candidate,
    before: Vec<u32>,
}

#[derive(Clone, Debug)]
pub struct Observation {
    cursor: Cursor,
    location: Location,
    evaluated_at_ms: i64,
    status: Status,
    matched: Option<Projection>,
    motion: Option<Arc<Motion>>,
}

impl Observation {
    pub fn scope(&self) -> Option<Scope> {
        match self.cursor.source {
            Source::Assigned(s) => Some(s),
            Source::Duty(_) => None,
        }
    }
    pub fn cursor(&self) -> &Cursor {
        &self.cursor
    }
    pub fn status(&self) -> Status {
        self.status
    }
    pub fn location(&self) -> &Location {
        &self.location
    }
    /// Most recent historical interval, for internal inspection. Use
    /// Tracker::playback_after for continuity and expiry at publication.
    pub fn motion(&self) -> Option<&Motion> {
        self.motion.as_deref()
    }
    pub fn matched_driver(&self) -> Option<MatchedDriver<'_>> {
        let p = self.matched.as_ref()?;
        Some(MatchedDriver {
            graph_sha256: &self.cursor.graph_sha256,
            vehicle_id: self.cursor.source.vehicle(),
            sample_id: self.cursor.sample_id,
            recorded_at_ms: self.cursor.recorded_at_ms,
            point: p.road.point,
            preceding_edges: &p.before,
        })
    }
    pub fn road_bearing_deg(&self) -> Option<f64> {
        self.matched.as_ref().map(|p| p.road.bearing_deg)
    }
    pub fn offset_m(&self) -> Option<f64> {
        self.matched.as_ref().map(|p| p.road.distance_m)
    }
}

impl Tracker {
    /// Feed only the latest actual observation to the live service. A failed match never
    /// falls back to coordinate routing or to an interpolated display point.
    pub fn update_eta(
        &self,
        engine: &EtaEngine,
        expected: &Cursor,
        session: &mut live::Session,
        generation: Option<SnapshotSlice>,
        now_ms: i64,
        guard: impl FnOnce(&Route, Option<&Route>) -> bool,
    ) -> Result<live::Estimate, LiveError> {
        let current = self
            .last
            .as_ref()
            .filter(|o| o.cursor() == expected)
            .ok_or(LiveError::OutOfOrder)?;
        if now_ms < current.evaluated_at_ms {
            return Err(LiveError::OutOfOrder);
        }
        let driver = current
            .matched_driver()
            .ok_or(LiveError::Observation(fleet::Status::MissingMatch))?;
        session.update_from_stream(
            engine,
            live::Update {
                scope: current.scope().ok_or(LiveError::Scope)?,
                now_ms,
                location: &current.location,
                driver,
                generation,
            },
            guard,
            Some((self.matched_since_ms, &self.reversals)),
        )
    }
}

pub struct Tracker {
    source: Source,
    graph: String,
    reversals: Vec<(u32, u32)>,
    last: Option<Observation>,
    matched_since_ms: i64,
    // Ambiguous isolated projections can be resolved by direction of motion.
    // Never restart in the middle of a turn restriction with invented history.
    seeds: Vec<Projection>,
    intervals: VecDeque<Arc<Motion>>,
}

impl EtaEngine {
    pub fn tracker(
        &self,
        scope: Scope,
        permitted_reversals: &[(u32, u32)],
    ) -> Result<Tracker, TrackingError> {
        scope.validate().map_err(|_| TrackingError::Scope)?;
        self.bind_tracker(Source::Assigned(scope), permitted_reversals)
    }
    fn bind_tracker(
        &self,
        source: Source,
        permitted_reversals: &[(u32, u32)],
    ) -> Result<Tracker, TrackingError> {
        self.router.validate_trace_reversals(permitted_reversals)?;
        Ok(Tracker {
            source,
            graph: self.graph_sha().into(),
            reversals: permitted_reversals.to_vec(),
            last: None,
            matched_since_ms: 0,
            seeds: Vec::new(),
            intervals: VecDeque::new(),
        })
    }
}

impl Tracker {
    /// Do not use an error as authorization to keep the previous marker.
    /// A missing input sequence forces a break even if the time gap is short.
    pub fn observe(
        &mut self,
        engine: &EtaEngine,
        sample: Sample<'_>,
    ) -> Result<Observation, TrackingError> {
        self.step(
            engine,
            Source::Assigned(sample.scope),
            sample.sequence,
            sample.location,
            sample.now_ms,
            None,
        )
    }
    fn step(
        &mut self,
        engine: &EtaEngine,
        source: Source,
        sequence: u64,
        location: &Location,
        now_ms: i64,
        handoff: Option<&Observation>,
    ) -> Result<Observation, TrackingError> {
        let r = &location.record;
        let f = &r.fix;
        if source != self.source
            || self.graph != engine.graph_sha()
            || f.recorded_at_ms < source.start()
            || r.received_at_ms < source.start()
        {
            return Err(TrackingError::Scope);
        }
        if sequence == 0 {
            return Err(TrackingError::Sequence);
        }
        let age = engine
            .fix_age(source.vehicle(), location, now_ms)
            .map_err(TrackingError::Observation)?;
        if age >= FRESH_MS {
            return Err(TrackingError::Observation(fleet::Status::StaleFix));
        }
        f.validate_time(r.received_at_ms)
            .map_err(|_| TrackingError::Observation(fleet::Status::InvalidReceipt))?;
        if let Some(prev) = &mut self.last {
            if now_ms < prev.evaluated_at_ms {
                return Err(TrackingError::Sequence);
            }
            if prev.cursor.sequence == sequence && prev.location.record == *r {
                prev.evaluated_at_ms = now_ms;
                prev.location = Location::at(r.clone(), now_ms);
                return Ok(prev.clone());
            }
            if prev.cursor.sequence >= sequence
                || prev.cursor.sample_id == f.sample_id
                || prev.cursor.recorded_at_ms >= f.recorded_at_ms
            {
                return Err(TrackingError::Sequence);
            }
        }
        let mut next = Observation {
            cursor: Cursor {
                source,
                sequence,
                graph_sha256: self.graph.clone(),
                sample_id: f.sample_id,
                recorded_at_ms: f.recorded_at_ms,
            },
            location: Location::at(r.clone(), now_ms),
            evaluated_at_ms: now_ms,
            status: Status::NoRoad,
            matched: None,
            motion: None,
        };
        let seeds = match self.resolve(&engine.router, &mut next, handoff) {
            Ok(s) => s,
            Err(RouteError::SearchBudget | RouteError::OutputBudget) => {
                next.status = Status::OverBudget;
                Vec::new()
            }
            Err(e) => return Err(e.into()),
        };
        if let Some(m) = &next.motion {
            if self.intervals.len() >= MAX_INTERVALS {
                self.intervals.pop_front();
            }
            self.intervals.push_back(m.clone());
        } else {
            self.intervals.clear();
        }
        if next.matched.is_none() {
            self.matched_since_ms = 0;
        } else if self.matched_since_ms == 0 {
            self.matched_since_ms = f.recorded_at_ms;
        }
        self.seeds = seeds;
        self.last = Some(next.clone());
        Ok(next)
    }

    fn resolve(
        &self,
        router: &Router<'_>,
        next: &mut Observation,
        handoff: Option<&Observation>,
    ) -> Result<Vec<Projection>, RouteError> {
        let f = &next.location.record.fix;
        if f.accuracy_m > MAX_MATCH_ERROR_M {
            next.status = Status::LowAccuracy;
            return Ok(vec![]);
        }
        // Keep all credible overlapping roads and levels. If any candidate
        // was truncated the router fails closed before considering headings.
        let radius = (f.accuracy_m * 2.).clamp(8., MAX_DRIVER_OFFSET_M);
        let mut choices = router.trace_candidates(f.coordinate, radius)?;
        let Some(best) = choices.iter().map(|p| p.distance_m).min_by(f64::total_cmp) else {
            return Ok(vec![]);
        };
        choices.retain(|p| p.distance_m <= best + f.accuracy_m.max(4.));
        if choices.iter().any(|c| !c.is_interior()) {
            next.status = Status::Junction;
            return Ok(vec![]);
        }
        // Device course is weak at low speed. A stationary bearing must not
        // decide between coincident, opposite directions on a two-way road.
        let heading = f
            .heading_deg
            .filter(|_| f.speed_mps.is_some_and(|v| v >= 2.5));
        if let Some(angle) = heading {
            choices
                .retain(|p| ((p.bearing_deg - angle + 180.).rem_euclid(360.) - 180.).abs() <= 50.);
            if choices.is_empty() {
                next.status = Status::HeadingConflict;
                return Ok(vec![]);
            }
        }
        // A handoff borrows the previous observation for this transition only.
        // The old and new sequences belong to different authorization scopes.
        let previous = handoff.or(self.last.as_ref());
        let dt = previous.map(|p| f.recorded_at_ms - p.cursor.recorded_at_ms);
        let gap = previous.is_some_and(|p| {
            (handoff.is_none() && p.cursor.sequence.checked_add(1) != Some(next.cursor.sequence))
                || dt.is_some_and(|n| !valid_interval(n))
                || next.evaluated_at_ms - p.cursor.recorded_at_ms >= FRESH_MS
        });
        if gap || self.seeds.is_empty() {
            next.status = if gap {
                Status::Gap
            } else if choices.len() == 1 {
                Status::Acquired
            } else {
                Status::Ambiguous
            };
            let seeds = restart(router, choices, &mut next.status);
            if seeds.len() == 1 && !gap {
                next.matched = Some(seeds[0].clone());
            }
            return Ok(seeds);
        }
        let prev = previous.ok_or(RouteError::Invariant("missing trace origin"))?;
        let elapsed = dt.ok_or(RouteError::Invariant("missing trace interval"))? as f64 / 1000.;
        let limit = MAX_SPEED_MPS * elapsed;
        let first = &prev.location.record.fix;
        let chord = f.coordinate.distance_m(first.coordinate);
        let uncertainty = (f.accuracy_m + first.accuracy_m).max(3.);
        if chord > limit + uncertainty {
            next.status = Status::NoTransition;
            return Ok(vec![]);
        }
        let mut budget = TraceBudget::default();
        let mut unique = None;
        for from in &self.seeds {
            for to in &choices {
                let paths = router.trace_paths(
                    &from.road,
                    to,
                    &from.before,
                    &self.reversals,
                    // Widen the ambiguity test only. Additional uncertainty
                    // may reveal another path but must never authorize overspeed.
                    limit + uncertainty,
                    &mut budget,
                )?;
                for path in paths {
                    if unique.is_some() {
                        next.status = Status::Ambiguous;
                        return Ok(restart(router, choices, &mut next.status));
                    }
                    unique = Some((from, to.clone(), path));
                }
            }
        }
        let Some((from, to, path)) = unique else {
            next.status = Status::NoTransition;
            // Reverse jitter on one and the same directed segment does not
            // establish motion or change the already validated turn history.
            if chord <= uncertainty
                && self.seeds.len() == 1
                && choices.len() == 1
                && self.seeds[0].road.point.edge_id == choices[0].point.edge_id
            {
                next.status = Status::BelowResolution;
                return Ok(vec![Projection {
                    road: choices[0].clone(),
                    before: self.seeds[0].before.clone(),
                }]);
            }
            return Ok(vec![]);
        };
        if path.distance_m > limit {
            next.status = Status::NoTransition;
            return Ok(vec![]);
        }
        // Topology alone is insufficient. A detour far longer than the
        // measured displacement requires support at both ends. Apply the veto
        // only after uniqueness so a heuristic cannot select a winning path.
        let speeds = first.speed_mps.zip(f.speed_mps);
        let supported = speeds.is_some_and(|(a, b)| {
            let expected = (a + b) * 0.5 * elapsed;
            // Allow a 4 m/s² triangular speed excursion plus sensor tolerance.
            let margin = elapsed * elapsed + 2. * elapsed + uncertainty;
            (a.max(b) > 0.7) && (path.distance_m - expected).abs() <= margin
        });
        let detour = path.distance_m > 2. * chord + uncertainty;
        let significant = path.distance_m > uncertainty && chord > uncertainty;
        if (detour
            && (!supported
                || heading.is_none()
                || first.heading_deg.is_none()
                || first.speed_mps.is_none_or(|v| v < 2.5)))
            || (significant && speeds.is_some() && !supported)
        {
            next.status = Status::InconsistentMotion;
            return Ok(vec![]);
        }
        if !significant && (self.seeds.len() != 1 || choices.len() != 1 || path.edges.len() != 1) {
            next.status = Status::BelowResolution;
            return Ok(restart(router, choices, &mut next.status));
        }
        let mut before = from.before.clone();
        before.extend_from_slice(&path.edges[..path.edges.len() - 1]);
        if before.len() > MAX_HISTORY {
            before.drain(..before.len() - MAX_HISTORY);
        }
        let projection = Projection { road: to, before };
        if significant && handoff.is_none() && matches!(self.source, Source::Assigned(_)) {
            next.motion = Some(Arc::new(Motion::new(prev, next, path)));
        }
        next.status = if significant {
            Status::Matched
        } else {
            Status::BelowResolution
        };
        next.matched = Some(projection.clone());
        Ok(vec![projection])
    }
}

fn restart(router: &Router<'_>, choices: Vec<Candidate>, status: &mut Status) -> Vec<Projection> {
    if choices.iter().any(|c| router.trace_needs_history(c)) {
        if *status == Status::Acquired {
            *status = Status::MissingHistory;
        }
        return vec![];
    }
    choices
        .into_iter()
        .map(|road| Projection {
            road,
            before: vec![],
        })
        .collect()
}
