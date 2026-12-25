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
