//! Prepared one-to-many search over the same directed edge states as A*.
use super::*;
use pathfinding::prelude::dijkstra_reach;
use serde::Serialize;
use std::cell::RefCell;

pub const MAX_TARGETS: usize = 128;
pub(super) const MAX_PIN_OFFSET_M: f64 = 1.0;
// Sub-millimetre differences can occur when projecting a pre-snapped point again.
pub(super) const MIN_APPROACH_M: f64 = 0.001;

/// A null road result is explicit, never represented as zero distance or time.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum TargetCell {
    Reachable { metrics: TargetMetrics },
    NoOriginSnap,
    NoDestinationSnap,
    Unreachable,
}
#[derive(Debug, Clone, Serialize)]
pub struct TargetMetrics {
    pub distance_m: f64,
    pub baseline_duration_s: f64,
    pub origin_snap: Snap,
    pub destination_snap: Snap,
    pub score: RouteScore,
    pub segment_count: usize,
    pub segments_without_posted_speed: usize,
    pub uses_toll_road: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct TargetRow {
    pub cells: Vec<TargetCell>,
    pub search: SearchStats,
    pub searched: bool,
}

/// Tied to one immutable router and policy. Reuse the destination spatial
/// lookup/index across rows; do not mix targets from different graph versions.
pub struct PreparedTargets<'r, 'g> {
    router: &'r Router<'g>,
    options: RouteOptions,
    index: DestinationIndex,
    available: Vec<bool>,
    anchor: Coordinate,
    directed: bool,
}
impl<'g> Router<'g> {
    pub fn prepare_targets(
        &self,
        destinations: &[Coordinate],
        options: RouteOptions,
    ) -> Result<PreparedTargets<'_, 'g>, RouteError> {
        self.prepare_impl(destinations, options, None)
    }

    /// One directed edge per destination, on this router's graph release. Pass
    /// an interior road coordinate, not the unsnapped passenger position.
    /// A missing, ineligible or endpoint snap yields NoDestinationSnap. Offsets
    /// are limited to one metre and any stricter radius/slack in the options.
    /// Edge selection precedes the user shortlist but remains subject to the
    /// graph's spatial cap. No candidate can substitute for the pinned edge.
    /// A coincident origin has no approach direction and yields Unreachable.
    pub fn prepare_directed_targets(
        &self,
        destinations: &[Coordinate],
        edges: &[u32],
        options: RouteOptions,
    ) -> Result<PreparedTargets<'_, 'g>, RouteError> {
        self.prepare_impl(destinations, options, Some(edges))
    }
    // Inspect all spatial hits before reducing them to the one requested
    // edge. Shared by route geometry and directed one-to-many metrics.
    pub(super) fn directed_snap(
        &self,
        point: DirectedPoint,
        mut options: RouteOptions,
        role: &'static str,
    ) -> Result<Snap, RouteError> {
        options.snap_candidates = SPATIAL_LIMIT;
        options.snap_radius_m = options.snap_radius_m.min(MAX_PIN_OFFSET_M);
        self.snaps(point.coordinate, options, role)?
            .into_iter()
            .find(|s| s.edge_id == point.edge_id && self.endpoint(s).is_none())
            .ok_or(RouteError::NoSnap(role))
    }

    fn prepare_impl(
        &self,
        destinations: &[Coordinate],
        options: RouteOptions,
        edges: Option<&[u32]>,
    ) -> Result<PreparedTargets<'_, 'g>, RouteError> {
        if destinations.is_empty() || destinations.len() > MAX_TARGETS {
            return Err(RouteError::InvalidRequest(
                "destinations must number 1..128",
            ));
        }
        if edges.is_some_and(|ids| {
            ids.len() != destinations.len() || ids.iter().any(|&id| self.graph.edge(id).is_none())
        }) {
            return Err(RouteError::InvalidRequest(
                "invalid directed destination pins",
            ));
        }
        for &point in destinations {
            validate_request(
                &self.graph,
                RouteRequest {
                    origin: point,
                    destination: point,
                    options,
                },
                SearchLimits::default(),
            )?;
        }
        let mut available = Vec::with_capacity(destinations.len());
        let mut candidates = Vec::new();
        for (i, &point) in destinations.iter().enumerate() {
            let found = match edges {
                None => self.snaps(point, options, "destination"),
                Some(ids) => self
                    .directed_snap(
                        DirectedPoint {
                            coordinate: point,
                            edge_id: ids[i],
                        },
                        options,
                        "destination",
                    )
                    .map(|s| vec![s]),
            };
            match found {
                Ok(snaps) => {
                    available.push(!snaps.is_empty());
                    candidates.extend(snaps.into_iter().map(|s| (i, s)));
                }
                Err(RouteError::NoSnap(_)) => available.push(false),
                Err(err) => return Err(err),
            }
        }
        Ok(PreparedTargets {
            router: self,
            options,
            index: DestinationIndex::new(self, candidates),
            available,
            anchor: destinations[0],
            directed: edges.is_some(),
        })
    }
}

/// Aggregate metrics along settled parents instead of rebuilding a geometry
/// and a complete path for every cell. Parent costs are final before a child
/// is emitted by pathfinding's Dijkstra iterator.
#[derive(Clone, Copy, Default)]
struct Accumulator {
    distance_m: f64,
    duration_s: f64,
    road_cost: u64,
    origin: Option<usize>,
    destination: Option<usize>,
    segment_count: usize,
    missing_speed: usize,
    toll: bool,
}
impl<'r, 'g> PreparedTargets<'r, 'g> {
    pub fn search(
        &self,
        origin: Coordinate,
        limits: SearchLimits,
    ) -> Result<TargetRow, RouteError> {
        self.search_inner(origin, limits, false)
    }

    /// Spatial queries may include independent road islands in one row.
    /// Leave the unpruned Dijkstra search available for the routing audit.
    pub fn search_pruning_disconnected(
        &self,
        origin: Coordinate,
        limits: SearchLimits,
    ) -> Result<TargetRow, RouteError> {
        self.search_inner(origin, limits, true)
    }

    fn search_inner(
        &self,
        origin: Coordinate,
        limits: SearchLimits,
        prune_disconnected: bool,
    ) -> Result<TargetRow, RouteError> {
        let request = RouteRequest {
            origin,
            destination: self.anchor,
            options: self.options,
        };
        validate_request(&self.router.graph, request, limits)?;
        let origins = match self.router.snaps(origin, self.options, "origin") {
            Ok(snaps) => snaps,
            Err(RouteError::NoSnap(_)) => {
                return Ok(TargetRow {
                    cells: vec![TargetCell::NoOriginSnap; self.available.len()],
                    search: SearchStats {
                        destination_candidates: self.index.snaps.len(),
                        ..SearchStats::default()
                    },
                    searched: false,
                })
            }
            Err(err) => return Err(err),
        };
        let mut cells: Vec<_> = self
            .available
            .iter()
            .map(|&yes| {
                if yes {
                    TargetCell::Unreachable
                } else {
                    TargetCell::NoDestinationSnap
                }
            })
            .collect();
        let mut remaining = if prune_disconnected {
            // A snap always belongs to the component of both endpoints of its
            // edge. Include *all* retained candidates after policy filtering.
            // A single common component still requires the directed search.
            let component = |snap: &Snap| {
                self.router
                    .graph
                    .weak_component(self.router.edge(snap.edge_id).from)
                    .ok_or(RouteError::Invariant("missing weak component"))
            };
            let origin_components = origins
                .iter()
                .map(component)
                .collect::<Result<std::collections::BTreeSet<_>, _>>()?;
            let mut possible = vec![false; self.available.len()];
            for (&target, snap) in self.index.targets.iter().zip(&self.index.snaps) {
                if origin_components.contains(&component(snap)?) {
                    possible[target] = true;
                }
            }
            possible.into_iter().filter(|&yes| yes).count()
        } else {
            self.available.iter().filter(|&&yes| yes).count()
        };
        let budget = RefCell::new(Budget::new(limits, origins.len(), self.index.snaps.len()));
        if remaining == 0 {
            return Ok(TargetRow {
                cells,
                search: budget.into_inner().stats,
                searched: false,
            });
        }
        let search = Search::new(self.router, request, origins, &self.index);
        let mut settled: HashMap<State, Accumulator> = HashMap::new();
        {
            let traversal = dijkstra_reach(&State::Start, |state| {
                search.successors(*state, &mut budget.borrow_mut())
            });
            for item in traversal {
                // Iterator expands before yielding. Abort immediately, even if a
                // queued goal was yielded during the failed expansion.
                if let Some(err) = budget.borrow_mut().failure.take() {
                    return Err(err);
                }
                let mut acc = if let Some(parent) = item.parent {
                    let mut acc = *settled
                        .get(&parent)
                        .ok_or(RouteError::Invariant("Dijkstra parent not settled"))?;
                    if let Some(piece) = search.transition_piece(parent, item.node)? {
                        acc.distance_m += piece.metrics.distance_m;
                        acc.duration_s += piece.metrics.time_s;
                        acc.road_cost += search.cost(piece);
                        if piece.from != piece.to {
                            acc.segment_count += 1;
                            let edge = self.router.edge(piece.edge);
                            acc.missing_speed += usize::from(edge.posted_speed_kmh.is_none());
                            acc.toll |= edge.toll;
                        }
                    }
                    acc
                } else {
                    if item.node != State::Start {
                        return Err(RouteError::Invariant("missing parent"));
                    }
                    Accumulator::default()
                };
                match item.node {
                    State::Begin(i) => acc.origin = Some(i),
                    State::Finish(i) => acc.destination = Some(i),
                    State::Goal(target) => {
                        let origin_snap = search.origins[acc
                            .origin
                            .ok_or(RouteError::Invariant("missing origin snap"))?]
                        .clone();
                        let di = acc
                            .destination
                            .ok_or(RouteError::Invariant("missing destination snap"))?;
                        if self.index.targets[di] != target {
                            return Err(RouteError::Invariant("target mismatch"));
                        }
                        let destination_snap = self.index.snaps[di].clone();
                        let snap_penalty =
                            search.penalty(&origin_snap) + search.penalty(&destination_snap);
                        if acc.road_cost + snap_penalty != item.total_cost {
                            return Err(RouteError::Invariant("matrix cost mismatch"));
                        }
                        if acc.segment_count > limits.max_segments {
                            return Err(RouteError::OutputBudget);
                        }
                        // At zero travel, the chosen snap alone cannot establish
                        // the direction of arrival. Do not invent a detour to do so.
                        if self.directed
                            && (acc.distance_m < MIN_APPROACH_M
                                || origin.distance_m(destination_snap.coordinate) < MIN_APPROACH_M
                                || origin_snap
                                    .coordinate
                                    .distance_m(destination_snap.coordinate)
                                    < MIN_APPROACH_M)
                        {
                            cells[target] = TargetCell::Unreachable;
                        } else {
                            cells[target] = TargetCell::Reachable {
                                metrics: TargetMetrics {
                                    distance_m: acc.distance_m,
                                    baseline_duration_s: acc.duration_s,
                                    origin_snap,
                                    destination_snap,
                                    score: RouteScore {
                                        unit: match self.options.objective {
                                            Objective::Shortest => ScoreUnit::Millimetres,
                                            Objective::Fastest => ScoreUnit::Milliseconds,
                                        },
                                        snap_penalty,
                                        road_cost: acc.road_cost,
                                        total: item.total_cost,
                                    },
                                    segment_count: acc.segment_count,
                                    segments_without_posted_speed: acc.missing_speed,
                                    uses_toll_road: acc.toll,
                                },
                            };
                        }
                        remaining -= 1;
                        if remaining == 0 {
                            break;
                        }
                    }
                    _ => {}
                }
                // Goals have no successors and do not need a parent aggregate.
                if !matches!(item.node, State::Goal(_)) {
                    settled.insert(item.node, acc);
                }
            }
        }
        Ok(TargetRow {
            cells,
            search: budget.into_inner().stats,
            searched: true,
        })
    }
}
