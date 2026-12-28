//! Versioned, transport-neutral regional geocoding contract.
use serde::{Deserialize, Serialize};
use spector_road_graph::model::{Coordinate, Provenance, RoadClass};
use spector_road_graph::region::{RegionContext, RegionPolicy};
use std::collections::BTreeMap;

pub const SCHEMA: u32 = 1;
pub const PROFILE: &str = "saudi-geocoding-pickup-v1";
pub const REGIONAL_PROFILE: &str = "regional-geocoding-pickup-v2";
pub const MAX_PLACES: usize = 150_000;
pub(crate) fn place_limit(region: &RegionContext) -> usize {
    if region.is_legacy() {
        MAX_PLACES
    } else {
        300_000
    }
}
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
    /// Additional labels from the languages explicitly declared in the regional policy.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub names_by_locale: BTreeMap<String, String>,
    pub aliases: Vec<String>,
    pub address: Address,
    /// A mapped node eligible as pickup evidence, not approval to stop.
    pub pickup_evidence: bool,
}
impl Place {
    pub fn label_for_locale(&self, locale: &str) -> String {
        if let Some(name) = self.names_by_locale.get(locale).or_else(|| {
            (locale == "uz-Latn")
                .then(|| self.names_by_locale.get("uz"))
                .flatten()
        }) {
            return name.clone();
        }
        self.label(match locale {
            "en" => Language::En,
            "ar" => Language::Ar,
            "uz-Latn" => Language::UzLatn,
            "uz-Cyrl" => Language::UzCyrl,
            "ru" => Language::Ru,
            _ => Language::Native,
        })
    }
    pub fn label(&self, language: Language) -> String {
        let explicit = match &language {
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
            mode => self
                .names_by_locale
                .get(mode.locale())
                .or(self.name.as_ref())
                .or(self.name_en.as_ref())
                .or(self.name_ar.as_ref()),
        };
        if let Some(name) = explicit
            .or_else(|| self.names_by_locale.values().next())
            .or_else(|| self.aliases.first())
        {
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
            (Category::TaxiStand, Language::Ru) => "Стоянка такси",
            (Category::Entrance, Language::Ru) => "Вход",
            (_, Language::Ru) => "Место",
            (Category::TaxiStand, Language::UzLatn) => "Taksi bekati",
            (Category::Entrance, Language::UzLatn) => "Kirish",
            (_, Language::UzLatn) => "Joy",
            (Category::TaxiStand, Language::UzCyrl) => "Такси бекати",
            (Category::Entrance, Language::UzCyrl) => "Кириш",
            (_, Language::UzCyrl) => "Жой",
            (_, _) => "Place",
        }
        .into()
    }
    pub fn text_fields(&self) -> impl Iterator<Item = &str> {
        [&self.name, &self.name_ar, &self.name_en]
            .into_iter()
            .filter_map(Option::as_deref)
            .chain(self.names_by_locale.values().map(String::as_str))
            .chain(self.aliases.iter().map(String::as_str))
            .chain(self.address.values())
    }
}
#[derive(Debug, Clone, Default, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    Ar,
    #[default]
    En,
    Ru,
    #[serde(rename = "uz-Latn", alias = "uz", alias = "uz_latn")]
    UzLatn,
    #[serde(rename = "uz-Cyrl", alias = "uz_cyrl")]
    UzCyrl,
    Native,
    /// Missing request language resolves to English for schema 1, first pack locale for schema 2.
    Auto,
    /// Any additional language key must be declared by the serving pack.
    #[serde(untagged)]
    #[value(skip)]
    Regional(String),
}
impl Language {
    pub fn locale(&self) -> &str {
        match self {
            Self::Ar => "ar",
            Self::En => "en",
            Self::Ru => "ru",
            Self::UzLatn => "uz-Latn",
            Self::UzCyrl => "uz-Cyrl",
            Self::Native => "native",
            Self::Auto => "auto",
            Self::Regional(s) => s,
        }
    }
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region_policy: Option<RegionPolicy>,
}
impl Artifact {
    /// Includes regional geometry so a gazetteer loaded alone can still fail closed.
    pub fn region_context(&self) -> anyhow::Result<RegionContext> {
        match (
            self.schema_version,
            self.profile.as_str(),
            self.region_policy.as_ref(),
        ) {
            (SCHEMA, PROFILE, None) => Ok(RegionContext::legacy()),
            (2, REGIONAL_PROFILE, Some(policy)) if policy.region_id == self.source.region => {
                RegionContext::new(Some(policy.clone()))
            }
            _ => anyhow::bail!("invalid gazetteer schema/profile/region"),
        }
    }
    pub fn permits_labels(&self, p: &Place) -> bool {
        p.names_by_locale.keys().all(|k| {
            !matches!(k.as_str(), "ar" | "en")
                && self
                    .region_policy
                    .as_ref()
                    .is_some_and(|r| r.locales.contains(k))
        })
    }
    pub fn search_version(&self) -> &'static str {
        if self.region_policy.is_some() {
            "regional-search-v2"
        } else {
            "saudi-search-v2"
        }
    }
    pub fn pickup_version(&self) -> &'static str {
        if self.region_policy.is_some() {
            "regional-pickup-v2"
        } else {
            "saudi-pickup-v2"
        }
    }
}
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SearchRequest {
    pub query: String,
    /// Optional exact, source-mapped address components. Never fuzzy or official certification.
    #[serde(default)]
    pub structured_address: Option<AddressFilter>,
    #[serde(default = "auto_language")]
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
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AddressFilter {
    pub building_number: Option<String>,
    pub street: Option<String>,
    pub district: Option<String>,
    pub city: Option<String>,
    pub postcode: Option<String>,
    pub unit: Option<String>,
}
impl AddressFilter {
    pub(crate) fn fields(&self) -> [&Option<String>; 6] {
        [
            &self.building_number,
            &self.street,
            &self.district,
            &self.city,
            &self.postcode,
            &self.unit,
        ]
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchStatus {
    Ok,
    OfficialShortAddressUnavailable,
}
fn default_limit() -> usize {
    10
}
fn default_true() -> bool {
    true
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MatchKind {
    ExactName,
    ExactAlias,
    NamePrefix,
    MappedAddress,
    ExactTokens,
    Approximate,
    NearbyCategory,
}
#[derive(Debug, Clone, Serialize)]
pub struct PlaceSource {
    pub dataset: String,
    pub license: String,
    pub attribution: String,
    pub provider_attribution: Option<String>,
}
#[derive(Debug, Clone, Serialize)]
pub struct SearchHit {
    pub match_kind: MatchKind,
    pub source: PlaceSource,
    pub address_verified: bool,
    pub rank_score: f64,
    pub place: Place,
    pub label: String,
    pub distance_m: Option<f64>,
    /// Tantivy relevance, not a calibrated probability.
    pub text_score: f32,
}
#[derive(Debug, Clone, Serialize)]
pub struct SearchResponse {
    pub search_version: &'static str,
    pub status: SearchStatus,
    pub overlay_sha256: Option<String>,
    /// Heuristic uncertainty flag; not a calibrated probability.
    pub ambiguous: bool,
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
    /// Optional V2 object identity from a visible feature or search result.
    #[serde(default)]
    pub selected_place_id: Option<String>,
    pub coordinate: Coordinate,
    #[serde(default = "reverse_radius")]
    pub radius_m: f64,
    #[serde(default = "default_limit")]
    pub limit: usize,
    #[serde(default = "auto_language")]
    pub language: Language,
}
fn auto_language() -> Language {
    Language::Auto
}
fn reverse_radius() -> f64 {
    250.
}
#[derive(Debug, Clone, Serialize)]
pub struct NearbyPlace {
    pub source: PlaceSource,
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
    /// Absent unless explicitly requested. A nearby object never substitutes for a missing selection.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selection: Option<crate::card::Selection>,
    pub overlay_sha256: Option<String>,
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
    /// Optional source-backed place identity; never changes the passenger coordinate.
    #[serde(default)]
    pub site_id: Option<String>,
}
pub(crate) fn pickup_radius() -> f64 {
    200.
}
pub(crate) fn pickup_limit() -> usize {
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
        arrival_edge_id: u32,
    },
    DifferentSnap,
    NoOriginSnap,
    NoDestinationSnap,
    Unreachable,
}
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum WalkingEvidence {
    Unavailable,
    OutsideCoverage,
    NoPassengerAnchor,
    AmbiguousPassengerAnchor,
    NoMappedRoadConnection,
    NoMappedPath,
    BudgetExceeded,
    /// Mapped ground-level graph distance ONLY. Endpoint gaps are unverified.
    MappedPath {
        distance_m: f64,
        passenger_gap_m: f64,
        road_gap_m: f64,
        from: Coordinate,
        to: Coordinate,
        /// Mapped pedestrian path, excludes both unverified endpoint gaps.
        geometry: Vec<Coordinate>,
    },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GeometricSide {
    Left,
    Right,
    Undetermined,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PickupConfidence {
    MappedEvidenceWithPath,
    MappedEvidence,
    ApproximateRoad,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SiteStatus {
    NotRequested,
    LinkedEntrances,
    NoMappedEntrances,
    OutsideAccessCoverage,
}
#[derive(Debug, Clone, Serialize)]
pub struct PickupCandidate {
    pub walking: WalkingEvidence,
    pub confidence: PickupConfidence,
    /// Relative to the indicated directed edge, not a claim about stopping or actual curb.
    pub geometric_side: GeometricSide,
    pub geometric_side_edge_id: u32,
    pub linked_site_ids: Vec<String>,
    pub entry_kind: Option<crate::access::EntryKind>,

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
    pub pickup_version: &'static str,
    pub access_sha256: Option<String>,
    pub site_status: SiteStatus,
    pub fallback_required: bool,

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
