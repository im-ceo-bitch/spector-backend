//! Short, directed *observed* intervals. A shortest route cannot establish
//! which branch was taken. Retain every legal walk within the caller's
//! physical bound, including loops, or fail the entire comparison.
use super::*;

pub const MAX_CANDIDATES: usize = 8;
pub const MAX_DISTANCE_M: f64 = 500.;
pub const MAX_PAIRS: usize = 256;
pub const MAX_TRANSITIONS: usize = 8192;
pub const MAX_PATHS: usize = 128;
pub const MAX_EDGES: usize = 64;

#[derive(Clone, Debug)]
pub struct Candidate {
    pub point: DirectedPoint,
    pub distance_m: f64,
    pub bearing_deg: f64,
    graph_sha256: String,
    snap: Snap,
}

impl Candidate {
    /// Offset from the start of this directed segment, in [0, 1].
    pub fn fraction(&self) -> f64 {
        self.snap.fraction
    }

    /// Same canonical fractions as directed stops. A junction is not a
    /// verified directed origin for reuse by the ETA engine.
    pub fn is_interior(&self) -> bool {
        self.snap.fraction > 0. && self.snap.fraction < 1.
    }
}

/// IDs include both directed endpoint edges, even for a projection exactly
/// at a junction. Geometry excludes GPS offsets and consecutive duplicates.
#[derive(Clone, Debug)]
pub struct Path {
    pub edges: Vec<u32>,
    pub geometry: Vec<Coordinate>,
    pub distance_m: f64,
    /// Static speed model on the actual traversed portions, without GPS offsets.
    pub baseline_duration_s: f64,
}

/// One budget across all pairs of candidates in a tracking update.
/// Discard all results if any comparison fails.
#[derive(Default, Debug)]
pub struct TraceBudget {
    pub pairs: usize,
    pub transitions: usize,
    pub paths: usize,
}

impl Router<'_> {
    /// Distinguishes endings of one edge with different legal continuations.
    pub(crate) fn trace_state(&self, before: &[u32], edge: u32) -> Result<u32, RouteError> {
        self.entered_history(before, edge)
    }

    fn edge_bearing(&self, id: u32) -> f64 {
        let edge = self.edge(id);
        self.node(edge.from).bearing_deg(self.node(edge.to))
    }

    fn trace_candidate_valid(&self, c: &Candidate) -> bool {
        c.graph_sha256 == self.graph_sha256
            && c.point.edge_id == c.snap.edge_id
            && c.point.coordinate == c.snap.coordinate
            && c.distance_m == c.snap.distance_m
            && c.bearing_deg == self.edge_bearing(c.snap.edge_id)
    }

    /// Conservatively identify edges on which a lost incoming history could
    /// affect downstream turn legality. An invalid candidate is never clear.
    pub fn trace_needs_history(&self, candidate: &Candidate) -> bool {
        !self.trace_candidate_valid(candidate)
            || self.history_sensitive.contains(&candidate.snap.edge_id)
    }

    pub fn validate_trace_reversals(&self, pairs: &[(u32, u32)]) -> Result<(), RouteError> {
        self.reversal_set(pairs).map(|_| ())
    }

    /// Unlike coordinate routing, retain opposite directions even at a shared node.
    pub fn trace_candidates(
        &self,
        point: Coordinate,
        radius_m: f64,
    ) -> Result<Vec<Candidate>, RouteError> {
        let snaps = self
            .graph
            .snap(point, radius_m, MAX_CANDIDATES + 1)
            .map_err(RouteError::Spatial)?;
        if snaps.len() > MAX_CANDIDATES {
            return Err(RouteError::SearchBudget);
        }
        let mut candidates = Vec::with_capacity(snaps.len());
        for mut snap in snaps {
            self.canonicalize(point, &mut snap);
            if snap.distance_m > radius_m {
                continue;
            }
            candidates.push(Candidate {
                point: DirectedPoint {
                    coordinate: snap.coordinate,
                    edge_id: snap.edge_id,
                },
                distance_m: snap.distance_m,
                bearing_deg: self.edge_bearing(snap.edge_id),
                graph_sha256: self.graph_sha256.clone(),
                snap,
            });
        }
        Ok(candidates)
    }

    /// No toll preference is inferred retrospectively. Nodes must be
    /// connected, turn permissions apply even to zero-length endpoint pieces.
    pub fn trace_paths(
        &self,
        from: &Candidate,
        to: &Candidate,
        preceding_edges: &[u32],
        permitted_reversals: &[(u32, u32)],
        max_distance_m: f64,
        budget: &mut TraceBudget,
    ) -> Result<Vec<Path>, RouteError> {
        if budget.pairs >= MAX_PAIRS {
            return Err(RouteError::SearchBudget);
        }
        budget.pairs += 1;
        if !(0.0..=MAX_DISTANCE_M).contains(&max_distance_m) {
            return Err(RouteError::InvalidRequest("invalid trace distance"));
        }
        for c in [from, to] {
            if !self.trace_candidate_valid(c) {
                return Err(RouteError::InvalidRequest("trace candidate mismatch"));
            }
        }
        let (a, b) = (&from.snap, &to.snap);
        let permits = self.reversal_set(permitted_reversals)?;
        let history = self.entered_history(preceding_edges, a.edge_id)?;
        if !self.same_component(a, b) {
            return Ok(Vec::new());
        }
        let mut search = Walks {
            router: self,
            target: self.prefix(b),
            permits,
            limit: max_distance_m,
            budget,
            origin: a.coordinate,
            edges: vec![a.edge_id],
            paths: Vec::new(),
        };
        if a.edge_id == b.edge_id && a.fraction <= b.fraction {
            search.emit(self.direct(a, b).metrics.distance_m)?;
        }
        // Even after a hit, a longer path may have left and re-entered the
        // same edge between samples. Do not deduplicate by destination node.
        search.visit(a.edge_id, history, self.suffix(a).metrics.distance_m)?;
        Ok(search.paths)
    }
}

struct Walks<'r, 'g> {
    router: &'r Router<'g>,
    target: Piece,
    permits: BTreeSet<(u32, u32)>,
    limit: f64,
    budget: &'r mut TraceBudget,
    origin: Coordinate,
    edges: Vec<u32>,
    paths: Vec<Path>,
}

impl Walks<'_, '_> {
    fn emit(&mut self, distance_m: f64) -> Result<(), RouteError> {
        if distance_m > self.limit {
            return Ok(());
        }
        if self.budget.paths >= MAX_PATHS {
            return Err(RouteError::SearchBudget);
        }
        self.budget.paths += 1;
        let mut geometry = Vec::with_capacity(self.edges.len() + 1);
        geometry.push(self.origin);
        for &id in &self.edges[..self.edges.len() - 1] {
            geometry.push(self.router.node(self.router.edge(id).to));
        }
        geometry.push(self.target.to);
        let baseline_duration_s = self
            .edges
            .iter()
            .zip(geometry.windows(2))
            .map(|(&edge, ends)| {
                Metrics::new(ends[0], ends[1], self.router.edge(edge).baseline_speed_kmh).time_s
            })
            .sum();
        geometry.dedup();
        self.paths.push(Path {
            edges: self.edges.clone(),
            geometry,
            distance_m,
            baseline_duration_s,
        });
        Ok(())
    }

    /// DFS uses one bounded edge stack. Prune only with an admissible
    /// distance bound to the start of the last directed edge plus its prefix.
    fn visit(&mut self, incoming: u32, history: u32, distance_m: f64) -> Result<(), RouteError> {
        let r = self.router;
        let node = r.edge(incoming).to;
        if distance_m > self.limit
            || distance_m
                + r.node(node).distance_m(self.target.from)
                + self.target.metrics.distance_m
                > self.limit + 1e-6
        {
            return Ok(());
        }
        for (next, _) in r
            .graph
            .outgoing(node)
            .map_err(|_| RouteError::Invariant("missing trace node"))?
        {
            if self.budget.transitions >= MAX_TRANSITIONS {
                return Err(RouteError::SearchBudget);
            }
            self.budget.transitions += 1;
            let options = RouteOptions {
                allow_immediate_u_turns: self.permits.contains(&(incoming, next)),
                ..RouteOptions::default()
            };
            if !r.allowed(Some(incoming), next, options) {
                continue;
            }
            let Some(state) = r.graph.advance_restrictions(history, next) else {
                continue;
            };
            let full = distance_m + r.full[next as usize].distance_m;
            if next != self.target.edge && full > self.limit {
                continue;
            }
            if self.edges.len() >= MAX_EDGES {
                return Err(RouteError::OutputBudget);
            }
            self.edges.push(next);
            if next == self.target.edge {
                self.emit(distance_m + self.target.metrics.distance_m)?;
            }
            if full <= self.limit {
                self.visit(next, state, full)?;
            }
            self.edges.pop();
        }
        Ok(())
    }
}
