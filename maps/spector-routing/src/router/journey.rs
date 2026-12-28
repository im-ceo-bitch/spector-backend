//! Joint A* with a mandatory directed pickup. Reuse the same edge search,
//! restriction machine and route accounting as single-leg and matrix routes.
use super::*;
use fleet::{MAX_DRIVER_OFFSET_M, MAX_HISTORY, MAX_REVERSALS};
use matrix::{MAX_PIN_OFFSET_M, MIN_APPROACH_M};

/// Prepared once per order, never cached across traffic or policy revisions.
pub(super) struct Stops {
    request: RouteRequest,
    pickup: DestinationIndex,
    dropoff: DestinationIndex,
    permits: BTreeSet<(u32, u32)>,
    pub(super) impossible: bool,
    pub(super) share_trip: bool,
}

impl Stops {
    pub(super) fn pickup(&self) -> &Snap {
        &self.pickup.snaps[0]
    }
    pub(super) fn dropoff(&self) -> &Snap {
        &self.dropoff.snaps[0]
    }

    pub(super) fn trip<'r, 'g>(
        &'r self,
        router: &'r Router<'g>,
        overlay: Option<&'r SpeedOverlay>,
        history: u32,
    ) -> Search<'r, 'g> {
        let mut search = Search::new(
            router,
            self.request,
            vec![self.pickup().clone()],
            &self.dropoff,
        );
        search.overlay = overlay;
        search.initial_entered = true;
        search.initial_path_state = history;
        search.reversals = (!self.permits.is_empty()).then_some(&self.permits);
        search
    }

    pub(super) fn approach<'r, 'g>(
        &'r self,
        driver: DirectedPoint,
        mut start: Snap,
        history: u32,
        trip: &Search<'r, 'g>,
    ) -> Result<Search<'r, 'g>, RouteError> {
        let router = trip.router;
        let pickup = self.pickup();
        if self.impossible
            || !router.same_component(&start, pickup)
            || router.excludes_leg(
                &start,
                pickup,
                !self.permits.is_empty() || self.request.options.allow_immediate_u_turns,
            )
        {
            return Err(RouteError::NoRoute);
        }
        // Never turn sub-millimetre reprojection noise into a block detour.
        if start.edge_id == pickup.edge_id
            && start.coordinate.distance_m(pickup.coordinate) < MIN_APPROACH_M
        {
            start = pickup.clone();
            start.distance_m = driver.coordinate.distance_m(start.coordinate);
        }
        let request = RouteRequest {
            origin: driver.coordinate,
            destination: self.request.origin,
            options: self.request.options,
        };
        let mut approach = Search::new(router, request, vec![start], &self.pickup);
        approach.overlay = trip.overlay;
        approach.initial_path_state = history;
        approach.initial_entered = true;
        approach.reversals = trip.reversals;
        Ok(approach)
    }
}

impl Router<'_> {
    pub(super) fn check_release(
        &self,
        sha: &str,
        overlay: Option<&SpeedOverlay>,
    ) -> Result<(), RouteError> {
        if sha != self.graph_sha256 || overlay.is_some_and(|o| o.graph_sha256 != self.graph_sha256)
        {
            return Err(RouteError::InvalidRequest("journey graph mismatch"));
        }
        Ok(())
    }

    pub(super) fn same_component(&self, a: &Snap, b: &Snap) -> bool {
        let component = |s: &Snap| self.graph.weak_component(self.edge(s.edge_id).from);
        component(a) == component(b)
    }

    pub(super) fn prepare_stops(
        &self,
        a: DirectedPoint,
        b: DirectedPoint,
        policy: JourneyPolicy<'_>,
        limits: SearchLimits,
    ) -> Result<Stops, RouteError> {
        let options = RouteOptions {
            objective: policy.objective,
            avoid_tolls: policy.avoid_tolls,
            snap_radius_m: MAX_PIN_OFFSET_M,
            ..Default::default()
        };
        let request = RouteRequest {
            origin: a.coordinate,
            destination: b.coordinate,
            options,
        };
        validate_request(&self.graph, request, limits)?;
        let permits = self.reversal_set(policy.permitted_reversals)?;
        let pickup = self.directed_snap(a, options, "pickup")?;
        let dropoff = self.directed_snap(b, options, "dropoff")?;
        let impossible = !self.same_component(&pickup, &dropoff)
            || self.excludes_leg(
                &pickup,
                &dropoff,
                !permits.is_empty() || options.allow_immediate_u_turns,
            )
            || (pickup.edge_id == dropoff.edge_id
                && pickup.coordinate.distance_m(dropoff.coordinate) < MIN_APPROACH_M);
        // If no restriction prefix of length >= 2 can end on this edge,
        // every legal arrival has the same continuation as entering A fresh.
        // Prefixes starting on A itself are preserved by entered_history.
        Ok(Stops {
            request,
            permits,
            impossible,
            share_trip: !self.history_sensitive.contains(&pickup.edge_id),
            pickup: DestinationIndex::new(self, [(0, pickup)]),
            dropoff: DestinationIndex::new(self, [(0, dropoff)]),
        })
    }

    /// Optimize the two legs together, or only A→B before a vehicle is assigned.
    /// All three inputs are already matched projections. Do not pass raw GPS.
    pub fn directed_journey(
        &self,
        request: JourneyRequest<'_>,
        policy: JourneyPolicy<'_>,
        limits: SearchLimits,
        overlay: Option<&SpeedOverlay>,
    ) -> Result<DirectedJourney, RouteError> {
        self.check_release(request.graph_sha256, overlay)?;
        let stops = self.prepare_stops(request.pickup, request.dropoff, policy, limits)?;
        let history = self.entered_history(
            request.preceding_edges,
            request.driver.unwrap_or(request.pickup).edge_id,
        )?;
        if request.driver.is_none() && stops.impossible {
            return Err(RouteError::NoRoute);
        }
        let pickup_history = if request.driver.is_none() {
            history
        } else {
            self.entered_history(&[], request.pickup.edge_id)?
        };
        let mut trip = stops.trip(self, overlay, pickup_history);
        let priority = policy.priority;
        let result = if let Some(driver) = request.driver {
            if !self.contains(driver.coordinate) {
                return Err(RouteError::InvalidRequest("driver outside graph"));
            }
            let start = self.directed_snap(driver, stops.request.options, "driver")?;
            let approach = stops.approach(driver, start, history, &trip)?;
            if stops.share_trip {
                // Same search and tie order as the reusable matrix legs.
                let a = approach.run(limits)?;
                let b = trip.run(remaining(limits, a.search, a.segments.len()))?;
                DirectedJourney {
                    priority,
                    approach: Some(a),
                    trip: b,
                }
            } else {
                let mut budget = Budget::new(limits, 1, 1);
                let paths = joint_paths(&approach, &mut trip, priority, &mut budget)?;
                let a =
                    approach.reconstruct(&paths.first, paths.first_stats, limits.max_segments)?;
                let b = trip.reconstruct(
                    &paths.second,
                    paths.second_stats,
                    limits.max_segments - a.segments.len(),
                )?;
                paths.check_cost(priority, a.score.total, b.score.total)?;
                if a.destination_snap.edge_id != b.origin_snap.edge_id
                    || a.destination_snap.fraction != b.origin_snap.fraction
                    || a.geometry.last() != b.geometry.first()
                {
                    return Err(RouteError::Invariant("joint journey mismatch"));
                }
                DirectedJourney {
                    priority,
                    approach: Some(a),
                    trip: b,
                }
            }
        } else {
            DirectedJourney {
                priority,
                approach: None,
                trip: trip.run(limits)?,
            }
        };
        if result.trip.distance_m < MIN_APPROACH_M {
            return Err(RouteError::NoRoute);
        }
        Ok(result)
    }

    pub(super) fn reversal_set(
        &self,
        pairs: &[(u32, u32)],
    ) -> Result<BTreeSet<(u32, u32)>, RouteError> {
        if pairs.len() > MAX_REVERSALS
            || pairs.iter().any(|&(i, o)| {
                self.graph.edge(i).is_none()
                    || self.graph.edge(o).is_none()
                    || !self.is_reversal(i, o)
            })
        {
            return Err(RouteError::InvalidRequest("invalid directed reversal set"));
        }
        Ok(pairs.iter().copied().collect())
    }

    // A validated observed prefix is history, not a proposal to travel on
    // those roads again. Do not apply a future toll preference retroactively.
    pub(super) fn entered_history(&self, before: &[u32], current: u32) -> Result<u32, RouteError> {
        if before.len() > MAX_HISTORY {
            return Err(RouteError::InvalidRequest("journey history too long"));
        }
        let mut previous = None;
        let mut history = 0;
        for id in before.iter().copied().chain([current]) {
            if previous.is_some_and(|i| !self.graph.turn_allowed(i, id)) {
                return Err(RouteError::InvalidRequest("inconsistent journey history"));
            }
            history =
                self.graph
                    .advance_restrictions(history, id)
                    .ok_or(RouteError::InvalidRequest(
                        "invalid journey history or edge",
                    ))?;
            previous = Some(id);
        }
        Ok(history)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Phase {
    Approach(State),
    // A is inside a single fixed edge. Only the via-way automaton state
    // can distinguish arrivals with different legal continuations.
    Pickup(u32),
    Trip(State),
}

pub(super) fn remaining(limits: SearchLimits, stats: SearchStats, segments: usize) -> SearchLimits {
    SearchLimits {
        max_expanded: limits.max_expanded - stats.expanded_states,
        max_examined: limits.max_examined - stats.examined_transitions,
        max_segments: limits.max_segments - segments,
    }
}

pub(super) struct JointPaths {
    pub(super) first: Vec<State>,
    pub(super) second: Vec<State>,
    first_stats: SearchStats,
    second_stats: SearchStats,
    cost: u128,
}

// In pickup-first mode, encode the pair in two u64 halves.
fn weighted(priority: JourneyPriority, cost: u64) -> u128 {
    match priority {
        JourneyPriority::Total => u128::from(cost),
        JourneyPriority::PickupFirst => u128::from(cost) << 64,
    }
}
impl JointPaths {
    pub(super) fn check_cost(
        &self,
        priority: JourneyPriority,
        a: u64,
        b: u64,
    ) -> Result<(), RouteError> {
        if weighted(priority, a) + u128::from(b) != self.cost {
            return Err(RouteError::Invariant("joint journey cost mismatch"));
        }
        Ok(())
    }
}

pub(super) fn joint_paths(
    approach: &Search<'_, '_>,
    trip: &mut Search<'_, '_>,
    priority: JourneyPriority,
    budget: &mut Budget,
) -> Result<JointPaths, RouteError> {
    let mut first_stats = budget.stats;
    let pickup = &approach.index.snaps[0];
    let approach_cost = |cost| weighted(priority, cost);
    let trip_bound = u128::from(trip.heuristic(State::Begin(0)));
    let mut cache = HashMap::new();
    let found = astar(
        &Phase::Approach(State::Start),
        |phase| match *phase {
            Phase::Approach(state) => {
                let before = budget.stats;
                let next = approach.successors(state, budget);
                first_stats.expanded_states +=
                    budget.stats.expanded_states - before.expanded_states;
                first_stats.examined_transitions +=
                    budget.stats.examined_transitions - before.examined_transitions;
                let reaches_a = next.iter().any(|(s, _)| *s == State::Finish(0));
                next.into_iter()
                    .filter_map(|(to, cost)| {
                        // Crossing the confirmed stop for the first time ends
                        // the approach. Never put a subsequent loop before A.
                        if reaches_a && matches!(to, State::After(id, _) if id == pickup.edge_id) {
                            return None;
                        }
                        if to != State::Finish(0) {
                            return Some((Phase::Approach(to), approach_cost(cost)));
                        }
                        // Split before Finish can collapse arrivals with different
                        // obligations. The two fixed per-leg snap penalties are
                        // constants for this journey and never count as road time.
                        let history = approach.advance(state, pickup.edge_id)?;
                        Some((
                            Phase::Pickup(history),
                            approach_cost(cost + approach.penalty(pickup))
                                + u128::from(trip.penalty(pickup)),
                        ))
                    })
                    .collect::<Vec<_>>()
            }
            Phase::Pickup(history) => {
                let mut start = trip.clone();
                start.initial_path_state = history;
                start
                    .successors(State::Begin(0), budget)
                    .into_iter()
                    .map(|(s, cost)| (Phase::Trip(s), u128::from(cost)))
                    .collect()
            }
            Phase::Trip(state) => trip
                .successors(state, budget)
                .into_iter()
                .map(|(s, cost)| (Phase::Trip(s), u128::from(cost)))
                .collect(),
        },
        |phase| {
            let (search, state, remaining) = match *phase {
                Phase::Approach(s) => (approach, s, trip_bound),
                Phase::Pickup(_) => return trip_bound,
                Phase::Trip(s) => (&*trip, s, 0),
            };
            let first = matches!(phase, Phase::Approach(_));
            let bound = if let State::After(edge, _) = state {
                let node = search.router.edge(edge).to;
                *cache
                    .entry((first, node))
                    .or_insert_with(|| search.heuristic(state))
            } else {
                search.heuristic(state)
            };
            if first {
                approach_cost(bound) + remaining
            } else {
                u128::from(bound)
            }
        },
        |phase| *phase == Phase::Trip(State::Goal(0)),
    );
    if let Some(err) = budget.failure.take() {
        return Err(err);
    }
    let (path, cost) = found.ok_or(RouteError::NoRoute)?;
    let mut first = Vec::new();
    let mut second = Vec::new();
    for phase in path {
        match phase {
            Phase::Approach(s) => first.push(s),
            Phase::Pickup(history) => {
                first.extend([State::Finish(0), State::Goal(0)]);
                trip.initial_path_state = history;
                second.extend([State::Start, State::Begin(0)]);
            }
            Phase::Trip(s) => second.push(s),
        }
    }
    let mut second_stats = budget.stats;
    second_stats.expanded_states -= first_stats.expanded_states;
    second_stats.examined_transitions -= first_stats.examined_transitions;
    Ok(JointPaths {
        first,
        second,
        first_stats,
        second_stats,
        cost,
    })
}

impl DirectedJourney {
    /// Preserve the original intent for pricing and audit, without rerouting
    /// or adding off-road gaps to travel distance. Apply local service and
    /// stop policy upstream. These are only hard maximum offset bounds.
    pub fn with_requested_points(
        mut self,
        driver: Option<Coordinate>,
        pickup: Coordinate,
        dropoff: Coordinate,
    ) -> Result<Self, RouteError> {
        match (&mut self.approach, driver) {
            (Some(a), Some(position)) => bind_points(a, position, pickup, MAX_DRIVER_OFFSET_M)?,
            (None, None) => (),
            _ => return Err(RouteError::InvalidRequest("journey driver mismatch")),
        }
        bind_points(&mut self.trip, pickup, dropoff, MAX_RADIUS_M)?;
        Ok(self)
    }
}

fn bind_points(
    route: &mut Route,
    from: Coordinate,
    to: Coordinate,
    maximum: f64,
) -> Result<(), RouteError> {
    let offset = |point: Coordinate, snap: &Snap, max: f64| {
        point
            .validate()
            .map_err(|_| RouteError::InvalidRequest("invalid requested point"))?;
        let m = point.distance_m(snap.coordinate);
        if !m.is_finite() || m > max {
            return Err(RouteError::InvalidRequest(
                "journey projection too far from request",
            ));
        }
        Ok(m)
    };
    let a = offset(from, &route.origin_snap, maximum)?;
    let b = offset(to, &route.destination_snap, MAX_RADIUS_M)?;
    route.requested_origin = from;
    route.requested_destination = to;
    route.origin_snap.distance_m = a;
    route.destination_snap.distance_m = b;
    route.score.snap_penalty = snap_penalty(route.objective, a) + snap_penalty(route.objective, b);
    route.score.total = route.score.road_cost + route.score.snap_penalty;
    Ok(())
}
