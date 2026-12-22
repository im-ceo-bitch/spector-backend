//! Versioned, transport-neutral regional geocoding contract.
use serde::{Deserialize, Serialize};
use spector_road_graph::model::{Coordinate, Provenance, RoadClass};

pub const SCHEMA: u32 = 1;
pub const PROFILE: &str = "saudi-geocoding-pickup-v1";
pub const MAX_PLACES: usize = 150_000;
pub const MAX_TEXT_BYTES: usize = 256 * 1024 * 1024;

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, clap::ValueEnum,
)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    Address,
    Road,
    Settlement,
    Hotel,
    Worship,
    Shopping,
    Airport,
    Transport,
    Hospital,
    TaxiStand,
    Entrance,
    Other,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GeometryKind {
    MappedPoint,
    AreaInteriorPoint,
    RelationLabel,
    RoadRepresentative,
}
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Address {
    pub building_number: Option<String>,
    pub street: Option<String>,
    pub district: Option<String>,
    pub city: Option<String>,
    pub postcode: Option<String>,
    pub unit: Option<String>,
    pub full: Option<String>,
}
impl Address {
    pub fn values(&self) -> impl Iterator<Item = &str> {
        [
            &self.building_number,
            &self.street,
            &self.district,
            &self.city,
            &self.postcode,
            &self.unit,
            &self.full,
        ]
        .into_iter()
        .filter_map(Option::as_deref)
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Place {
    /// OSM object identity, scoped by the pinned dataset.
    pub id: String,
    pub category: Category,
    pub coordinate: Coordinate,
    pub geometry_kind: GeometryKind,
    pub name: Option<String>,
    pub name_ar: Option<String>,
    pub name_en: Option<String>,
    pub aliases: Vec<String>,
    pub address: Address,
    /// A mapped node eligible as pickup evidence, not approval to stop.
    pub pickup_evidence: bool,
}
impl Place {
    pub fn label(&self, language: Language) -> String {
        let explicit = match language {
            Language::Ar => self
                .name_ar
                .as_ref()
                .or(self.name.as_ref())
                .or(self.name_en.as_ref()),
            Language::En => self
                .name_en
                .as_ref()
                .or(self.name.as_ref())
                .or(self.name_ar.as_ref()),
        };
        if let Some(name) = explicit.or_else(|| self.aliases.first()) {
            return name.clone();
        }
        let a: Vec<_> = self.address.values().collect();
        if !a.is_empty() {
            return a.join(", ");
        }
        match (self.category, language) {
            (Category::TaxiStand, Language::Ar) => "موقف سيارات أجرة",
            (Category::TaxiStand, Language::En) => "Taxi stand",
            (Category::Entrance, Language::Ar) => "مدخل",
            (Category::Entrance, Language::En) => "Entrance",
            (_, Language::Ar) => "مكان",
            (_, Language::En) => "Place",
        }
        .into()
    }
    pub fn text_fields(&self) -> impl Iterator<Item = &str> {
        [&self.name, &self.name_ar, &self.name_en]
            .into_iter()
            .filter_map(Option::as_deref)
            .chain(self.aliases.iter().map(String::as_str))
            .chain(self.address.values())
    }
}
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    Ar,
    #[default]
    En,
}
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BuildStats {
    pub source_nodes: usize,
    pub source_ways: usize,
    pub source_relations: usize,
    pub indexed_places: usize,
    pub missing_or_invalid_geometry: usize,
    pub outside_envelope: usize,
    pub mapped_pickup_evidence: usize,
    pub pickup_excluded_ways: usize,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Artifact {
    pub schema_version: u32,
    pub profile: String,
    pub graph_sha256: String,
    pub source: Provenance,
    pub stats: BuildStats,
    pub places: Vec<Place>,
    /// Sorted unique graph OSM way IDs whose access/stopping tags exclude suggestions.
    pub excluded_pickup_ways: Vec<i64>,
}
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SearchRequest {
    pub query: String,
    #[serde(default)]
    pub language: Language,
    #[serde(default)]
    pub near: Option<Coordinate>,
    /// Optional hard radius around near, metres. Bias alone does not filter.
    #[serde(default)]
    pub radius_m: Option<f64>,
    #[serde(default)]
    pub category: Option<Category>,
    #[serde(default = "default_limit")]
    pub limit: usize,
    #[serde(default = "default_true")]
    pub fuzzy: bool,
}
fn default_limit() -> usize {
    10
}
fn default_true() -> bool {
    true
}
#[derive(Debug, Clone, Serialize)]
pub struct SearchHit {
    pub place: Place,
    pub label: String,
    pub distance_m: Option<f64>,
    /// Tantivy relevance, not a calibrated probability.
    pub text_score: f32,
}
#[derive(Debug, Clone, Serialize)]
pub struct SearchResponse {
    pub schema_version: u32,
    pub source: Provenance,
    pub graph_sha256: String,
    pub gazetteer_sha256: String,
    pub hits: Vec<SearchHit>,
    pub candidate_count: usize,
    /// True means the text shortlist may truncate lower-ranked matches.
    pub shortlist_truncated: bool,
}
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReverseRequest {
    pub coordinate: Coordinate,
    #[serde(default = "reverse_radius")]
    pub radius_m: f64,
    #[serde(default = "default_limit")]
    pub limit: usize,
    #[serde(default)]
    pub language: Language,
}
fn reverse_radius() -> f64 {
    250.
}
#[derive(Debug, Clone, Serialize)]
pub struct NearbyPlace {
    pub place: Place,
    pub label: String,
    pub distance_m: f64,
}
#[derive(Debug, Clone, Serialize)]
pub struct RoadMatch {
    pub edge_id: u32,
    pub osm_way: i64,
    pub coordinate: Coordinate,
    pub distance_m: f64,
    pub class: RoadClass,
    pub name: Option<String>,
    pub name_ar: Option<String>,
    pub name_en: Option<String>,
}
#[derive(Debug, Clone, Serialize)]
pub struct ReverseResponse {
    pub schema_version: u32,
    pub source: Provenance,
    pub graph_sha256: String,
    pub gazetteer_sha256: String,
    pub places: Vec<NearbyPlace>,
    pub nearby_road: Option<RoadMatch>,
    /// Nearby objects are not asserted to contain the query or be its postal address.
    pub address_verified: bool,
}
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PickupRequest {
    pub coordinate: Coordinate,
    #[serde(default = "pickup_radius")]
    pub radius_m: f64,
    #[serde(default = "pickup_limit")]
    pub limit: usize,
    #[serde(default)]
    pub driver_origin: Option<Coordinate>,
}
fn pickup_radius() -> f64 {
    200.
}
fn pickup_limit() -> usize {
    5
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Evidence {
    MappedTaxiStand,
    NearbyMappedEntrance,
    ApproximateRoad,
}
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Approach {
    NotRequested,
    MatchedRoad {
        baseline_duration_s: f64,
        distance_m: f64,
    },
    DifferentSnap,
    NoOriginSnap,
    NoDestinationSnap,
    Unreachable,
}
#[derive(Debug, Clone, Serialize)]
pub struct PickupCandidate {
    pub evidence: Evidence,
    pub source_place_id: Option<String>,
    pub mapped_point: Option<Coordinate>,
    pub road: RoadMatch,
    /// Geodesic offset, not walking distance or a safe pedestrian path.
    pub passenger_offset_m: f64,
    pub evidence_to_road_m: f64,
    pub approach: Approach,
    pub requires_local_confirmation: bool,
}
#[derive(Debug, Clone, Serialize)]
pub struct PickupResponse {
    pub schema_version: u32,
    pub source: Provenance,
    pub graph_sha256: String,
    pub gazetteer_sha256: String,
    pub candidates: Vec<PickupCandidate>,
    pub candidate_search_truncated: bool,
    pub stopping_permission_verified: bool,
    pub pedestrian_access_verified: bool,
    pub curb_side_verified: bool,
}
