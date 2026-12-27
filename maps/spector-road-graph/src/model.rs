//! Stable graph artifact contract, independent of the in-memory library types.
use anyhow::{ensure, Result};
use geo::{Bearing, Distance, Geodesic, InterpolatePoint, Point};
use serde::{Deserialize, Serialize};

pub const GRAPH_SCHEMA: u32 = 1;
pub const PROFILE: &str = "saudi-taxi-v1";

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Coordinate {
    pub lon: f64,
    pub lat: f64,
}
impl Coordinate {
    pub fn new(lon: f64, lat: f64) -> Result<Self> {
        let p = Self { lon, lat };
        p.validate()?;
        Ok(p)
    }
    pub fn validate(self) -> Result<()> {
        ensure!(
            self.lon.is_finite()
                && self.lat.is_finite()
                && (-180.0..=180.0).contains(&self.lon)
                && (-90.0..=90.0).contains(&self.lat),
            "invalid WGS84 coordinate"
        );
        Ok(())
    }
    /// Operational envelope, NOT a national boundary. The operator selects a real regional extract.
    pub fn in_saudi_envelope(self) -> bool {
        crate::region::legacy_contains(self)
    }
    pub fn point(self) -> Point<f64> {
        Point::new(self.lon, self.lat)
    }
    /// Initial WGS84 heading of a non-degenerate segment, clockwise from north.
    pub fn bearing_deg(self, other: Self) -> f64 {
        Geodesic.bearing(self.point(), other.point())
    }
    /// A point on the measured edge, never outside it. Display use only.
    pub fn between(self, other: Self, fraction: f64) -> Option<Self> {
        if !(0.0..=1.0).contains(&fraction) {
            return None;
        }
        let p = Geodesic.point_at_ratio_between(self.point(), other.point(), fraction);
        Self::new(p.x(), p.y()).ok()
    }
    pub fn distance_m(self, other: Self) -> f64 {
        Geodesic.distance(self.point(), other.point())
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoadClass {
    Motorway,
    Trunk,
    Primary,
    Secondary,
    Tertiary,
    Unclassified,
    Residential,
    LivingStreet,
    Service,
}
impl RoadClass {
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "motorway" | "motorway_link" => Self::Motorway,
            "trunk" | "trunk_link" => Self::Trunk,
            "primary" | "primary_link" => Self::Primary,
            "secondary" | "secondary_link" => Self::Secondary,
            "tertiary" | "tertiary_link" => Self::Tertiary,
            "unclassified" => Self::Unclassified,
            "residential" => Self::Residential,
            "living_street" => Self::LivingStreet,
            "service" => Self::Service,
            _ => return None,
        })
    }
    /// Conservative simulation baselines, not statutory limits or ETA predictions.
    pub fn baseline_kmh(self, is_link: bool) -> u16 {
        if is_link {
            return 30;
        }
        match self {
            Self::Motorway => 90,
            Self::Trunk => 70,
            Self::Primary => 55,
            Self::Secondary => 45,
            Self::Tertiary => 35,
            Self::Unclassified => 30,
            Self::Residential => 25,
            Self::LivingStreet => 10,
            Self::Service => 15,
        }
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Node {
    pub osm_id: i64,
    pub coordinate: Coordinate,
    pub traffic_signal: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    Forward,
    Reverse,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Edge {
    /// Array index in this immutable artifact; not a cross-release ID.
    pub from: u32,
    pub to: u32,
    pub osm_way: i64,
    /// Index of consecutive OSM refs in their original ordering.
    pub segment: u32,
    pub direction: Direction,
    pub class: RoadClass,
    pub length_m: f64,
    pub posted_speed_kmh: Option<f64>,
    pub baseline_speed_kmh: f64,
    pub name: Option<String>,
    pub name_ar: Option<String>,
    pub name_en: Option<String>,
    pub road_ref: Option<String>,
    pub lanes: Option<u16>,
    pub bridge: bool,
    pub tunnel: bool,
    pub toll: bool,
    pub link: bool,
    pub roundabout: bool,
    pub surface: Option<String>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ForbiddenTurn {
    pub incoming: u32,
    pub outgoing: u32,
}
/// One unambiguous directed via-way path. Only rules constrain every next
/// transition until completion; no rules reject completion of the full path.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PathRestriction {
    pub edges: Vec<u32>,
    pub only: bool,
}
fn zero(v: &u64) -> bool {
    *v == 0
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Provenance {
    pub region: String,
    pub map_release: String,
    pub manifest_sha256: String,
    pub dataset: String,
    pub upstream_release: String,
    pub license: String,
    pub attribution: String,
}
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GraphStats {
    pub source_nodes: u64,
    pub source_ways: u64,
    pub road_candidates: u64,
    pub excluded_access: u64,
    pub excluded_conditional: u64,
    pub excluded_unsupported_road: u64,
    pub excluded_missing_nodes: u64,
    pub excluded_outside_envelope: u64,
    pub quarantined_ways: u64,
    pub blocked_segments: u64,
    pub degenerate_segments: u64,
    pub restriction_relations: u64,
    pub ignored_mode_restrictions: u64,
    pub supported_restrictions: u64,
    pub quarantined_restrictions: u64,
    pub unresolved_restrictions: u64,
    pub nodes: u64,
    pub directed_edges: u64,
    pub forbidden_turns: u64,
    pub weak_components: u64,
    pub largest_component_nodes: u64,
    pub edges_without_posted_speed: u64,
    #[serde(default, skip_serializing_if = "zero")]
    pub quarantined_junctions: u64,
    #[serde(default, skip_serializing_if = "zero")]
    pub via_way_relations: u64,
    #[serde(default, skip_serializing_if = "zero")]
    pub compiled_via_way_relations: u64,
    #[serde(default, skip_serializing_if = "zero")]
    pub path_restrictions: u64,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Artifact {
    pub schema_version: u32,
    pub profile: String,
    pub source: Provenance,
    pub stats: GraphStats,
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    pub forbidden_turns: Vec<ForbiddenTurn>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub path_restrictions: Vec<PathRestriction>,
    /// Absent in legacy schema 1: canonical serialization and checksum unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region_policy: Option<crate::region::RegionPolicy>,
}
#[derive(Debug, Clone, Copy)]
pub struct BuildLimits {
    pub max_source_nodes: usize,
    pub max_ways: usize,
    pub max_source_refs: usize,
    pub max_edges: usize,
    pub max_turns: usize,
}
impl Default for BuildLimits {
    fn default() -> Self {
        Self {
            max_source_nodes: 2_000_000,
            max_ways: 300_000,
            max_source_refs: 6_000_000,
            max_edges: 3_000_000,
            max_turns: 1_000_000,
        }
    }
}
