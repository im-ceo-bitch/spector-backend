//! Sparse directed fleet matrix. Rows are independent orders. Cells retain
//! the caller's vehicle order, including misses. The caller owns identities,
//! authorization, live GPS, matching, availability and assignment.
use super::*;
use serde::Serialize;

pub const MAX_ORDERS: usize = 128;
pub const MAX_DRIVERS: usize = 128;
pub const MAX_CELLS: usize = 8192;
pub const MAX_DRIVER_OFFSET_M: f64 = 20.;
pub const MAX_STOP_OFFSET_M: f64 = MAX_RADIUS_M;
pub const MAX_HISTORY: usize = 256;
pub const MAX_REVERSALS: usize = 4096;

#[derive(Debug, Clone, Copy)]
pub struct FleetDriver<'a> {
    pub point: DirectedPoint,
    /// Consecutive matched edges immediately BEFORE the current edge.
    pub preceding_edges: &'a [u32],
}

#[derive(Debug, Clone, Copy)]
pub struct FleetOrder<'a> {
    pub pickup: DirectedPoint,
    pub dropoff: DirectedPoint,
    pub drivers: &'a [FleetDriver<'a>],
    pub policy: JourneyPolicy<'a>,
}

#[derive(Debug, Clone, Copy)]
pub struct FleetLimits {
    /// Logical limit for both legs combined, including any reused leg.
    pub per_search: SearchLimits,
    /// Global limits count work actually performed, including unsuccessful searches.
    pub max_total_expanded: usize,
    pub max_total_examined: usize,
}

impl Default for FleetLimits {
    fn default() -> Self {
        Self {
            per_search: SearchLimits::default(),
            max_total_expanded: 1_000_000,
            max_total_examined: 8_000_000,
        }
    }
}

#[derive(Debug, Default, Clone, Copy, Serialize, PartialEq)]
pub struct FleetLeg {
    pub distance_m: f64,
    pub baseline_duration_s: f64,
    pub estimated_duration_s: f64,
    pub observed_segments: usize,
    pub segment_count: usize,
    pub uses_toll_road: bool,
    /// Sum of rounded road pieces in milliseconds or millimetres. Neither
    /// distance to the road nor time waiting at the pickup is included.
    pub road_cost: u64,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum FleetCell {
    NoDriverSnap,
    Unreachable,
    Reachable {
        origin: Coordinate,
        approach: FleetLeg,
        trip: FleetLeg,
    },
}

#[derive(Debug, Clone, Serialize)]
pub struct FleetRow {
    /// Actual projected road points on the requested directed edges.
    pub pickup: Coordinate,
    pub dropoff: Coordinate,
    pub cells: Vec<FleetCell>,
}

#[derive(Debug, Default, Clone, Copy, Serialize, PartialEq, Eq)]
pub struct FleetStats {
    pub searches: usize,
    pub shared_trip_searches: usize,
    pub joint_searches: usize,
    pub reused_cells: usize,
    pub driver_snap_lookups: usize,
    pub expanded_states: usize,
    pub examined_transitions: usize,
    pub reachable_cells: usize,
    pub unreachable_cells: usize,
    pub no_driver_snap_cells: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct FleetMatrix {
    pub rows: Vec<FleetRow>,
    pub stats: FleetStats,
}

impl Router<'_> {
    /// One graph, one immutable traffic evaluation, one aggregate work cap.
    /// Missing routes are ordinary cells. Malformed inputs and resource errors
    /// discard the entire result, never a subset presented as the optimum.
    pub fn fleet_matrix(
        &self,
        graph_sha256: &str,
        orders: &[FleetOrder<'_>],
        limits: FleetLimits,
        overlay: Option<&SpeedOverlay>,
    ) -> Result<FleetMatrix, RouteError> {
        self.check_release(graph_sha256, overlay)?;
        if !(1..=MAX_ORDERS).contains(&orders.len())
            || orders.iter().any(|o| o.drivers.len() > MAX_DRIVERS)
            || orders.iter().map(|o| o.drivers.len()).sum::<usize>() > MAX_CELLS
        {
            return Err(RouteError::InvalidRequest("invalid fleet dimensions"));
        }
        if !(1..=4_000_000).contains(&limits.max_total_expanded)
            || !(1..=32_000_000).contains(&limits.max_total_examined)
        {
            return Err(RouteError::InvalidRequest("invalid fleet work limits"));
        }
        let mut work = Work {
            limits,
            stats: FleetStats::default(),
            driver_snaps: HashMap::new(),
        };
        let mut rows = Vec::with_capacity(orders.len());
        for order in orders {
            let row = self.fleet_row(order, overlay, &mut work)?;
            for cell in &row.cells {
                match cell {
                    FleetCell::NoDriverSnap => work.stats.no_driver_snap_cells += 1,
                    FleetCell::Unreachable => work.stats.unreachable_cells += 1,
                    FleetCell::Reachable { .. } => work.stats.reachable_cells += 1,
                }
            }
            rows.push(row);
        }
        Ok(FleetMatrix {
            rows,
            stats: work.stats,
        })
    }

    fn fleet_row(
        &self,
        order: &FleetOrder<'_>,
        overlay: Option<&SpeedOverlay>,
        work: &mut Work,
    ) -> Result<FleetRow, RouteError> {
        let stops = self.prepare_stops(
            order.pickup,
            order.dropoff,
            order.policy,
            work.limits.per_search,
        )?;
        let history = self.entered_history(&[], order.pickup.edge_id)?;
        let trip = stops.trip(self, overlay, history);
        let mut row = FleetRow {
            pickup: stops.pickup().coordinate,
            dropoff: stops.dropoff().coordinate,
            cells: Vec::with_capacity(order.drivers.len()),
        };
        // Local to this order. Only identical positions, directions and
        // equivalent validated automaton states can share a result.
        let mut cache = HashMap::new();
        let mut shared = None;
        for driver in order.drivers {
            let point = driver.point;
            if !self.contains(point.coordinate) {
                return Err(RouteError::InvalidRequest("driver outside graph"));
            }
            let entered = self.entered_history(driver.preceding_edges, point.edge_id)?;
            let pin = (
                point.edge_id,
                point.coordinate.lon.to_bits(),
                point.coordinate.lat.to_bits(),
            );
            let key = (pin, entered);
            if let Some(&cell) = cache.get(&key) {
                work.stats.reused_cells += 1;
                row.cells.push(cell);
                continue;
            }
            // Only the road projection can cross order boundaries. Adjusting
            // a sub-mm gap to A and applying history are specific to this cell.
            let snap = match work.driver_snaps.entry((pin, order.policy.avoid_tolls)) {
                std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                std::collections::hash_map::Entry::Vacant(e) => {
                    work.stats.driver_snap_lookups += 1;
                    e.insert(match self.directed_snap(point, trip.options(), "driver") {
                        Ok(s) => Some(s),
                        Err(RouteError::NoSnap(_)) => None,
                        Err(err) => return Err(err),
                    })
                }
            };
            let search = snap
                .clone()
                .ok_or(RouteError::NoSnap("driver"))
                .and_then(|s| stops.approach(point, s, entered, &trip));
            let cell = match search {
                Err(RouteError::NoSnap("driver")) => FleetCell::NoDriverSnap,
                Err(RouteError::NoRoute) => FleetCell::Unreachable,
                Err(err) => return Err(err),
                Ok(approach) => {
                    let result = if stops.share_trip {
                        // Lazy: empty rows and disconnected drivers never
                        // trigger a passenger search. Cache misses as well.
                        if shared.is_none() {
                            work.stats.shared_trip_searches += 1;
                            shared = Some(work.single_leg(&trip, work.limits.per_search)?);
                        }
                        match shared {
                            Some(Some((passenger, stats))) => {
                                let remaining = journey::remaining(
                                    work.limits.per_search,
                                    stats,
                                    passenger.segment_count,
                                );
                                work.single_leg(&approach, remaining)?
                                    .map(|(a, _)| (a, passenger))
                            }
                            _ => None,
                        }
                    } else {
                        work.joint(&approach, trip.clone(), order.policy.priority)?
                    };
                    match result {
                        Some((a, b)) if b.distance_m >= matrix::MIN_APPROACH_M => {
                            FleetCell::Reachable {
                                origin: approach.origins[0].coordinate,
                                approach: a,
                                trip: b,
                            }
                        }
                        _ => FleetCell::Unreachable,
                    }
                }
            };
            cache.insert(key, cell);
            row.cells.push(cell);
        }
        Ok(row)
    }
}

type ProjectionKey = ((u32, u64, u64), bool);

/// Only one A* frontier is live. Charge rejected searches before interpreting
/// NoRoute, including the last unsuccessful candidate in the last row.
struct Work {
    driver_snaps: HashMap<ProjectionKey, Option<Snap>>,
    limits: FleetLimits,
    stats: FleetStats,
}
impl Work {
    fn search<T>(
        &mut self,
        mut limits: SearchLimits,
        find: impl FnOnce(&mut Budget) -> Result<T, RouteError>,
    ) -> Result<Option<T>, RouteError> {
        limits.max_expanded = limits
            .max_expanded
            .min(self.limits.max_total_expanded - self.stats.expanded_states);
        limits.max_examined = limits
            .max_examined
            .min(self.limits.max_total_examined - self.stats.examined_transitions);
        let mut budget = Budget::new(limits, 1, 1);
        let result = find(&mut budget);
        self.stats.searches += 1;
        self.stats.expanded_states += budget.stats.expanded_states;
        self.stats.examined_transitions += budget.stats.examined_transitions;
        match result {
            Ok(value) => Ok(Some(value)),
            Err(RouteError::NoRoute) => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn single_leg(
        &mut self,
        search: &Search<'_, '_>,
        limits: SearchLimits,
    ) -> Result<Option<(FleetLeg, SearchStats)>, RouteError> {
        self.search(limits, |budget| {
            let (path, score) = search.find_path(budget)?;
            let (leg, total) = search.compact(&path, limits.max_segments)?;
            if total != score {
                return Err(RouteError::Invariant("fleet leg cost mismatch"));
            }
            Ok((leg, budget.stats))
        })
    }

    fn joint(
        &mut self,
        approach: &Search<'_, '_>,
        mut trip: Search<'_, '_>,
        priority: JourneyPriority,
    ) -> Result<Option<(FleetLeg, FleetLeg)>, RouteError> {
        self.stats.joint_searches += 1;
        let limits = self.limits.per_search;
        self.search(limits, |budget| {
            let paths = journey::joint_paths(approach, &mut trip, priority, budget)?;
            let (a, first) = approach.compact(&paths.first, limits.max_segments)?;
            let (b, second) = trip.compact(&paths.second, limits.max_segments - a.segment_count)?;
            paths.check_cost(priority, first, second)?;
            Ok((a, b))
        })
    }
}

impl Search<'_, '_> {
    fn compact(&self, path: &[State], limit: usize) -> Result<(FleetLeg, u64), RouteError> {
        let (from, to, leg) = self.walk_path(path, limit, |_| {})?;
        Ok((leg, leg.road_cost + self.penalty(from) + self.penalty(to)))
    }
}
