//! MAPS-08. Stateful, graph-pinned navigation for controlled testing.
//! The raw fix is never replaced with an unconfirmed projection. No storage,
//! clocks, network calls or automatic background recording in this module.
use super::*;
use crate::matching::{Fix, Matcher};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};
mod plan;
pub use plan::{Alternative, Endpoint, Maneuver, Plan};
pub mod replay;

pub type Position = [f64; 2];
fn pos(p: Coordinate) -> Position {
    [p.lon, p.lat]
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub region: String,
    pub graph_sha256: String,
    pub origin: Position,
    pub destination: Position,
}

impl Request {
    fn checked(&self, router: &Router<'_>) -> Result<RouteRequest, RouteError> {
        if self.graph_sha256 != router.graph_sha256()
            || self.region != router.graph.artifact().source.region
        {
            return Err(RouteError::InvalidRequest(
                "navigation graph or region mismatch",
            ));
        }
        let inside = |[x, y]: Position| {
            Coordinate::new(x, y)
                .ok()
                .filter(|p| router.contains(*p))
                .ok_or(RouteError::InvalidRequest("outside pilot"))
        };
        let origin = inside(self.origin)?;
        let destination = inside(self.destination)?;
        if origin.distance_m(destination) < 10. {
            return Err(RouteError::InvalidRequest("endpoints too close"));
        }
        Ok(RouteRequest {
            origin,
            destination,
            options: RouteOptions {
                snap_radius_m: 80.,
                snap_slack_m: Some(5.),
                ..Default::default()
            },
        })
    }
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Acquiring,
    Uncertain,
    Tracking,
    Deviating,
    OffRoute,
    Rerouted,
    Arrived,
}

#[derive(Clone, Debug, Serialize)]
pub struct Frame {
    pub t_ms: u64,
    pub raw: Position,
    pub matched: Option<Position>,
    pub confidence: f64,
    pub state: Status,
    pub route: usize,
    pub remaining_m: f64,
    pub remaining_s: f64,
    pub next: Option<usize>,
    pub to_next_m: Option<f64>,
    pub cue: Option<&'static str>,
}

struct PathIndex {
    // Distances are measured along the chosen directed route. Never use
    // proximity alone to promote a fix on a parallel lane or overpass.
    locations: HashMap<u32, Vec<(usize, f64, f64)>>,
}
impl PathIndex {
    fn build(r: &Route) -> Self {
        let mut locations = HashMap::<_, Vec<_>>::new();
        let (mut d, mut t) = (0., 0.);
        for (i, s) in r.segments.iter().enumerate() {
            locations.entry(s.edge_id).or_default().push((i, d, t));
            d += s.distance_m;
            t += s.baseline_duration_s;
        }
        Self { locations }
    }
    fn locate(&self, r: &Route, edge: u32, f: f64, lower: f64, upper: f64) -> Option<(f64, f64)> {
        let mut valid = self.locations.get(&edge)?.iter().filter_map(|&(i, d, t)| {
            let s = &r.segments[i];
            let p = (f - s.from_fraction) / (s.to_fraction - s.from_fraction);
            let m = d + p * s.distance_m;
            if m < lower || m > upper || p * s.distance_m < -3. || (p - 1.) * s.distance_m > 3. {
                return None;
            }
            let p = p.clamp(0., 1.);
            Some((d + p * s.distance_m, t + p * s.baseline_duration_s))
        });
        let hit = valid.next()?;
        valid.next().is_none().then_some(hit)
    }
}

const DEADLINE: Duration = Duration::from_secs(3);
#[derive(Debug)]
pub struct Replan {
    token: Arc<()>,
    started: Instant,
    point: DirectedPoint,
    history: Vec<u32>,
    destination: Snap,
    request: RouteRequest,
    graph: String,
}
pub struct Replacement {
    token: Arc<()>,
    started: Instant,
    route: Route,
    plan: Plan,
}
impl Replan {
    /// May run on a worker. The session stays responsive, and an update or
    /// cancellation invalidates this generation without accepting a late path.
    pub fn calculate(
        self,
        router: &Router<'_>,
        limits: SearchLimits,
    ) -> Result<Replacement, RouteError> {
        if self.graph != router.graph_sha256() {
            return Err(RouteError::InvalidRequest("replan graph changed"));
        }
        if self.started.elapsed() > DEADLINE || Arc::strong_count(&self.token) < 2 {
            return Err(RouteError::SearchBudget);
        }
        let snap = router.directed_snap(self.point, self.request.options, "navigation")?;
        let path_state = router.entered_history(&self.history, snap.edge_id)?;
        let mut prior = 0;
        for &edge in &self.history {
            prior = router
                .graph
                .advance_restrictions(prior, edge)
                .ok_or(RouteError::InvalidRequest("history"))?;
        }
        let route = router.route_internal(
            self.request,
            limits,
            None,
            Constraints {
                origin: Some(Continuation {
                    snap,
                    incoming: None,
                    path_state,
                    already_entered: true,
                }),
                destination: Some(self.destination),
                blocked: &[],
            },
        )?;
        let plan = Plan::build(router, &route, None, prior)?;
        if self.started.elapsed() > DEADLINE {
            return Err(RouteError::SearchBudget);
        }
        Ok(Replacement {
            token: self.token,
            started: self.started,
            route,
            plan,
        })
    }
}

pub struct Navigation {
    route: Route,
    request: RouteRequest,
    plan: Plan,
    index: PathIndex,
    matcher: Matcher,
    progress: (f64, f64),
    last_t: Option<u64>,
    last_on: Option<u64>,
    away: Option<(u64, usize)>,
    last_attempt: Option<u64>,
    token: Option<Arc<()>>,
    revision: usize,
    arrived: bool,
    spoken: Option<(usize, &'static str)>,
}
impl Navigation {
    pub fn start(
        router: &Router<'_>,
        req: &Request,
        limits: SearchLimits,
        alternative: bool,
    ) -> Result<Self, RouteError> {
        let request = req.checked(router)?;
        let (route, other) = if alternative {
            let result = router.alternatives(request, limits, 1)?;
            (result.primary, result.alternatives.into_iter().next())
        } else {
            (router.route_with_limits(request, limits)?, None)
        };
        if route.distance_m < 10.0 {
            return Err(RouteError::NoRoute);
        }
        let plan = Plan::build(router, &route, other.as_ref(), 0)?;
        let index = PathIndex::build(&route);
        Ok(Self {
            route,
            request,
            plan,
            index,
            matcher: Matcher::new(router),
            progress: (0., 0.),
            last_t: None,
            last_on: None,
            away: None,
            last_attempt: None,
            token: None,
            revision: 0,
            arrived: false,
            spoken: None,
        })
    }
    pub fn plan(&self) -> &Plan {
        &self.plan
    }
    pub fn route(&self) -> &Route {
        &self.route
    }
    pub fn cancel_replan(&mut self) {
        self.token = None;
    }
    pub fn install(&mut self, r: Replacement) -> bool {
        if self
            .token
            .as_ref()
            .is_none_or(|t| !Arc::ptr_eq(&r.token, t))
            || r.started.elapsed() > DEADLINE
        {
            return false;
        }
        self.cancel_replan();
        self.index = PathIndex::build(&r.route);
        self.route = r.route;
        self.plan = r.plan;
        self.revision += 1;
        self.progress = (0., 0.);
        self.last_on = self.last_t;
        self.away = None;
        self.spoken = None;
        true
    }
    /// Invalid/out-of-order events never move progress. Loss of confidence
    /// suppresses cues and breaks the consecutive deviation run.
    pub fn observe(
        &mut self,
        router: &Router<'_>,
        fix: Fix,
    ) -> Result<(Frame, Option<Replan>), RouteError> {
        if self.route.graph_sha256 != router.graph_sha256()
            || self.last_t.is_some_and(|t| fix.t_ms <= t)
            || self.arrived
        {
            return Err(RouteError::InvalidRequest(
                "stale or ended navigation session",
            ));
        }
        let m = self.matcher.update(router, fix)?;
        self.cancel_replan();
        let t = fix.t_ms;
        if self.last_t.is_some_and(|v| t - v > 5000) {
            self.away = None
        }
        let first = self.last_t.is_none();
        self.last_t = Some(t);
        let mut state = if first {
            Status::Acquiring
        } else {
            Status::Uncertain
        };
        let mut pending = None;
        if let (Some(p), Some(f)) = (m.point, m.fraction) {
            let window = self.last_on.map_or(self.route.distance_m + 5., |v| {
                self.progress.0 + 30. + (t - v) as f64 * 0.060
            });
            let hit = self
                .index
                .locate(&self.route, p.edge_id, f, self.progress.0 - 12., window);
            if let Some((meters, seconds)) = hit {
                if meters >= self.progress.0 {
                    self.progress = (meters, seconds)
                }
                self.away = None;
                self.last_on = Some(t);
                state = Status::Tracking;
                if self.route.distance_m - self.progress.0 <= 12.
                    && p.coordinate
                        .distance_m(self.route.destination_snap.coordinate)
                        <= 12.
                    && fix.speed_mps.is_some_and(|speed| speed <= 4.0)
                    && self.progress.0 > 0.
                {
                    state = Status::Arrived;
                    self.arrived = true;
                    self.progress = (self.route.distance_m, self.route.baseline_duration_s);
                }
            } else if !self.index.locations.contains_key(&p.edge_id)
                && fix.speed_mps.is_some_and(|s| s > 1.0)
            {
                let (start, count) = self.away.get_or_insert((t, 0));
                *count += 1;
                state = Status::Deviating;
                if *count >= 3 && t - *start >= 3000 {
                    state = Status::OffRoute;
                    if self.last_attempt.is_none_or(|v| t - v >= 12000) && f > 1e-8 && f < 1. - 1e-8
                    {
                        self.last_attempt = Some(t);
                        let token = Arc::new(());
                        self.token = Some(token.clone());
                        pending = Some(Replan {
                            token,
                            started: Instant::now(),
                            point: p,
                            history: m.preceding_edges,
                            destination: self.route.destination_snap.clone(),
                            request: RouteRequest {
                                origin: p.coordinate,
                                ..self.request
                            },
                            graph: self.route.graph_sha256.clone(),
                        });
                    }
                }
            } else {
                self.away = None
            }
        } else {
            self.away = None
        }
        let next = if state == Status::Tracking {
            let i = self
                .plan
                .maneuvers
                .partition_point(|turn| turn.at_m <= self.progress.0 + 0.5);
            (i < self.plan.maneuvers.len()).then_some(i)
        } else {
            None
        };
        let to_next_m = next.map(|i| self.plan.maneuvers[i].at_m - self.progress.0);
        let mut cue = None;
        if let (Some(i), Some(d)) = (next, to_next_m) {
            let speed = fix.speed_mps.unwrap_or(0.);
            let phase = if d < (speed * 3.).clamp(12., 65.) {
                Some("now")
            } else if d < (speed * 11.).clamp(45., 350.) {
                Some("prepare")
            } else {
                None
            };
            if let Some(kind) = phase {
                if self.spoken != Some((i, kind)) && self.spoken != Some((i, "now")) {
                    self.spoken = Some((i, kind));
                    cue = Some(kind);
                }
            }
        }
        Ok((
            Frame {
                t_ms: t,
                raw: pos(fix.p),
                matched: m.point.map(|p| pos(p.coordinate)),
                confidence: m.confidence,
                state,
                route: self.revision,
                remaining_m: (self.route.distance_m - self.progress.0).max(0.),
                remaining_s: (self.route.baseline_duration_s - self.progress.1).max(0.),
                next,
                to_next_m,
                cue,
            },
            pending,
        ))
    }
}
