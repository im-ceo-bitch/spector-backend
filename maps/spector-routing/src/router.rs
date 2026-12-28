use crate::model::*;
use pathfinding::prelude::astar;
use spector_road_graph::{
    model::{Coordinate, Edge},
    RoadGraph, Snap,
};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    ops::Deref,
    sync::Arc,
};
use thiserror::Error;

pub mod fleet;
mod journey;
mod matrix;
pub mod navigation;
mod reachability;
pub mod trace;
pub use matrix::{PreparedTargets, TargetCell, TargetMetrics, TargetRow};

const MAX_RADIUS_M: f64 = 500.0;
const SPATIAL_LIMIT: usize = 100;
const END_EPSILON: f64 = 1e-9;

#[derive(Debug, Error)]
pub enum RouteError {
    #[error("invalid route request: {0}")]
    InvalidRequest(&'static str),
    #[error("no eligible road candidate near {0}")]
    NoSnap(&'static str),
    #[error("spatial query failed: {0}")]
    Spatial(#[source] anyhow::Error),
    #[error("no route between the retained directed snap candidates under the selected policy")]
    NoRoute,
    #[error("route search budget exhausted; result not returned")]
    SearchBudget,
    #[error("route output exceeds segment budget")]
    OutputBudget,
    #[error("graph fingerprint failed: {0}")]
    Fingerprint(#[source] anyhow::Error),
    #[error("internal graph/search invariant violated: {0}")]
    Invariant(&'static str),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum State {
    Start,
    Begin(usize),
    After(u32, u32),
    Finish(usize),
    Goal(usize),
}
#[derive(Clone, Copy)]
struct Metrics {
    distance_m: f64,
    time_s: f64,
}
impl Metrics {
    fn new(from: Coordinate, to: Coordinate, speed_kmh: f64) -> Self {
        let distance_m = from.distance_m(to);
        Self {
            distance_m,
            time_s: distance_m * 3.6 / speed_kmh,
        }
    }
    fn cost(self, objective: Objective) -> u64 {
        match objective {
            Objective::Shortest => (self.distance_m * 1000.0).ceil() as u64,
            Objective::Fastest => (self.time_s * 1000.0).ceil() as u64,
        }
    }
}
#[derive(Clone, Copy)]
struct Piece {
    edge: u32,
    from_fraction: f64,
    to_fraction: f64,
    from: Coordinate,
    to: Coordinate,
    metrics: Metrics,
}
/// A destination may be reached at the present node without traversing its snapped edge.
#[derive(Clone, Copy)]
enum Finish {
    Here,
    Traverse(Piece),
}
struct Budget {
    limits: SearchLimits,
    stats: SearchStats,
    failure: Option<RouteError>,
}
impl Budget {
    fn new(limits: SearchLimits, origins: usize, destinations: usize) -> Self {
        Self {
            limits,
            stats: SearchStats {
                origin_candidates: origins,
                destination_candidates: destinations,
                ..SearchStats::default()
            },
            failure: None,
        }
    }
    fn expand(&mut self) -> bool {
        if self.failure.is_some() {
            return false;
        }
        if self.stats.expanded_states >= self.limits.max_expanded {
            self.failure = Some(RouteError::SearchBudget);
            return false;
        }
        self.stats.expanded_states += 1;
        true
    }
    fn examine(&mut self) -> bool {
        if self.failure.is_some() {
            return false;
        }
        if self.stats.examined_transitions >= self.limits.max_examined {
            self.failure = Some(RouteError::SearchBudget);
            return false;
        }
        self.stats.examined_transitions += 1;
        true
    }
}

/// Shared graph ownership allows a prepared routing engine in the HTTP server;
/// existing local tools can still borrow their graph without copying it.
#[derive(Clone)]
enum GraphRef<'a> {
    Borrowed(&'a RoadGraph),
    Shared(Arc<RoadGraph>),
}
impl Deref for GraphRef<'_> {
    type Target = RoadGraph;
    fn deref(&self) -> &RoadGraph {
        match self {
            Self::Borrowed(g) => g,
            Self::Shared(g) => g,
        }
    }
}
/// Sparse trusted speed override tied to one exact graph release. Values are
/// capped at the static baseline to keep the existing A* lower bound admissible.
pub struct SpeedOverlay {
    graph_sha256: String,
    speeds: BTreeMap<u32, f64>,
}
impl SpeedOverlay {
    pub fn speed(&self, edge_id: u32) -> Option<f64> {
        self.speeds.get(&edge_id).copied()
    }
}
#[derive(Clone)]
struct Continuation {
    snap: Snap,
    incoming: Option<u32>,
    path_state: u32,
    already_entered: bool,
}
#[derive(Default)]
struct Constraints<'a> {
    origin: Option<Continuation>,
    destination: Option<Snap>,
    blocked: &'a [u32],
}
#[derive(Clone)]
pub struct Router<'a> {
    graph: GraphRef<'a>,
    full: Arc<[Metrics]>,
    graph_sha256: String,
    max_speed_kmh: f64,
    // The restriction machine cannot retain a multi-edge prefix ending on
    // an edge outside this set. Membership only disables an optimization.
    history_sensitive: Arc<BTreeSet<u32>>,
    reachability: reachability::Reachability,
}
impl<'a> Router<'a> {
    /// Build once per pinned graph; reuse concurrently through immutable references.
    pub fn new(graph: &'a RoadGraph) -> Result<Self, RouteError> {
        Self::from_graph(GraphRef::Borrowed(graph))
    }
    fn from_graph(graph: GraphRef<'a>) -> Result<Self, RouteError> {
        let a = graph.artifact();
        let graph_sha256 = graph.fingerprint().to_owned();
        // Use exact WGS84 segment distances for both costs and admissible lower bounds.
        let full = a
            .edges
            .iter()
            .map(|e| {
                Metrics::new(
                    a.nodes[e.from as usize].coordinate,
                    a.nodes[e.to as usize].coordinate,
                    e.baseline_speed_kmh,
                )
            })
            .collect();
        let max_speed_kmh = a
            .edges
            .iter()
            .map(|e| e.baseline_speed_kmh)
            .fold(0.0, f64::max);
        let history_sensitive = Arc::new(
            a.path_restrictions
                .iter()
                .flat_map(|rule| rule.edges.iter().skip(1).copied())
                .collect(),
        );
        Ok(Self {
            reachability: reachability::Reachability::new(&graph),
            graph,
            history_sensitive,
            full,
            graph_sha256,
            max_speed_kmh,
        })
    }
    pub fn route(&self, request: RouteRequest) -> Result<Route, RouteError> {
        self.route_with_limits(request, SearchLimits::default())
    }
    pub fn compare(&self, mut request: RouteRequest) -> Result<RouteComparison, RouteError> {
        request.options.objective = Objective::Fastest;
        let fastest = self.route(request)?;
        request.options.objective = Objective::Shortest;
        let shortest = self.route(request)?;
        let same_road_path = fastest.origin_snap.coordinate == shortest.origin_snap.coordinate
            && fastest.destination_snap.coordinate == shortest.destination_snap.coordinate
            && fastest.segments.len() == shortest.segments.len()
            && fastest
                .segments
                .iter()
                .zip(&shortest.segments)
                .all(|(a, b)| {
                    a.edge_id == b.edge_id
                        && a.from_fraction == b.from_fraction
                        && a.to_fraction == b.to_fraction
                });
        Ok(RouteComparison {
            fastest,
            shortest,
            same_road_path,
        })
    }
    /// Bounded spur sampling: suppress individual internal physical road
    /// segments, search using the exact primary endpoints, then keep distinct
    /// paths with reasonable detours. Per candidate limits apply; at most 7
    /// extra searches. Not an exhaustive k-shortest algorithm.
    pub fn alternatives(
        &self,
        request: RouteRequest,
        limits: SearchLimits,
        max: usize,
    ) -> Result<RouteAlternatives, RouteError> {
        if !(1..=3).contains(&max) {
            return Err(RouteError::InvalidRequest("alternative count must be 1..3"));
        }
        let primary = self.route_with_limits(request, limits)?;
        let mut found = Vec::new();
        let mut attempted = 0;
        let mut exhausted = 0;
        let mut tried = std::collections::HashSet::new();
        if primary.segments.len() > 2 && primary.score.road_cost > 0 {
            for ratio in [0.50, 0.25, 0.75, 0.15, 0.85, 0.35, 0.65] {
                let i = ((primary.segments.len() - 1) as f64 * ratio).round() as usize;
                if i == 0 || i + 1 >= primary.segments.len() {
                    continue;
                }
                let e = self.edge(primary.segments[i].edge_id);
                if !tried.insert((e.osm_way, e.segment)) {
                    continue;
                }
                let mut blocked = vec![primary.segments[i].edge_id];
                for (id, out) in self.graph.outgoing(e.to).map_err(RouteError::Spatial)? {
                    if out.osm_way == e.osm_way && out.segment == e.segment && out.to == e.from {
                        blocked.push(id);
                    }
                }
                if blocked.contains(&primary.origin_snap.edge_id)
                    || blocked.contains(&primary.destination_snap.edge_id)
                {
                    continue;
                }
                attempted += 1;
                match self.route_internal(
                    request,
                    limits,
                    None,
                    Constraints {
                        origin: Some(Continuation {
                            snap: primary.origin_snap.clone(),
                            incoming: None,
                            path_state: 0,
                            already_entered: false,
                        }),
                        destination: Some(primary.destination_snap.clone()),
                        blocked: &blocked,
                    },
                ) {
                    Ok(route)
                        if route.score.road_cost
                            <= primary.score.road_cost.saturating_mul(3) / 2
                            && overlap(&primary, &route) <= 0.80 =>
                    {
                        found.push(route)
                    }
                    Ok(_) | Err(RouteError::NoRoute) | Err(RouteError::NoSnap(_)) => {}
                    Err(RouteError::SearchBudget) | Err(RouteError::OutputBudget) => exhausted += 1,
                    Err(e) => return Err(e),
                }
            }
        }
        found.sort_by(|a, b| {
            a.score
                .total
                .cmp(&b.score.total)
                .then(a.distance_m.total_cmp(&b.distance_m))
        });
        let mut alternatives = Vec::new();
        for route in found {
            if alternatives
                .iter()
                .all(|other| overlap(other, &route) <= 0.80)
            {
                alternatives.push(route);
                if alternatives.len() == max {
                    break;
                }
            }
        }
        Ok(RouteAlternatives {
            primary,
            alternatives,
            candidates_attempted: attempted,
            search_budget_exhaustions: exhausted,
        })
    }
    pub fn route_with_limits(
        &self,
        request: RouteRequest,
        limits: SearchLimits,
    ) -> Result<Route, RouteError> {
        self.route_internal(request, limits, None, Constraints::default())
    }
    pub fn speed_overlay(
        &self,
        graph_sha256: &str,
        speeds: BTreeMap<u32, f64>,
    ) -> Result<SpeedOverlay, RouteError> {
        if graph_sha256 != self.graph_sha256 {
            return Err(RouteError::InvalidRequest("speed overlay graph mismatch"));
        }
        for (&id, &speed) in &speeds {
            if !speed.is_finite()
                || speed < 1.0
                || self
                    .graph
                    .edge(id)
                    .is_none_or(|e| speed > e.baseline_speed_kmh)
            {
                return Err(RouteError::InvalidRequest("invalid effective edge speed"));
            }
        }
        Ok(SpeedOverlay {
            graph_sha256: graph_sha256.to_owned(),
            speeds,
        })
    }
    pub fn route_with_overlay(
        &self,
        request: RouteRequest,
        limits: SearchLimits,
        overlay: &SpeedOverlay,
    ) -> Result<Route, RouteError> {
        self.route_internal(request, limits, Some(overlay), Constraints::default())
    }
    /// Stop at the first leg's actual directed road point; resume from that
    /// exact snap rather than silently jumping to another road or carriageway.
    /// The legs are not a jointly optimized via-waypoint search.
    pub fn route_pair(
        &self,
        first: RouteRequest,
        second: RouteRequest,
        limits: SearchLimits,
        overlay: Option<&SpeedOverlay>,
    ) -> Result<(Route, Route), RouteError> {
        if first.destination != second.origin {
            return Err(RouteError::InvalidRequest(
                "ride legs require the same requested pickup point",
            ));
        }
        let a = self.route_internal(first, limits, overlay, Constraints::default())?;
        let incoming = if self.endpoint(&a.destination_snap).is_some() {
            a.segments
                .last()
                .filter(|s| s.to_fraction == 1.0)
                .map(|s| s.edge_id)
        } else {
            None
        };
        let mut path_state = 0;
        for s in &a.segments {
            path_state = self
                .graph
                .advance_restrictions(path_state, s.edge_id)
                .ok_or(RouteError::Invariant("invalid first leg via-way context"))?;
        }
        let already_entered = self.endpoint(&a.destination_snap).is_none()
            && a.segments
                .last()
                .is_some_and(|s| s.edge_id == a.destination_snap.edge_id);
        let b = self.route_internal(
            second,
            limits,
            overlay,
            Constraints {
                origin: Some(Continuation {
                    snap: a.destination_snap.clone(),
                    incoming,
                    path_state,
                    already_entered,
                }),
                ..Constraints::default()
            },
        )?;
        Ok((a, b))
    }
    fn route_internal(
        &self,
        request: RouteRequest,
        limits: SearchLimits,
        overlay: Option<&SpeedOverlay>,
        constraints: Constraints<'_>,
    ) -> Result<Route, RouteError> {
        validate_request(&self.graph, request, limits)?;
        if overlay.is_some_and(|o| o.graph_sha256 != self.graph_sha256) {
            return Err(RouteError::InvalidRequest("speed overlay graph mismatch"));
        }
        let initial_incoming = constraints.origin.as_ref().and_then(|c| c.incoming);
        let initial_path_state = constraints.origin.as_ref().map_or(0, |c| c.path_state);
        let initial_entered = constraints
            .origin
            .as_ref()
            .is_some_and(|c| c.already_entered);
        let origins = if let Some(Continuation { snap, .. }) = constraints.origin {
            if snap.distance_m > request.options.snap_radius_m
                || !self.allowed(None, snap.edge_id, request.options)
            {
                return Err(RouteError::NoSnap("pickup continuation"));
            }
            vec![snap]
        } else {
            self.snaps(request.origin, request.options, "origin")?
        };
        let destinations = if let Some(snap) = constraints.destination {
            if snap.distance_m > request.options.snap_radius_m
                || !self.allowed(None, snap.edge_id, request.options)
            {
                return Err(RouteError::NoSnap("fixed destination"));
            }
            vec![snap]
        } else {
            self.snaps(request.destination, request.options, "destination")?
        };
        let index = DestinationIndex::new(self, destinations.into_iter().map(|s| (0, s)));
        let mut search = Search::new(self, request, origins, &index);
        search.overlay = overlay;
        search.initial_incoming = initial_incoming;
        search.initial_path_state = initial_path_state;
        search.initial_entered = initial_entered;
        search.blocked = constraints.blocked;
        search.run(limits)
    }
    pub fn contains(&self, point: Coordinate) -> bool {
        self.graph.contains(point)
    }
    pub fn static_cost_model(&self) -> &'static str {
        if self.graph.region().is_legacy() {
            COST_MODEL
        } else if self.graph.region().motorcar() {
            "regional-motorcar-static-v2"
        } else {
            "regional-taxi-static-v2"
        }
    }
    pub fn uses_graph(&self, graph: &RoadGraph) -> bool {
        std::ptr::eq(&*self.graph, graph)
    }
    pub fn graph_sha256(&self) -> &str {
        &self.graph_sha256
    }
    fn edge(&self, id: u32) -> &Edge {
        &self.graph.artifact().edges[id as usize]
    }
    fn node(&self, id: u32) -> Coordinate {
        self.graph.artifact().nodes[id as usize].coordinate
    }
    fn endpoint(&self, snap: &Snap) -> Option<u32> {
        let e = self.edge(snap.edge_id);
        if snap.fraction == 0.0 {
            Some(e.from)
        } else if snap.fraction == 1.0 {
            Some(e.to)
        } else {
            None
        }
    }
    fn canonicalize(&self, query: Coordinate, s: &mut Snap) {
        let e = self.edge(s.edge_id);
        if s.fraction <= END_EPSILON {
            s.fraction = 0.0;
            s.coordinate = self.node(e.from);
        } else if s.fraction >= 1.0 - END_EPSILON {
            s.fraction = 1.0;
            s.coordinate = self.node(e.to);
        }
        s.distance_m = query.distance_m(s.coordinate);
    }
    fn snaps(
        &self,
        query: Coordinate,
        options: RouteOptions,
        endpoint: &'static str,
    ) -> Result<Vec<Snap>, RouteError> {
        let mut candidates = self
            .graph
            .snap(query, options.snap_radius_m, SPATIAL_LIMIT)
            .map_err(RouteError::Spatial)?;
        candidates.retain(|s| !options.avoid_tolls || !self.edge(s.edge_id).toll);
        // Canonicalize near-exact endpoints, so a query at a node may begin or
        // end without falsely requiring an incoming/outgoing turn.
        for snap in &mut candidates {
            self.canonicalize(query, snap);
        }
        candidates.retain(|s| s.distance_m <= options.snap_radius_m);
        candidates.sort_by(|a, b| {
            a.distance_m
                .total_cmp(&b.distance_m)
                .then(a.edge_id.cmp(&b.edge_id))
        });
        // Several edges incident at the same exact node describe the same endpoint state.
        let mut nodes = std::collections::HashSet::new();
        candidates.retain(|s| self.endpoint(s).is_none_or(|n| nodes.insert(n)));
        if let (Some(slack), Some(nearest)) = (options.snap_slack_m, candidates.first()) {
            let limit = nearest.distance_m + slack;
            candidates.retain(|s| s.distance_m <= limit);
        }
        candidates.truncate(options.snap_candidates);
        if candidates.is_empty() {
            return Err(RouteError::NoSnap(endpoint));
        }
        Ok(candidates)
    }
    fn full_piece(&self, edge: u32) -> Piece {
        let e = self.edge(edge);
        Piece {
            edge,
            from_fraction: 0.0,
            to_fraction: 1.0,
            from: self.node(e.from),
            to: self.node(e.to),
            metrics: self.full[edge as usize],
        }
    }
    fn suffix(&self, snap: &Snap) -> Piece {
        let e = self.edge(snap.edge_id);
        let to = self.node(e.to);
        Piece {
            edge: snap.edge_id,
            from_fraction: snap.fraction,
            to_fraction: 1.0,
            from: snap.coordinate,
            to,
            metrics: Metrics::new(snap.coordinate, to, e.baseline_speed_kmh),
        }
    }
    fn prefix(&self, snap: &Snap) -> Piece {
        let e = self.edge(snap.edge_id);
        let from = self.node(e.from);
        Piece {
            edge: snap.edge_id,
            from_fraction: 0.0,
            to_fraction: snap.fraction,
            from,
            to: snap.coordinate,
            metrics: Metrics::new(from, snap.coordinate, e.baseline_speed_kmh),
        }
    }
    fn direct(&self, from: &Snap, to: &Snap) -> Piece {
        Piece {
            edge: from.edge_id,
            from_fraction: from.fraction,
            to_fraction: to.fraction,
            from: from.coordinate,
            to: to.coordinate,
            metrics: Metrics::new(
                from.coordinate,
                to.coordinate,
                self.edge(from.edge_id).baseline_speed_kmh,
            ),
        }
    }
    fn is_reversal(&self, incoming: u32, outgoing: u32) -> bool {
        is_reversal(self.edge(incoming), self.edge(outgoing))
    }
    fn allowed(&self, incoming: Option<u32>, outgoing: u32, options: RouteOptions) -> bool {
        let out = self.edge(outgoing);
        if options.avoid_tolls && out.toll {
            return false;
        }
        if let Some(id) = incoming {
            if !self.graph.turn_allowed(id, outgoing) {
                return false;
            }
            // Exact reverse of the same physical OSM segment, not a switch to
            // another parallel road or a mapped legal turnaround loop.
            if !options.allow_immediate_u_turns && self.is_reversal(id, outgoing) {
                return false;
            }
        }
        true
    }
}
fn is_reversal(i: &Edge, out: &Edge) -> bool {
    i.osm_way == out.osm_way && i.segment == out.segment && i.from == out.to && i.to == out.from
}

impl Router<'static> {
    pub fn from_shared(graph: Arc<RoadGraph>) -> Result<Self, RouteError> {
        Self::from_graph(GraphRef::Shared(graph))
    }
}
/// Shared indexed terminal candidates. Each destination has an independent goal,
/// so settling one endpoint never terminates another destination's search.
struct DestinationIndex {
    snaps: Vec<Snap>,
    targets: Vec<usize>,
    dest_nodes: HashMap<u32, Vec<usize>>,
    dest_from_nodes: HashMap<u32, Vec<usize>>,
    dest_edges: HashMap<u32, Vec<usize>>,
}
impl DestinationIndex {
    fn new(router: &Router<'_>, candidates: impl IntoIterator<Item = (usize, Snap)>) -> Self {
        let mut index = Self {
            snaps: Vec::new(),
            targets: Vec::new(),
            dest_nodes: HashMap::new(),
            dest_from_nodes: HashMap::new(),
            dest_edges: HashMap::new(),
        };
        for (target, snap) in candidates {
            let i = index.snaps.len();
            index.dest_edges.entry(snap.edge_id).or_default().push(i);
            if let Some(node) = router.endpoint(&snap) {
                index.dest_nodes.entry(node).or_default().push(i);
            } else {
                index
                    .dest_from_nodes
                    .entry(router.edge(snap.edge_id).from)
                    .or_default()
                    .push(i);
            }
            index.snaps.push(snap);
            index.targets.push(target);
        }
        index
    }
}
#[derive(Clone)]
struct Search<'r, 'g> {
    router: &'r Router<'g>,
    request: RouteRequest,
    origins: Vec<Snap>,
    index: &'r DestinationIndex,
    overlay: Option<&'r SpeedOverlay>,
    initial_incoming: Option<u32>,
    initial_path_state: u32,
    initial_entered: bool,
    blocked: &'r [u32],
    reversals: Option<&'r BTreeSet<(u32, u32)>>,
}
impl<'r, 'g> Search<'r, 'g> {
    fn new(
        router: &'r Router<'g>,
        request: RouteRequest,
        origins: Vec<Snap>,
        index: &'r DestinationIndex,
    ) -> Self {
        Self {
            router,
            request,
            origins,
            index,
            overlay: None,
            initial_incoming: None,
            initial_path_state: 0,
            initial_entered: false,
            blocked: &[],
            reversals: None,
        }
    }
    fn run(&self, limits: SearchLimits) -> Result<Route, RouteError> {
        let mut budget = Budget::new(limits, self.origins.len(), self.index.snaps.len());
        let (path, score) = self.find_path(&mut budget)?;
        let route = self.reconstruct(&path, budget.stats, limits.max_segments)?;
        if route.score.total != score {
            return Err(RouteError::Invariant("route cost mismatch"));
        }
        Ok(route)
    }
    fn find_path(&self, budget: &mut Budget) -> Result<(Vec<State>, u64), RouteError> {
        let mut node_heuristics = HashMap::new();
        let found = astar(
            &State::Start,
            |state| self.successors(*state, budget),
            |state| match *state {
                State::After(edge, _) => *node_heuristics
                    .entry(self.router.edge(edge).to)
                    .or_insert_with(|| self.heuristic(*state)),
                _ => self.heuristic(*state),
            },
            |state| *state == State::Goal(0),
        );
        // A* may drain previously queued states after the callback stops generating
        // successors. Never accept a path obtained after any budget was exhausted.
        if let Some(err) = budget.failure.take() {
            return Err(err);
        }
        found.ok_or(RouteError::NoRoute)
    }
    fn allowed(&self, incoming: Option<u32>, outgoing: u32) -> bool {
        let mut options = self.options();
        if let (Some(permits), Some(id)) = (self.reversals, incoming) {
            options.allow_immediate_u_turns = permits.contains(&(id, outgoing));
        }
        self.router.allowed(incoming, outgoing, options)
    }
    /// Only examine endpoint candidates physically reachable from this state.
    fn destination_indices(&self, state: State) -> (&[usize], &[usize]) {
        if let Some((node, _)) = self.at_node(state) {
            return (
                self.index
                    .dest_nodes
                    .get(&node)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]),
                self.index
                    .dest_from_nodes
                    .get(&node)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]),
            );
        }
        if let State::Begin(i) = state {
            return (
                self.index
                    .dest_edges
                    .get(&self.origins[i].edge_id)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]),
                &[],
            );
        }
        (&[], &[])
    }
    fn options(&self) -> RouteOptions {
        self.request.options
    }
    fn objective(&self) -> Objective {
        self.options().objective
    }
    fn speed(&self, p: Piece) -> f64 {
        self.overlay
            .and_then(|o| o.speed(p.edge))
            .unwrap_or_else(|| self.router.edge(p.edge).baseline_speed_kmh)
    }
    fn estimated_time(&self, p: Piece) -> f64 {
        if self.overlay.and_then(|o| o.speed(p.edge)).is_some() {
            p.metrics.distance_m * 3.6 / self.speed(p)
        } else {
            p.metrics.time_s
        }
    }
    fn cost(&self, p: Piece) -> u64 {
        match self.objective() {
            Objective::Shortest => p.metrics.cost(Objective::Shortest),
            Objective::Fastest => (self.estimated_time(p) * 1000.0).ceil() as u64,
        }
    }
    fn penalty(&self, s: &Snap) -> u64 {
        // Penalize moving the requested point to a different road, not an
        // asserted off-road driving/walking leg. Expose separately in score.
        snap_penalty(self.objective(), s.distance_m)
    }
    fn at_node(&self, state: State) -> Option<(u32, Option<u32>)> {
        match state {
            State::Begin(i) => self
                .router
                .endpoint(&self.origins[i])
                .map(|n| (n, self.initial_incoming)),
            State::After(e, _) => Some((self.router.edge(e).to, Some(e))),
            _ => None,
        }
    }
    fn advance(&self, state: State, edge: u32) -> Option<u32> {
        if self.blocked.contains(&edge) {
            return None;
        }
        let context = match state {
            State::Begin(i) => {
                // A waypoint inside a directed edge continues the edge already
                // entered by the first leg, without replaying its symbol twice.
                if self.initial_entered
                    && self.router.endpoint(&self.origins[i]).is_none()
                    && self.origins[i].edge_id == edge
                {
                    return Some(self.initial_path_state);
                }
                self.initial_path_state
            }
            State::After(_, history) => history,
            _ => return None,
        };
        self.router.graph.advance_restrictions(context, edge)
    }
    fn finish(&self, state: State, dest: &Snap) -> Option<Finish> {
        if let Some((node, incoming)) = self.at_node(state) {
            if self.router.endpoint(dest) == Some(node) {
                return Some(Finish::Here);
            }
            if self.router.endpoint(dest).is_none()
                && self.router.edge(dest.edge_id).from == node
                && self.allowed(incoming, dest.edge_id)
                && self.advance(state, dest.edge_id).is_some()
            {
                return Some(Finish::Traverse(self.router.prefix(dest)));
            }
            return None;
        }
        if let State::Begin(i) = state {
            let origin = &self.origins[i];
            if origin.edge_id == dest.edge_id
                && origin.fraction <= dest.fraction
                && self.advance(state, dest.edge_id).is_some()
            {
                return Some(Finish::Traverse(self.router.direct(origin, dest)));
            }
        }
        None
    }
    fn successors(&self, state: State, budget: &mut Budget) -> Vec<(State, u64)> {
        if !budget.expand() {
            return Vec::new();
        }
        let mut next = Vec::new();
        match state {
            State::Start => {
                for (i, s) in self.origins.iter().enumerate() {
                    if !budget.examine() {
                        return Vec::new();
                    }
                    next.push((State::Begin(i), self.penalty(s)));
                }
            }
            State::Finish(i) => {
                if budget.examine() {
                    next.push((
                        State::Goal(self.index.targets[i]),
                        self.penalty(&self.index.snaps[i]),
                    ));
                }
            }
            State::Goal(_) => {}
            State::Begin(_) | State::After(_, _) => {
                let (first, second) = self.destination_indices(state);
                for &i in first.iter().chain(second) {
                    if !budget.examine() {
                        return Vec::new();
                    }
                    if let Some(finish) = self.finish(state, &self.index.snaps[i]) {
                        next.push((
                            State::Finish(i),
                            match finish {
                                Finish::Here => 0,
                                Finish::Traverse(p) => self.cost(p),
                            },
                        ));
                    }
                }
                if let Some((node, incoming)) = self.at_node(state) {
                    let Ok(outgoing) = self.router.graph.outgoing(node) else {
                        budget.failure = Some(RouteError::Invariant("invalid graph node"));
                        return Vec::new();
                    };
                    for (id, _) in outgoing {
                        if !budget.examine() {
                            return Vec::new();
                        }
                        if self.allowed(incoming, id) {
                            if let Some(history) = self.advance(state, id) {
                                next.push((
                                    State::After(id, history),
                                    self.cost(self.router.full_piece(id)),
                                ));
                            }
                        }
                    }
                } else if let State::Begin(i) = state {
                    if !budget.examine() {
                        return Vec::new();
                    }
                    let snap = &self.origins[i];
                    let piece = self.router.suffix(snap);
                    if let Some(history) = self.advance(state, snap.edge_id) {
                        next.push((State::After(snap.edge_id, history), self.cost(piece)));
                    }
                }
            }
        }
        next
    }
    fn heuristic(&self, state: State) -> u64 {
        let p = match state {
            State::Begin(i) => self.origins[i].coordinate,
            State::After(e, _) => self.router.node(self.router.edge(e).to),
            _ => return 0,
        };
        // Triangle inequality: any retained destination is at most radius from
        // the requested destination. Subtract radius + numerical margin.
        // No snap penalties or turn costs are assumed in the lower bound.
        let m =
            (p.distance_m(self.request.destination) - self.options().snap_radius_m - 0.01).max(0.0);
        match self.objective() {
            Objective::Shortest => (m * 1000.0).floor() as u64,
            Objective::Fastest => (m * 3600.0 / self.router.max_speed_kmh).floor() as u64,
        }
    }
    /// Identical road traversal accounting for A* and one-to-many searches.
    fn transition_piece(&self, from: State, to: State) -> Result<Option<Piece>, RouteError> {
        Ok(match (from, to) {
            (State::Start, State::Begin(_)) | (State::Finish(_), State::Goal(_)) => None,
            (State::Begin(i), State::After(edge, _)) => {
                if self.router.endpoint(&self.origins[i]).is_some() {
                    Some(self.router.full_piece(edge))
                } else {
                    Some(self.router.suffix(&self.origins[i]))
                }
            }
            (State::After(_, _), State::After(edge, _)) => Some(self.router.full_piece(edge)),
            (state @ (State::Begin(_) | State::After(_, _)), State::Finish(i)) => {
                match self.finish(state, &self.index.snaps[i]) {
                    Some(Finish::Here) => None,
                    Some(Finish::Traverse(p)) => Some(p),
                    None => return Err(RouteError::Invariant("unreachable finish")),
                }
            }
            _ => return Err(RouteError::Invariant("invalid path transition")),
        })
    }
    /// Recheck the same path and accumulate identical metrics for full
    /// routes and matrix cells. Only the full route allocates geometry,
    /// localized street names and public segment records.
    fn walk_path<'a>(
        &'a self,
        path: &[State],
        limit: usize,
        mut visit: impl FnMut(Piece),
    ) -> Result<(&'a Snap, &'a Snap, fleet::FleetLeg), RouteError> {
        let [State::Start, State::Begin(origin_index), .., State::Finish(destination_index), State::Goal(0)] =
            path
        else {
            return Err(RouteError::Invariant("invalid A* state path"));
        };
        let origin = &self.origins[*origin_index];
        let destination = &self.index.snaps[*destination_index];
        let mut leg = fleet::FleetLeg::default();
        let mut last = origin.coordinate;
        let mut previous = None;
        let mut history = self.initial_path_state;
        for pair in path.windows(2) {
            let Some(p) = self.transition_piece(pair[0], pair[1])? else {
                continue;
            };
            if last != p.from {
                return Err(RouteError::Invariant("discontinuous route geometry"));
            }
            leg.road_cost += self.cost(p);
            leg.distance_m += p.metrics.distance_m;
            leg.baseline_duration_s += p.metrics.time_s;
            leg.estimated_duration_s += self.estimated_time(p);
            if p.from == p.to {
                continue;
            }
            if leg.segment_count >= limit {
                return Err(RouteError::OutputBudget);
            }
            if previous.is_some() && !self.allowed(previous, p.edge) {
                return Err(RouteError::Invariant(
                    "forbidden turn in reconstructed path",
                ));
            }
            if !(previous.is_none() && self.initial_entered && origin.edge_id == p.edge) {
                history = self
                    .router
                    .graph
                    .advance_restrictions(history, p.edge)
                    .ok_or(RouteError::Invariant(
                        "via-way restriction in reconstructed path",
                    ))?;
            }
            previous = Some(p.edge);
            last = p.to;
            leg.segment_count += 1;
            leg.uses_toll_road |= self.router.edge(p.edge).toll;
            leg.observed_segments +=
                usize::from(self.overlay.and_then(|o| o.speed(p.edge)).is_some());
            visit(p);
        }
        if last != destination.coordinate {
            return Err(RouteError::Invariant("route endpoint mismatch"));
        }
        Ok((origin, destination, leg))
    }
    fn reconstruct(
        &self,
        path: &[State],
        stats: SearchStats,
        limit: usize,
    ) -> Result<Route, RouteError> {
        let mut segments = Vec::new();
        let mut geometry = Vec::new();
        let (origin, destination, leg) = self.walk_path(path, limit, |p| {
            if geometry.is_empty() {
                geometry.push(p.from);
            }
            geometry.push(p.to);
            let e = self.router.edge(p.edge);
            segments.push(RouteSegment {
                edge_id: p.edge,
                osm_way: e.osm_way,
                osm_segment: e.segment,
                direction: e.direction,
                from_fraction: p.from_fraction,
                to_fraction: p.to_fraction,
                from: p.from,
                to: p.to,
                distance_m: p.metrics.distance_m,
                baseline_duration_s: p.metrics.time_s,
                estimated_duration_s: self.estimated_time(p),
                effective_speed_kmh: self.speed(p),
                baseline_speed_kmh: e.baseline_speed_kmh,
                posted_speed_kmh: e.posted_speed_kmh,
                class: e.class,
                name: e.name.clone(),
                name_ar: e.name_ar.clone(),
                name_en: e.name_en.clone(),
                road_ref: e.road_ref.clone(),
                toll: e.toll,
                bridge: e.bridge,
                tunnel: e.tunnel,
                roundabout: e.roundabout,
            });
        })?;
        if geometry.is_empty() {
            geometry.push(origin.coordinate);
        }
        let snap_penalty = self.penalty(origin) + self.penalty(destination);
        let road_cost = leg.road_cost;
        let a = self.router.graph.artifact();
        Ok(Route {
            schema_version: ROUTE_SCHEMA,
            cost_model: if self.overlay.is_some() {
                if self.router.graph.region().is_legacy() {
                    OVERLAY_COST_MODEL
                } else if self.router.graph.region().motorcar() {
                    "regional-motorcar-speed-overlay-v2"
                } else {
                    "regional-taxi-speed-overlay-v2"
                }
            } else {
                self.router.static_cost_model()
            },
            graph_profile: a.profile.clone(),
            graph_sha256: self.router.graph_sha256.clone(),
            source: a.source.clone(),
            objective: self.objective(),
            requested_origin: self.request.origin,
            requested_destination: self.request.destination,
            origin_snap: origin.clone(),
            destination_snap: destination.clone(),
            geometry,
            segments_without_posted_speed: segments
                .iter()
                .filter(|s| s.posted_speed_kmh.is_none())
                .count(),
            uses_toll_road: leg.uses_toll_road,
            segments,
            distance_m: leg.distance_m,
            baseline_duration_s: leg.baseline_duration_s,
            estimated_duration_s: leg.estimated_duration_s,
            score: RouteScore {
                unit: match self.objective() {
                    Objective::Shortest => ScoreUnit::Millimetres,
                    Objective::Fastest => ScoreUnit::Milliseconds,
                },
                snap_penalty,
                road_cost,
                total: road_cost + snap_penalty,
            },
            search: stats,
        })
    }
}
fn snap_penalty(objective: Objective, distance_m: f64) -> u64 {
    match objective {
        Objective::Shortest => (4.0 * distance_m * 1000.0).ceil() as u64,
        Objective::Fastest => (distance_m * 3600.0 / 5.0).ceil() as u64,
    }
}

fn overlap(a: &Route, b: &Route) -> f64 {
    let lengths = |r: &Route| {
        let mut map = HashMap::<(i64, u32), f64>::new();
        for s in &r.segments {
            *map.entry((s.osm_way, s.osm_segment)).or_default() += s.distance_m;
        }
        map
    };
    let x = lengths(a);
    let y = lengths(b);
    let common = x
        .iter()
        .map(|(k, d)| d.min(*y.get(k).unwrap_or(&0.0)))
        .sum::<f64>();
    let denom = a.distance_m.min(b.distance_m);
    if denom <= 0.0 {
        1.0
    } else {
        (common / denom).clamp(0.0, 1.0)
    }
}
fn validate_request(
    graph: &RoadGraph,
    request: RouteRequest,
    limits: SearchLimits,
) -> Result<(), RouteError> {
    for p in [request.origin, request.destination] {
        if !graph.contains(p) {
            return Err(RouteError::InvalidRequest(
                "coordinate outside pinned region coverage",
            ));
        }
    }
    let o = request.options;
    if !o.snap_radius_m.is_finite() || o.snap_radius_m <= 0.0 || o.snap_radius_m > MAX_RADIUS_M {
        return Err(RouteError::InvalidRequest(
            "snap radius must be in (0, 500] metres",
        ));
    }
    if o.snap_slack_m
        .is_some_and(|s| !s.is_finite() || !(0.0..=MAX_RADIUS_M).contains(&s))
    {
        return Err(RouteError::InvalidRequest(
            "snap slack must be in 0..500 metres",
        ));
    }
    if !(1..=32).contains(&o.snap_candidates) {
        return Err(RouteError::InvalidRequest("snap candidates must be 1..32"));
    }
    if !(1..=1_000_000).contains(&limits.max_expanded)
        || !(1..=10_000_000).contains(&limits.max_examined)
        || !(1..=100_000).contains(&limits.max_segments)
    {
        return Err(RouteError::InvalidRequest("operator budget out of range"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use pathfinding::prelude::dijkstra;
    use spector_map_data::Catalog;
    use spector_road_graph::{build, model::BuildLimits};
    use std::path::PathBuf;

    #[test]
    fn astar_cost_matches_dijkstra_for_every_fixture_node_pair() -> anyhow::Result<()> {
        let temp = tempfile::tempdir()?;
        let catalog = Catalog::new(temp.path().join("maps"));
        let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../maps/examples/road-graph/manifest.json");
        catalog.sync(&manifest, true)?;
        let graph = RoadGraph::new(build(
            &catalog.open("saudi-synthetic", Some("v1"))?,
            "osm",
            BuildLimits::default(),
        )?)?;
        let router = Router::new(&graph)?;
        let mut pairs = 0;
        for a in &graph.artifact().nodes {
            for b in &graph.artifact().nodes {
                for objective in [Objective::Fastest, Objective::Shortest] {
                    let request = RouteRequest {
                        origin: a.coordinate,
                        destination: b.coordinate,
                        options: RouteOptions {
                            objective,
                            snap_radius_m: 1.0,
                            ..RouteOptions::default()
                        },
                    };
                    let origins = router.snaps(request.origin, request.options, "origin")?;
                    let destinations =
                        router.snaps(request.destination, request.options, "destination")?;
                    let index =
                        DestinationIndex::new(&router, destinations.into_iter().map(|s| (0, s)));
                    let search = Search::new(&router, request, origins, &index);
                    let mut budget = Budget::new(
                        SearchLimits::default(),
                        search.origins.len(),
                        search.index.snaps.len(),
                    );
                    let expected = dijkstra(
                        &State::Start,
                        |s| search.successors(*s, &mut budget),
                        |s| *s == State::Goal(0),
                    )
                    .map(|(_, cost)| cost);
                    assert!(budget.failure.is_none());
                    match (router.route(request), expected) {
                        (Ok(route), Some(cost)) => assert_eq!(
                            route.score.total, cost,
                            "{}→{} {objective:?}",
                            a.osm_id, b.osm_id
                        ),
                        (Err(RouteError::NoRoute), None) => {}
                        (actual, reference) => {
                            panic!("A* and Dijkstra disagree: {actual:?} vs {reference:?}")
                        }
                    }
                    pairs += 1;
                }
            }
        }
        assert_eq!(pairs, 968);
        Ok(())
    }
    #[test]
    fn overlay_astar_matches_existing_dijkstra_reference() -> anyhow::Result<()> {
        let temp = tempfile::tempdir()?;
        let catalog = Catalog::new(temp.path().join("maps"));
        let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../maps/examples/road-graph/manifest.json");
        catalog.sync(&manifest, true)?;
        let graph = RoadGraph::new(build(
            &catalog.open("saudi-synthetic", Some("v1"))?,
            "osm",
            BuildLimits::default(),
        )?)?;
        let router = Router::new(&graph)?;
        let speeds = graph
            .artifact()
            .edges
            .iter()
            .enumerate()
            .filter(|(i, _)| i % 3 == 0)
            .map(|(i, e)| (i as u32, (e.baseline_speed_kmh / 5.).max(1.)))
            .collect();
        let overlay = router.speed_overlay(router.graph_sha256(), speeds)?;
        for a in &graph.artifact().nodes {
            for b in &graph.artifact().nodes {
                let request = RouteRequest {
                    origin: a.coordinate,
                    destination: b.coordinate,
                    options: RouteOptions {
                        snap_radius_m: 1.,
                        ..RouteOptions::default()
                    },
                };
                let origins = router.snaps(request.origin, request.options, "origin")?;
                let destinations =
                    router.snaps(request.destination, request.options, "destination")?;
                let index =
                    DestinationIndex::new(&router, destinations.into_iter().map(|s| (0, s)));
                let mut search = Search::new(&router, request, origins, &index);
                search.overlay = Some(&overlay);
                let mut budget = Budget::new(
                    SearchLimits::default(),
                    search.origins.len(),
                    index.snaps.len(),
                );
                let expected = dijkstra(
                    &State::Start,
                    |s| search.successors(*s, &mut budget),
                    |s| *s == State::Goal(0),
                )
                .map(|(_, c)| c);
                assert!(budget.failure.is_none());
                match (
                    router.route_with_overlay(request, SearchLimits::default(), &overlay),
                    expected,
                ) {
                    (Ok(route), Some(cost)) => assert_eq!(route.score.total, cost),
                    (Err(RouteError::NoRoute), None) => {}
                    (actual, reference) => {
                        panic!("overlay A* and Dijkstra disagree: {actual:?} vs {reference:?}")
                    }
                }
            }
        }
        Ok(())
    }
}
