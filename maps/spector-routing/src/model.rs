//! Versioned transport-neutral routing contract. Static baseline and optional graph-pinned estimated road times are separate.
use serde::{Deserialize, Serialize};
use spector_road_graph::{
    model::{Coordinate, Direction, Provenance, RoadClass},
    Snap,
};

pub const ROUTE_SCHEMA: u32 = 1;
pub const COST_MODEL: &str = "saudi-taxi-static-v1";
pub const OVERLAY_COST_MODEL: &str = "saudi-taxi-speed-overlay-v1";
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum Objective {
    #[default]
    Fastest,
    Shortest,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RouteOptions {
    pub objective: Objective,
    /// Maximum distance from requested position to each candidate. No off-road traversal.
    pub snap_radius_m: f64,
    /// Bounded directed candidates retained per endpoint after filtering.
    pub snap_candidates: usize,
    /// Optional maximum extra offset beyond the nearest eligible road candidate.
    pub snap_slack_m: Option<f64>,
    pub avoid_tolls: bool,
    /// Default false: conservative at OSM shape nodes. True still honors mapped bans.
    pub allow_immediate_u_turns: bool,
}
impl Default for RouteOptions {
    fn default() -> Self {
        Self {
            objective: Objective::Fastest,
            snap_radius_m: 80.0,
            snap_candidates: 16,
            snap_slack_m: None,
            avoid_tolls: false,
            allow_immediate_u_turns: false,
        }
    }
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RouteRequest {
    pub origin: Coordinate,
    pub destination: Coordinate,
    #[serde(default)]
    pub options: RouteOptions,
}
/// Operator-side work/output budgets, not accepted from an untrusted HTTP client.
#[derive(Debug, Clone, Copy)]
pub struct SearchLimits {
    pub max_expanded: usize,
    pub max_examined: usize,
    pub max_segments: usize,
}
impl Default for SearchLimits {
    fn default() -> Self {
        Self {
            max_expanded: 250_000,
            max_examined: 2_000_000,
            max_segments: 100_000,
        }
    }
}
#[derive(Debug, Default, Clone, Copy, Serialize)]
pub struct SearchStats {
    pub expanded_states: usize,
    /// Includes rejected outgoing edges and endpoint candidates.
    pub examined_transitions: usize,
    pub origin_candidates: usize,
    pub destination_candidates: usize,
}
#[derive(Debug, Clone, Serialize)]
pub struct RouteSegment {
    /// Directed edge ID valid only for graph_sha256.
    pub edge_id: u32,
    pub osm_way: i64,
    pub osm_segment: u32,
    pub direction: Direction,
    pub from_fraction: f64,
    pub to_fraction: f64,
    pub from: Coordinate,
    pub to: Coordinate,
    pub distance_m: f64,
    pub baseline_duration_s: f64,
    pub estimated_duration_s: f64,
    pub effective_speed_kmh: f64,
    pub baseline_speed_kmh: f64,
    pub posted_speed_kmh: Option<f64>,
    pub class: RoadClass,
    pub name: Option<String>,
    pub name_ar: Option<String>,
    pub name_en: Option<String>,
    pub road_ref: Option<String>,
    pub toll: bool,
    pub bridge: bool,
    pub tunnel: bool,
    pub roundabout: bool,
}
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ScoreUnit {
    Millimetres,
    Milliseconds,
}
#[derive(Debug, Clone, Copy, Serialize)]
pub struct RouteScore {
    pub unit: ScoreUnit,
    /// Non-driving selection penalty; excludes imaginary connector roads.
    pub snap_penalty: u64,
    pub road_cost: u64,
    pub total: u64,
}
#[derive(Debug, Clone, Serialize)]
pub struct Route {
    pub schema_version: u32,
    pub cost_model: &'static str,
    pub graph_profile: String,
    pub graph_sha256: String,
    pub source: Provenance,
    pub objective: Objective,
    pub requested_origin: Coordinate,
    pub requested_destination: Coordinate,
    pub origin_snap: Snap,
    pub destination_snap: Snap,
    /// Only the traversed road geometry, WGS84 lon/lat objects.
    pub geometry: Vec<Coordinate>,
    pub segments: Vec<RouteSegment>,
    pub distance_m: f64,
    pub baseline_duration_s: f64,
    /// Road time on this chosen path, excluding snap penalties and other dwell.
    pub estimated_duration_s: f64,
    pub segments_without_posted_speed: usize,
    pub uses_toll_road: bool,
    pub score: RouteScore,
    pub search: SearchStats,
}
#[derive(Debug, Clone, Serialize)]
pub struct RouteComparison {
    pub fastest: Route,
    pub shortest: Route,
    pub same_road_path: bool,
}

/// Bounded route alternatives for the same snapped endpoints. No claim of
/// exhaustive k-shortest paths; every returned route obeys the same policy.
#[derive(Debug, Clone, Serialize)]
pub struct RouteAlternatives {
    pub primary: Route,
    pub alternatives: Vec<Route>,
    pub candidates_attempted: usize,
    pub search_budget_exhaustions: usize,
}

/// A road projection already selected on one particular directed edge.
/// Edge IDs must always travel with the graph fingerprint in JourneyRequest.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct DirectedPoint {
    pub coordinate: Coordinate,
    pub edge_id: u32,
}

/// Trusted input. Driver absence requests the passenger leg alone. For a
/// replan, supply the contiguous traversed suffix BEFORE the current edge
/// (the driver edge, or the pickup edge when there is no approach).
#[derive(Debug, Clone, Copy)]
pub struct JourneyRequest<'a> {
    pub graph_sha256: &'a str,
    pub driver: Option<DirectedPoint>,
    pub pickup: DirectedPoint,
    pub dropoff: DirectedPoint,
    pub preceding_edges: &'a [u32],
}

/// Comparison of feasible journeys in the chosen unit (time or distance).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JourneyPriority {
    #[default]
    Total,
    /// Minimize approach cost, breaking ties by the cost from A to B.
    PickupFirst,
}

/// Operator-supplied policy on the request graph. An exception is local to
/// one incoming → outgoing edge pair. A mapped restriction always wins.
#[derive(Debug, Clone, Copy, Default)]
pub struct JourneyPolicy<'a> {
    pub priority: JourneyPriority,
    pub objective: Objective,
    pub avoid_tolls: bool,
    pub permitted_reversals: &'a [(u32, u32)],
}

/// Legs of one optimization. Search counters are split by phase, and both
/// phases share a single operator work and output budget.
#[derive(Debug, Clone, Serialize)]
pub struct DirectedJourney {
    pub priority: JourneyPriority,
    pub approach: Option<Route>,
    pub trip: Route,
}

/// Operator-side handoff between geocoding and a directed plan. No client
/// deserialization. Selection identity never implies permission to stop.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StopRef<'a> {
    pub selection_id: &'a str,
    pub requested: Coordinate,
    pub road: DirectedPoint,
    pub requires_local_confirmation: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StopPair<'a> {
    pub graph_sha256: &'a str,
    pub pickup: StopRef<'a>,
    pub dropoff: StopRef<'a>,
}
