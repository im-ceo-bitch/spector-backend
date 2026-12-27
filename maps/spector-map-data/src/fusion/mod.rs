//! MAPS-02. Conservative, deterministic source identity overlay.
//! Never rewrite raw catalog records, roads, addresses or geometry.
mod category;
mod duplicates;
mod names;
mod policy;
pub use policy::policy_fingerprint;
use policy::Policy;

use crate::{
    model::{sha_hex, Manifest, Provider, Record},
    Snapshot,
};
use anyhow::{ensure, Context, Result};
use geo::{algorithm::Validation, BoundingRect, Contains, Coord, LineString, Point, Polygon};
use rstar::{RTree, RTreeObject, AABB};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::{BufWriter, Read, Write},
    path::Path,
};

const EARTH_M: f64 = 6_371_008.8;
const SEARCH_M: f64 = 100.0;
const EXACT_AUTO_M: f64 = 35.0;
const FUZZY_M: f64 = 50.0;
const MIN_CONFIDENCE: f64 = 0.70;
const MAX_FEATURES: usize = 200_000;
const MAX_EDGES: usize = 200_000;
const MAX_NEIGHBORS: usize = 512;
const MAX_POLYGON_NODES: usize = 4096;
const MAX_AREA_VERTICES: usize = 2_000_000;
const MAX_NAME_BYTES: usize = 64 * 1024 * 1024;
const MAX_COMPARISONS: usize = 5_000_000;
const ALGORITHM: &str = "spector-fusion-v1";

#[derive(Clone, Debug, Serialize)]
struct SourceRef {
    dataset: String,
    kind: String,
    id: String,
    version: Option<i64>,
    /// Stable across regional dataset names and revisions, not across upstream ID replacement.
    source_identity: String,
}

fn source_ref(r: &Record, provider: Provider) -> SourceRef {
    let namespace = match provider {
        Provider::OpenStreetMap => "osm",
        Provider::Overture => "overture",
        Provider::Regional => "regional",
    };
    // Framing prevents collisions even if upstream IDs contain delimiters.
    let data = serde_json::to_vec(&(namespace, &r.kind, &r.id)).expect("string tuple");
    SourceRef {
        dataset: r.dataset.clone(),
        kind: r.kind.clone(),
        id: r.id.clone(),
        version: r.version,
        source_identity: format!("spmap:{}", sha_hex(&data)),
    }
}

#[derive(Debug)]
struct Place {
    source: SourceRef,
    names: Vec<String>,
    category: Option<&'static str>,
    position: Option<[f64; 2]>,
    polygon: Option<Polygon<f64>>,
    // Only Overture point auto-link requires confidence/status.
    auto_eligible: bool,
}

#[derive(Default, Debug, Serialize)]
struct Inventory {
    records: u64,
    kinds: BTreeMap<String, u64>,
    osm_roads_preserved: u64,
    osm_building_features: u64,
    osm_address_features: u64,
    osm_entrance_nodes: u64,
    osm_relations_preserved: u64,
    osm_named_area_invalid_or_unresolved: u64,
    osm_point_candidates: u64,
    osm_area_candidates: u64,
    overture_place_points: u64,
    overture_other_geometry: u64,
    candidates_without_comparable_name: u64,
    candidates_without_crosswalk_category: u64,
    candidates_ineligible_for_auto: u64,
}

#[derive(Default, Debug, Serialize)]
pub struct FusionStats {
    pub osm_points: usize,
    pub osm_review_areas: usize,
    pub overture_points: usize,
    pub spatial_candidates_examined: usize,
    pub evidence_pairs: usize,
    pub auto_linked_pairs: usize,
    pub review_pairs: usize,
    pub osm_unlinked: usize,
    pub overture_unlinked: usize,
    pub unique_canonical_entities: usize,
    pub category_links: BTreeMap<String, usize>,
    pub review_reasons: BTreeMap<String, usize>,
}

#[derive(Debug, Serialize)]
pub struct FusionReport {
    pub schema_version: u32,
    pub algorithm: &'static str,
    pub fusion_version_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fusion_policy_sha256: Option<String>,
    pub region: String,
    pub release: String,
    pub manifest_sha256: String,
    pub normalized_records_sha256: String,
    pub input_records: u64,
    pub source_manifest: Manifest,
    pub radius_m: f64,
    pub auto_radius_m: f64,
    pub fuzzy_radius_m: f64,
    pub min_overture_confidence: f64,
    pub max_features_per_provider: usize,
    pub max_evidence_pairs: usize,
    pub max_neighbors_per_query: usize,
    pub max_area_vertices: usize,
    pub max_name_bytes: usize,
    pub max_spatial_comparisons: usize,
    pub road_policy: &'static str,
    pub search_policy: &'static str,
    pub visual_policy: &'static str,
    pub geometry_policy: &'static str,
    pub redistribution_policy: &'static str,
    inventory: BTreeMap<String, Inventory>,
    pub stats: FusionStats,
    duplicate_stats: duplicates::DuplicateStats,
}

#[derive(Serialize)]
struct Entity {
    /// OSM anchor if linked; otherwise this is the source's own identity.
    canonical_id: String,
    source: SourceRef,
    category: Option<&'static str>,
    resolution: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum NameEvidence {
    NormalizedExact,
    FuzzyReview,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum CategoryEvidence {
    Compatible,
    Conflicting,
    Unknown,
}

#[derive(Debug, Serialize)]
struct Evidence {
    name: NameEvidence,
    category: CategoryEvidence,
    // Distance is deliberately absent for a polygon containment observation.
    point_distance_mm: Option<u32>,
    observed_inside_area: bool,
}

#[derive(Debug)]
struct Candidate {
    osm: usize,
    overture: usize,
    evidence: Evidence,
    strong: bool,
}

#[derive(Serialize)]
struct Decision {
    osm_source_identity: String,
    overture_source_identity: String,
    evidence: Evidence,
    decision: &'static str,
    reason: &'static str,
}

#[derive(Serialize)]
struct Artifact {
    report: FusionReport,
    entities: Vec<Entity>,
    decisions: Vec<Decision>,
    duplicate_reviews: Vec<duplicates::DuplicateGroup>,
}

#[derive(Serialize)]
pub struct FusionResult {
    pub artifact_sha256: String,
    pub artifact_bytes: u64,
    pub report: FusionReport,
}

fn point(r: &Record) -> Option<[f64; 2]> {
    let g = r.geometry.as_ref()?;
    if g.get("type")?.as_str()? != "Point" {
        return None;
    }
    let coords = g.get("coordinates")?.as_array()?;
    let x = coords.first()?.as_f64()?;
    let y = coords.get(1)?.as_f64()?;
    (x.is_finite() && y.is_finite() && (-180.0..=180.0).contains(&x) && (-90.0..=90.0).contains(&y))
        .then_some([x, y])
}

fn osm_lifecycle_ok(r: &Record) -> bool {
    ![
        "disused",
        "abandoned",
        "demolished",
        "construction",
        "proposed",
    ]
    .iter()
    .any(|k| category::tag(r, k).is_some_and(|v| v != "no"))
        && !r.properties.keys().any(|k| {
            [
                "disused:",
                "abandoned:",
                "demolished:",
                "construction:",
                "proposed:",
            ]
            .iter()
            .any(|p| k.starts_with(p))
        })
}

fn osm_semantic(r: &Record) -> bool {
    [
        "amenity",
        "shop",
        "tourism",
        "leisure",
        "office",
        "craft",
        "healthcare",
    ]
    .iter()
    .any(|k| category::tag(r, k).is_some())
        && category::tag(r, "highway").is_none()
        && category::tag(r, "entrance").is_none()
}

fn is_building(r: &Record) -> bool {
    category::tag(r, "building").is_some_and(|v| v != "no")
}

fn is_closed_way(r: &Record) -> bool {
    r.kind == "way"
        && r.references.len() >= 4
        && r.references.first().map(|r| &r.id) == r.references.last().map(|r| &r.id)
        && category::tag(r, "area") != Some("no")
        && category::tag(r, "highway").is_none()
}

fn polygon(snapshot: &Snapshot, r: &Record) -> Result<Option<Polygon<f64>>> {
    if r.references.len() > MAX_POLYGON_NODES {
        return Ok(None);
    }
    let mut coords = Vec::with_capacity(r.references.len());
    for reference in &r.references {
        if reference.kind != "node" {
            return Ok(None);
        }
        let Some(node) = snapshot.get(&r.dataset, "node", &reference.id)? else {
            return Ok(None);
        };
        let Some([x, y]) = point(&node) else {
            return Ok(None);
        };
        coords.push(Coord { x, y });
    }
    let p = Polygon::new(LineString::new(coords), vec![]);
    let Some(rect) = p.bounding_rect() else {
        return Ok(None);
    };
    // Polygon containment is local planar WGS84 and only for Saudi pilot rings,
    // not multi-polygons, globe-spanning geometry, or crossing the antimeridian.
    if rect.width() > 1.0 || rect.height() > 1.0 || !p.is_valid() {
        return Ok(None);
    }
    Ok(Some(p))
}

fn inventory(r: &Record, d: &mut Inventory, provider: Provider) {
    d.records += 1;
    *d.kinds.entry(r.kind.clone()).or_default() += 1;
    if provider == Provider::OpenStreetMap {
        d.osm_roads_preserved +=
            u64::from(r.kind == "way" && category::tag(r, "highway").is_some());
        d.osm_building_features += u64::from(is_building(r));
        d.osm_address_features += u64::from(
            r.properties
                .keys()
                .any(|k| k.starts_with("addr:") && category::tag(r, k).is_some()),
        );
        d.osm_entrance_nodes +=
            u64::from(r.kind == "node" && category::tag(r, "entrance").is_some());
        d.osm_relations_preserved += u64::from(r.kind == "relation");
    }
}

fn make_place(
    snapshot: &Snapshot,
    r: &Record,
    provider: Provider,
    theme: Option<&str>,
    d: &mut Inventory,
    policy: &Policy,
) -> Result<Option<Place>> {
    let is_osm = provider == Provider::OpenStreetMap;
    let (position, polygon, category, auto_eligible, names) = if is_osm {
        let names = names::names(r, true, policy);
        let semantic = osm_semantic(r);
        if r.kind == "node" && semantic {
            let Some(pos) = point(r) else {
                return Ok(None);
            };
            d.osm_point_candidates += 1;
            (
                Some(pos),
                None,
                category::osm(r),
                osm_lifecycle_ok(r),
                names,
            )
        } else if r.kind == "way"
            && !names.is_empty()
            && (semantic || is_building(r))
            && is_closed_way(r)
        {
            let Some(p) = polygon(snapshot, r)? else {
                d.osm_named_area_invalid_or_unresolved += 1;
                return Ok(None);
            };
            d.osm_area_candidates += 1;
            (None, Some(p), category::osm(r), false, names)
        } else {
            return Ok(None);
        }
    } else if provider == Provider::Overture && theme == Some("places") && r.kind == "place" {
        let Some(pos) = point(r) else {
            d.overture_other_geometry += 1;
            return Ok(None);
        };
        d.overture_place_points += 1;
        let confident = r
            .properties
            .get("confidence")
            .and_then(|v| v.as_f64())
            .is_some_and(|c| (MIN_CONFIDENCE..=1.0).contains(&c));
        // Explicit closure or unrecognized status must not auto-link.
        let open = match r.properties.get("operating_status") {
            None => true,
            Some(v) if v.is_null() => true,
            Some(v) => v
                .as_str()
                .is_some_and(|v| matches!(v, "open" | "operating")),
        };
        (
            Some(pos),
            None,
            category::overture(r),
            confident && open,
            names::names(r, false, policy),
        )
    } else {
        return Ok(None);
    };
    d.candidates_without_comparable_name += u64::from(names.is_empty());
    d.candidates_without_crosswalk_category += u64::from(category.is_none());
    d.candidates_ineligible_for_auto +=
        u64::from(!auto_eligible || names.is_empty() || category.is_none());
    Ok(Some(Place {
        source: source_ref(r, provider),
        names,
        category,
        position,
        polygon,
        auto_eligible,
    }))
}

fn ecef([lon, lat]: [f64; 2]) -> [f64; 3] {
    let (sn_l, cs_l) = lon.to_radians().sin_cos();
    let (sn_p, cs_p) = lat.to_radians().sin_cos();
    [EARTH_M * cs_p * cs_l, EARTH_M * cs_p * sn_l, EARTH_M * sn_p]
}

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    let chord = a
        .iter()
        .zip(b)
        .map(|(a, b)| (a - b).powi(2))
        .sum::<f64>()
        .sqrt();
    2.0 * EARTH_M * (chord / (2.0 * EARTH_M)).clamp(0.0, 1.0).asin()
}

struct IndexedPoint {
    index: usize,
    p: [f64; 3],
}
impl RTreeObject for IndexedPoint {
    type Envelope = AABB<[f64; 3]>;
    fn envelope(&self) -> Self::Envelope {
        AABB::from_point(self.p)
    }
}
struct IndexedArea {
    index: usize,
    envelope: AABB<[f64; 2]>,
}
impl RTreeObject for IndexedArea {
    type Envelope = AABB<[f64; 2]>;
    fn envelope(&self) -> Self::Envelope {
        self.envelope
    }
}

fn compare(osm: &Place, ov: &Place, dist: Option<f64>, inside: bool) -> Option<(Evidence, bool)> {
    let category = match (osm.category, ov.category) {
        (Some(a), Some(b)) if a == b => CategoryEvidence::Compatible,
        (Some(_), Some(_)) => CategoryEvidence::Conflicting,
        _ => CategoryEvidence::Unknown,
    };
    let name = if names::exact(&osm.names, &ov.names) {
        NameEvidence::NormalizedExact
    } else if category == CategoryEvidence::Compatible
        && (inside || dist.is_some_and(|d| d <= FUZZY_M))
        && names::fuzzy(&osm.names, &ov.names)
    {
        NameEvidence::FuzzyReview
    } else {
        return None;
    };
    let strong = name == NameEvidence::NormalizedExact
        && category == CategoryEvidence::Compatible
        && dist.is_some_and(|d| d <= EXACT_AUTO_M)
        && osm.auto_eligible
        && ov.auto_eligible;
    Some((
        Evidence {
            name,
            category,
            point_distance_mm: dist.map(|d| (d * 1000.0).round() as u32),
            observed_inside_area: inside,
        },
        strong,
    ))
}

fn candidates(
    osm: &[Place],
    overture: &[Place],
    stats: &mut FusionStats,
) -> Result<Vec<Candidate>> {
    let point_tree = RTree::bulk_load(
        osm.iter()
            .enumerate()
            .filter_map(|(index, p)| {
                Some(IndexedPoint {
                    index,
                    p: ecef(p.position?),
                })
            })
            .collect(),
    );
    let area_tree = RTree::bulk_load(
        osm.iter()
            .enumerate()
            .filter_map(|(index, p)| {
                let r = p.polygon.as_ref()?.bounding_rect()?;
                Some(IndexedArea {
                    index,
                    envelope: AABB::from_corners([r.min().x, r.min().y], [r.max().x, r.max().y]),
                })
            })
            .collect(),
    );
    let mut out = Vec::new();
    for (oi, ov) in overture.iter().enumerate() {
        if ov.names.is_empty() {
            continue;
        }
        let pos = ov.position.context("overture place without point")?;
        let p = ecef(pos);
        let bbox = AABB::from_corners(p.map(|v| v - SEARCH_M), p.map(|v| v + SEARCH_M));
        let mut count = 0;
        let mut emit =
            |count: &mut usize, index: usize, dist: Option<f64>, inside: bool| -> Result<()> {
                *count += 1;
                ensure!(
                    *count <= MAX_NEIGHBORS,
                    "fusion neighborhood exceeds limit; use a smaller/cleaner source shard"
                );
                stats.spatial_candidates_examined += 1;
                ensure!(
                    stats.spatial_candidates_examined <= MAX_COMPARISONS,
                    "fusion comparison budget exceeded"
                );
                if let Some((evidence, strong)) = compare(&osm[index], ov, dist, inside) {
                    ensure!(
                        out.len() < MAX_EDGES,
                        "fusion evidence budget exceeded; partition catalog"
                    );
                    out.push(Candidate {
                        osm: index,
                        overture: oi,
                        evidence,
                        strong,
                    });
                }
                Ok(())
            };
        for item in point_tree.locate_in_envelope_intersecting(&bbox) {
            let d = distance(p, item.p);
            if d <= SEARCH_M {
                emit(&mut count, item.index, Some(d), false)?;
            } else {
                count += 1;
                ensure!(
                    count <= MAX_NEIGHBORS,
                    "fusion point neighborhood exceeds limit"
                );
            }
        }
        let query = AABB::from_point(pos);
        for item in area_tree.locate_in_envelope_intersecting(&query) {
            // Count envelope hits against budget even if polygon containment fails.
            let area = osm[item.index]
                .polygon
                .as_ref()
                .context("area index mismatch")?;
            if area.contains(&Point::new(pos[0], pos[1])) {
                emit(&mut count, item.index, None, true)?;
            } else {
                count += 1;
                ensure!(
                    count <= MAX_NEIGHBORS,
                    "fusion area neighborhood exceeds limit"
                );
            }
        }
    }
    out.sort_unstable_by_key(|e| (e.overture, e.osm));
    Ok(out)
}

fn resolve(
    osm: Vec<Place>,
    overture: Vec<Place>,
    candidates: Vec<Candidate>,
    stats: &mut FusionStats,
) -> (Vec<Entity>, Vec<Decision>) {
    let mut degrees_osm = vec![0usize; osm.len()];
    let mut degrees_ov = vec![0usize; overture.len()];
    for e in &candidates {
        degrees_osm[e.osm] += 1;
        degrees_ov[e.overture] += 1;
    }
    let mut links_osm = vec![false; osm.len()];
    let mut links_ov = vec![None; overture.len()];
    let mut decisions = Vec::with_capacity(candidates.len());
    stats.evidence_pairs = candidates.len();
    for e in candidates {
        let (o, v) = (&osm[e.osm], &overture[e.overture]);
        let reason = if e.evidence.observed_inside_area {
            "area_containment_review"
        } else if e.evidence.category == CategoryEvidence::Conflicting {
            "category_conflict"
        } else if e.evidence.category == CategoryEvidence::Unknown {
            "unknown_category"
        } else if e.evidence.name == NameEvidence::FuzzyReview {
            "fuzzy_name_review"
        } else if !o.auto_eligible || !v.auto_eligible {
            "source_quality_or_lifecycle"
        } else if !e.strong {
            "distance_review"
        } else if degrees_osm[e.osm] != 1 || degrees_ov[e.overture] != 1 {
            "ambiguous_competitors"
        } else {
            "mutual_unique_exact"
        };
        let accepted = reason == "mutual_unique_exact";
        if accepted {
            links_osm[e.osm] = true;
            links_ov[e.overture] = Some(o.source.source_identity.clone());
            stats.auto_linked_pairs += 1;
            *stats
                .category_links
                .entry(o.category.expect("matched category").into())
                .or_default() += 1;
        } else {
            stats.review_pairs += 1;
            *stats.review_reasons.entry(reason.into()).or_default() += 1;
        }
        decisions.push(Decision {
            osm_source_identity: o.source.source_identity.clone(),
            overture_source_identity: v.source.source_identity.clone(),
            evidence: e.evidence,
            decision: if accepted { "link" } else { "review" },
            reason,
        });
    }
    stats.osm_unlinked = osm.len() - stats.auto_linked_pairs;
    stats.overture_unlinked = overture.len() - stats.auto_linked_pairs;
    stats.unique_canonical_entities = osm.len() + overture.len() - stats.auto_linked_pairs;
    let entities = osm
        .into_iter()
        .enumerate()
        .map(|(i, p)| Entity {
            canonical_id: p.source.source_identity.clone(),
            source: p.source,
            category: p.category,
            resolution: if links_osm[i] {
                "linked_anchor"
            } else if degrees_osm[i] > 0 {
                "unlinked_review"
            } else {
                "unlinked"
            },
        })
        .chain(overture.into_iter().enumerate().map(|(i, p)| {
            let linked = links_ov[i].is_some();
            Entity {
                canonical_id: links_ov[i]
                    .take()
                    .unwrap_or_else(|| p.source.source_identity.clone()),
                source: p.source,
                category: p.category,
                resolution: if linked {
                    "linked_alias"
                } else if degrees_ov[i] > 0 {
                    "unlinked_review"
                } else {
                    "unlinked"
                },
            }
        }))
        .collect();
    (entities, decisions)
}

/// Write a private immutable identity/decision artifact. No partial overwrite,
/// no raw names, phones, addresses or coordinates duplicated into this overlay.
pub fn fuse(snapshot: &Snapshot, output: &Path) -> Result<FusionResult> {
    fuse_inner(snapshot, output, Policy::unconfigured())
}

/// Bind localized fusion and duplicate review to the corresponding graph policy.
pub fn fuse_with_policy(snapshot: &Snapshot, output: &Path, path: &Path) -> Result<FusionResult> {
    let policy = Policy::read(path, &snapshot.meta.manifest.region)?;
    fuse_inner(snapshot, output, policy)
}

fn fuse_inner(snapshot: &Snapshot, output: &Path, policy: Policy) -> Result<FusionResult> {
    ensure!(
        !output.exists(),
        "fusion output already exists; choose a new revision path"
    );
    let parent = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    ensure!(parent.is_dir(), "fusion output parent does not exist");
    let meta = &snapshot.meta;
    ensure!(
        meta.manifest.fingerprint()? == meta.manifest_sha256,
        "manifest fingerprint mismatch"
    );
    let contracts: BTreeMap<_, _> = meta
        .manifest
        .inputs
        .iter()
        .map(|i| (i.dataset.as_str(), (i.provider, i.theme.as_deref())))
        .collect();
    ensure!(
        contracts
            .values()
            .any(|(p, _)| *p == Provider::OpenStreetMap)
            && contracts
                .values()
                .any(|(p, t)| *p == Provider::Overture && *t == Some("places")),
        "fusion requires OSM and Overture places"
    );
    let mut inventory_by_dataset = BTreeMap::<String, Inventory>::new();
    let mut duplicates = duplicates::Index::default();
    let mut osm = Vec::new();
    let mut overture = Vec::new();
    let mut identities = BTreeSet::new();
    let mut hash = Sha256::new();
    hash.update(b"spector-map-records-v1\0");
    let mut total = 0u64;
    let mut area_vertices = 0usize;
    let mut name_bytes = 0usize;
    snapshot.for_each(|r| {
        r.validate()?;
        let bytes = serde_json::to_vec(&r)?;
        ensure!(
            bytes.len() <= crate::model::MAX_RECORD_BYTES,
            "record exceeds import limit"
        );
        hash.update((bytes.len() as u64).to_be_bytes());
        hash.update(&bytes);
        total += 1;
        let (provider, theme) = *contracts
            .get(r.dataset.as_str())
            .context("record without source contract")?;
        let d = inventory_by_dataset.entry(r.dataset.clone()).or_default();
        inventory(&r, d, provider);
        if provider == Provider::OpenStreetMap {
            duplicates.add(&r, policy.addresses)?;
        }
        if let Some(p) = make_place(snapshot, &r, provider, theme, d, &policy)? {
            area_vertices += p.polygon.as_ref().map_or(0, |p| p.exterior().0.len());
            name_bytes += p.names.iter().map(String::len).sum::<usize>();
            ensure!(
                area_vertices <= MAX_AREA_VERTICES && name_bytes <= MAX_NAME_BYTES,
                "fusion geometry/name budget exceeded; partition catalog"
            );
            ensure!(
                identities.insert(p.source.source_identity.clone()),
                "duplicate upstream place identity across source datasets"
            );
            let dest = if provider == Provider::OpenStreetMap {
                &mut osm
            } else {
                &mut overture
            };
            ensure!(
                dest.len() < MAX_FEATURES,
                "fusion feature budget exceeded; partition catalog"
            );
            dest.push(p);
        }
        Ok(())
    })?;
    let counts: BTreeMap<_, _> = inventory_by_dataset
        .iter()
        .map(|(k, v)| (k.clone(), v.records))
        .collect();
    ensure!(
        total == meta.stats.unique_records && counts == meta.stats.datasets,
        "fusion inventory mismatch"
    );
    let mut stats = FusionStats {
        osm_points: osm.iter().filter(|p| p.position.is_some()).count(),
        osm_review_areas: osm.iter().filter(|p| p.polygon.is_some()).count(),
        overture_points: overture.len(),
        ..Default::default()
    };
    let edges = candidates(&osm, &overture, &mut stats)?;
    let (entities, decisions) = resolve(osm, overture, edges, &mut stats);
    let (duplicate_stats, duplicate_reviews) = duplicates.finish();
    let normalized_records_sha256 = format!("{:x}", hash.finalize());
    let mut version_input = vec![
        ALGORITHM,
        &meta.manifest.region,
        &meta.manifest.release,
        &meta.manifest_sha256,
        &normalized_records_sha256,
    ];
    if let Some(pin) = &policy.fingerprint {
        version_input.push(pin);
    }
    let fusion_version_id = format!(
        "fusion-v1:{}",
        sha_hex(&serde_json::to_vec(&version_input)?)
    );
    let artifact = Artifact {
        report: FusionReport {
            schema_version: 1,
            algorithm: ALGORITHM,
            fusion_version_id,
            fusion_policy_sha256: policy.fingerprint,
            region: meta.manifest.region.clone(),
            release: meta.manifest.release.clone(),
            manifest_sha256: meta.manifest_sha256.clone(),
            normalized_records_sha256,
            input_records: total,
            source_manifest: meta.manifest.clone(),
            radius_m: SEARCH_M,
            auto_radius_m: EXACT_AUTO_M,
            fuzzy_radius_m: FUZZY_M,
            min_overture_confidence: MIN_CONFIDENCE,
            max_features_per_provider: MAX_FEATURES,
            max_evidence_pairs: MAX_EDGES,
            max_neighbors_per_query: MAX_NEIGHBORS,
            max_area_vertices: MAX_AREA_VERTICES,
            max_name_bytes: MAX_NAME_BYTES,
            max_spatial_comparisons: MAX_COMPARISONS,
            road_policy: "OSM topology source unchanged; Overture transportation, when supplied, remains an independent candidate",
            search_policy: "one identity per linked place; retain both source aliases and all unlinked sources; no automatic attribute overwrite",
            visual_policy: "retain original geometry and source-specific attribution; containment is review-only",
            geometry_policy: "point-point links only; simple named OSM areas review-only; structured address and building topology duplicate groups are review-only",
            redistribution_policy: "private overlay; retaining all source licenses and attribution; external distribution requires separate license review",
            inventory: inventory_by_dataset,
            stats,
            duplicate_stats,
        },
        entities,
        decisions,
        duplicate_reviews,
    };
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    {
        let mut w = BufWriter::new(temp.as_file_mut());
        serde_json::to_writer(&mut w, &artifact)?;
        w.write_all(b"\n")?;
        w.flush()?;
    }
    temp.as_file().sync_all()?;
    let mut reader = File::open(temp.path())?;
    let mut digest = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut nbytes = 0u64;
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        digest.update(&buf[..n]);
        nbytes += n as u64;
    }
    drop(reader);
    temp.persist_noclobber(output)
        .map_err(|e| e.error)
        .context("publish fusion artifact without replacement")?;
    // Sync directory metadata on Unix for crash-resilient publication.
    #[cfg(unix)]
    File::open(parent)?.sync_all()?;
    Ok(FusionResult {
        artifact_sha256: format!("{:x}", digest.finalize()),
        artifact_bytes: nbytes,
        report: artifact.report,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(id: &str, name: &str, cat: Option<&'static str>, lon: f64, eligible: bool) -> Place {
        Place {
            source: SourceRef {
                dataset: "fixture".into(),
                kind: "node".into(),
                id: id.into(),
                version: Some(1),
                source_identity: id.into(),
            },
            names: vec![names::normalize(name)],
            category: cat,
            position: Some([lon, 24.7]),
            polygon: None,
            auto_eligible: eligible,
        }
    }
    fn run(o: Vec<Place>, v: Vec<Place>) -> (FusionStats, Vec<Entity>, Vec<Decision>) {
        let mut stats = FusionStats::default();
        let c = candidates(&o, &v, &mut stats).unwrap();
        let (entities, decisions) = resolve(o, v, c, &mut stats);
        (stats, entities, decisions)
    }
    #[test]
    fn localized_names_are_evidence_only_for_unique_non_generic_pairs() {
        let policy = Policy::unconfigured();
        let localized = |id: &str, osm: bool, props: serde_json::Value| {
            let mut place = p(id, "", Some("hotel"), 46.7, true);
            let record = Record {
                dataset: "fixture".into(),
                kind: if osm { "node" } else { "place" }.into(),
                id: id.into(),
                version: Some(1),
                geometry: None,
                properties: props.as_object().unwrap().clone(),
                references: vec![],
            };
            place.names = names::names(&record, osm, &policy);
            place
        };
        use serde_json::json;
        let source = || {
            localized(
                "osm",
                true,
                json!({"name:uz":"Yulduz Mehmonxonasi","name:ru":"Отель Звезда","official_name:uz-Cyrl":"Юлдуз меҳмонхонаси"}),
            )
        };
        let target = |id: &str, value| localized(id, false, json!({"names":value}));
        for values in [
            json!({"primary":"Yulduz Mehmonxonasi"}),
            json!({"common":{"uz-Latn":"Yulduz Mehmonxonasi"}}),
            json!({"common":[["uz","Yulduz Mehmonxonasi"]]}),
            json!({"common":[{"key":"ru","value":"Отель Звезда"}]}),
            json!({"common":{"uz-Cyrl":"Юлдуз меҳмонхонаси"}}),
        ] {
            let (s, e, _) = run(vec![source()], vec![target("ov", values.clone())]);
            assert_eq!(s.auto_linked_pairs, 1);
            assert_eq!(e[1].canonical_id, e[0].canonical_id);
            let (s, _, _) = run(
                vec![source()],
                vec![target("ov", values.clone()), target("ov2", values)],
            );
            assert_eq!(s.auto_linked_pairs, 0);
            assert_eq!(s.review_pairs, 2);
        }
        for label in ["Mehmonxona", "МЕҲМОНХОНА", "Гостиница", "Отель"] {
            let (s, _, _) = run(
                vec![localized("osm", true, json!({"name":label}))],
                vec![target("ov", json!({"primary":label}))],
            );
            assert_eq!(s.auto_linked_pairs, 0);
        }
    }

    #[test]
    fn exact_arabic_unique_links_and_keeps_both_sources() {
        let (s, e, d) = run(
            vec![p("osm", "مَسْجد الإمام", Some("mosque"), 46.7, true)],
            vec![p("ov", "مسجد الامام", Some("mosque"), 46.7001, true)],
        );
        assert_eq!(s.auto_linked_pairs, 1);
        assert_eq!(s.unique_canonical_entities, 1);
        assert_eq!(e.len(), 2);
        assert_eq!(e[0].canonical_id, e[1].canonical_id);
        assert_eq!(e[1].resolution, "linked_alias");
        assert_eq!(d[0].reason, "mutual_unique_exact");
    }
    #[test]
    fn competitors_in_either_direction_never_link() {
        let a = || p("osm1", "King cafe", Some("cafe"), 46.7, true);
        let b = || p("osm2", "King cafe", Some("cafe"), 46.7004, true);
        let c = || p("ov1", "King cafe", Some("cafe"), 46.7001, true);
        let d = || p("ov2", "King cafe", Some("cafe"), 46.7003, true);
        for (o, v) in [(vec![a(), b()], vec![c()]), (vec![a()], vec![c(), d()])] {
            let (s, _, d) = run(o, v);
            assert_eq!(s.auto_linked_pairs, 0);
            assert_eq!(d.len(), 2);
            assert!(d.iter().any(|d| d.reason == "ambiguous_competitors"));
        }
    }
    #[test]
    fn distance_confidence_fuzzy_and_categories_are_not_identity() {
        for (name, cat, lon, eligible, reason) in [
            (
                "King Fahd Pharmacy",
                Some("hospital"),
                46.7001,
                true,
                "category_conflict",
            ),
            (
                "King Fahd Pharmacy",
                None,
                46.7001,
                true,
                "unknown_category",
            ),
            (
                "King Fahd Pharmacy",
                Some("pharmacy"),
                46.7001,
                false,
                "source_quality_or_lifecycle",
            ),
            (
                "King Fahd Pharmac",
                Some("pharmacy"),
                46.7001,
                true,
                "fuzzy_name_review",
            ),
            (
                "King Fahd Pharmacy",
                Some("pharmacy"),
                46.7007,
                true,
                "distance_review",
            ),
        ] {
            let (s, _, d) = run(
                vec![p("osm", "King Fahd Pharmacy", Some("pharmacy"), 46.7, true)],
                vec![p("ov", name, cat, lon, eligible)],
            );
            assert_eq!(s.auto_linked_pairs, 0);
            assert_eq!(d[0].reason, reason);
        }
        let (s, _, d) = run(
            vec![p("osm", "King Fahd Pharmacy", Some("pharmacy"), 46.7, true)],
            vec![p("ov", "King Fahd Pharmacy", Some("pharmacy"), 46.8, true)],
        );
        assert_eq!(s.auto_linked_pairs, 0);
        assert!(d.is_empty());
    }
    #[test]
    fn area_containment_blocks_auto_when_competing() {
        let mut area = p("area", "King Cafe", Some("cafe"), 46.7, false);
        area.position = None;
        area.polygon = Some(Polygon::new(
            LineString::from(vec![
                (46.699, 24.699),
                (46.701, 24.699),
                (46.701, 24.701),
                (46.699, 24.701),
                (46.699, 24.699),
            ]),
            vec![],
        ));
        let (s, _, d) = run(
            vec![p("osm", "King Cafe", Some("cafe"), 46.7, true), area],
            vec![p("ov", "King Cafe", Some("cafe"), 46.7001, true)],
        );
        assert_eq!(s.auto_linked_pairs, 0);
        assert_eq!(s.review_pairs, 2);
        assert!(d
            .iter()
            .any(|d| d.evidence.observed_inside_area && d.reason == "area_containment_review"));
    }
    #[test]
    fn dense_input_fails_closed() {
        let o = (0..=MAX_NEIGHBORS)
            .map(|i| p(&format!("osm{i}"), "same store", Some("cafe"), 46.7, true))
            .collect::<Vec<_>>();
        assert!(candidates(
            &o,
            &[p("ov", "same store", Some("cafe"), 46.7, true)],
            &mut FusionStats::default()
        )
        .is_err());
    }
    #[test]
    fn spherical_distance_handles_antimeridian() {
        let d = distance(ecef([179.9999, 0.0]), ecef([-179.9999, 0.0]));
        assert!((d - 22.24).abs() < 0.1);
    }
    #[test]
    fn stable_identity_ignores_dataset_and_version_but_not_type() {
        let mut r = Record {
            dataset: "osm-a".into(),
            kind: "node".into(),
            id: "42".into(),
            version: Some(1),
            geometry: None,
            properties: Default::default(),
            references: vec![],
        };
        let a = source_ref(&r, Provider::OpenStreetMap).source_identity;
        r.dataset = "osm-b".into();
        r.version = Some(2);
        assert_eq!(a, source_ref(&r, Provider::OpenStreetMap).source_identity);
        assert_ne!(a, source_ref(&r, Provider::Overture).source_identity);
        r.kind = "way".into();
        assert_ne!(a, source_ref(&r, Provider::OpenStreetMap).source_identity);
    }
}
