//! MAPS-06: separately pinned pedestrian/access evidence. Ground-level,
//! explicit OSM topology only; no geometric connection across roads/levels.
use crate::{
    model::{Artifact, Category, GeometryKind, Place, WalkingEvidence},
    storage,
};
use anyhow::{ensure, Context, Result};
use petgraph::{algo::dijkstra, graphmap::DiGraphMap};
use rstar::{RTree, AABB};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use spector_map_data::{
    model::{Provider, Record},
    Snapshot,
};
use spector_road_graph::{
    model::{Coordinate, Provenance},
    RoadGraph,
};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fs::File,
    io::{BufReader, BufWriter, Write},
    path::Path,
};
const PROFILE: &str = "saudi-pickup-access-v1";
const MAX_FILE: u64 = 128 * 1024 * 1024;
const MAX_NODES: usize = 500_000;
const MAX_EDGES: usize = 1_500_000;
const MAX_SITE_LINKS: usize = 40_000;
const MAX_LOCAL: usize = 4096;
const WALK_RADIUS: f64 = 850.;
const MAX_WALK_CM: u32 = 80_000;
const ANCHOR_M: f64 = 12.;
type Tags = Map<String, Value>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    MainEntrance,
    Entrance,
    TaxiStand,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WalkNode {
    pub osm_id: i64,
    pub coordinate: Coordinate,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WalkEdge {
    pub from: u32,
    pub to: u32,
    pub way: i64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub osm_id: i64,
    pub coordinate: Coordinate,
    pub kind: EntryKind,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Site {
    pub place_id: String,
    pub category: Category,
    pub entrances: Vec<i64>,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stats {
    pub eligible_walk_ways: usize,
    pub rejected_walk_ways: usize,
    pub missing_or_blocked_segments: usize,
    pub walk_nodes: usize,
    pub directed_walk_edges: usize,
    pub entrances: usize,
    pub taxi_stands: usize,
    pub restricted_nodes: usize,
    pub restricted_road_ways: usize,
    pub linked_sites: usize,
    pub shared_road_walk_nodes: usize,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccessArtifact {
    pub profile: String,
    pub source: Provenance,
    pub graph_sha256: String,
    pub gazetteer_sha256: String,
    pub bounds: [f64; 4],
    pub nodes: Vec<WalkNode>,
    pub edges: Vec<WalkEdge>,
    pub entries: Vec<Entry>,
    pub blocked: Vec<WalkNode>,
    pub restricted_ways: Vec<i64>,
    pub sites: Vec<Site>,
    pub stats: Stats,
}
fn tag<'a>(t: &'a Tags, key: &str) -> Option<&'a str> {
    t.get(key).and_then(Value::as_str)
}
fn profile(g: &RoadGraph) -> &'static str {
    if g.region().is_legacy() {
        PROFILE
    } else {
        "regional-pickup-access-v2"
    }
}
fn valid_bounds(g: &RoadGraph, b: [f64; 4]) -> bool {
    b.iter().all(|x| x.is_finite())
        && b[0] < b[2]
        && b[1] < b[3]
        && Coordinate::new(b[0], b[1]).is_ok_and(|c| g.region().graph_contains(c))
        && Coordinate::new(b[2], b[3]).is_ok_and(|c| g.region().graph_contains(c))
}
pub fn in_bounds(b: [f64; 4], c: Coordinate) -> bool {
    c.validate().is_ok() && (b[0]..=b[2]).contains(&c.lon) && (b[1]..=b[3]).contains(&c.lat)
}
fn point(r: &Record) -> Option<Coordinate> {
    let a = r.geometry.as_ref()?.get("coordinates")?.as_array()?;
    Coordinate::new(a.first()?.as_f64()?, a.get(1)?.as_f64()?).ok()
}
fn ground(t: &Tags) -> bool {
    ["level", "layer"]
        .iter()
        .all(|k| tag(t, k).is_none_or(|x| x == "0"))
        && ["bridge", "tunnel", "indoor"]
            .iter()
            .all(|k| tag(t, k).is_none_or(|x| x == "no"))
        && tag(t, "location").is_none_or(|x| matches!(x, "surface" | "outdoor"))
}
fn public_access(t: &Tags) -> bool {
    // Conservative: conditional and unrecognized restrictions are not interpreted as permissive.
    ["access", "foot"]
        .iter()
        .all(|key| tag(t, key).is_none_or(|v| matches!(v, "yes" | "designated" | "permissive")))
        && !t.keys().any(|k| {
            (k.starts_with("access:") || k.starts_with("foot:")) && k.contains("conditional")
        })
        && tag(t, "opening_hours").is_none()
        && tag(t, "locked").is_none_or(|v| v == "no")
}
fn walk_type(t: &Tags) -> bool {
    matches!(
        tag(t, "highway"),
        Some("footway" | "pedestrian" | "path" | "steps")
    ) && (tag(t, "highway") != Some("path")
        || matches!(tag(t, "foot"), Some("yes" | "designated" | "permissive")))
}
fn walk_allowed(t: &Tags) -> bool {
    walk_type(t)
        && ground(t)
        && public_access(t)
        && !matches!(tag(t, "area"), Some("yes"))
        && tag(t, "construction").is_none_or(|x| x == "no")
        && tag(t, "disused").is_none_or(|x| x == "no")
        && tag(t, "conveying").is_none_or(|x| x == "no")
        && tag(t, "oneway:foot").is_none_or(|x| matches!(x, "yes" | "1" | "-1" | "no" | "0"))
}
fn entry_kind(t: &Tags) -> Option<EntryKind> {
    if !ground(t) || !public_access(t) || tag(t, "barrier").is_some() {
        return None;
    }
    if tag(t, "amenity") == Some("taxi") {
        return Some(EntryKind::TaxiStand);
    }
    match tag(t, "entrance") {
        Some("main") => Some(EntryKind::MainEntrance),
        Some("yes") => Some(EntryKind::Entrance),
        _ => None,
    }
}
fn walking_barrier(t: &Tags) -> bool {
    !ground(t)
        || !public_access(t)
        || matches!(
            tag(t, "entrance"),
            Some("exit" | "emergency" | "service" | "private" | "no")
        )
        || tag(t, "barrier").is_some_and(|b| {
            !(b == "no"
                || matches!(b, "gate" | "lift_gate" | "swing_gate" | "bollard")
                    && matches!(tag(t, "foot"), Some("yes" | "designated" | "permissive")))
        })
}
fn pickup_hazard(t: &Tags) -> bool {
    walking_barrier(t)
        || tag(t, "barrier").is_some_and(|v| v != "no")
        || matches!(
            tag(t, "highway"),
            Some("traffic_signals" | "crossing" | "stop" | "give_way" | "motorway_junction")
        )
        || matches!(tag(t, "railway"), Some("level_crossing" | "crossing"))
        || tag(t, "crossing").is_some_and(|v| v != "no")
}
fn road_restricted(t: &Tags) -> bool {
    !ground(t)
        || !public_access(t)
        || ["vehicle", "motor_vehicle", "motorcar", "taxi"]
            .iter()
            .any(|k| tag(t, k).is_some_and(|v| !matches!(v, "yes" | "designated" | "permissive")))
        || t.iter().any(|(k, v)| {
            let relevant = [
                "access",
                "vehicle",
                "motor_vehicle",
                "motorcar",
                "taxi",
                "parking",
                "stopping",
            ]
            .iter()
            .any(|p| k == p || k.starts_with(&format!("{p}:")));
            relevant
                && (k.contains("conditional")
                    || v.as_str().is_some_and(|x| {
                        x.split(';').any(|s| {
                            matches!(
                                s.trim(),
                                "no" | "private"
                                    | "customers"
                                    | "permit"
                                    | "delivery"
                                    | "destination"
                                    | "no_stopping"
                                    | "no_parking"
                                    | "restricted"
                            )
                        })
                    }))
        })
}
fn eligible_site(place: &Place) -> bool {
    // The gazetteer distinguishes validated area interiors from independent
    // address nodes and relation labels. A label does not establish a footprint.
    if place.category == Category::Address {
        return (place.id.starts_with("way:") || place.id.starts_with("relation:"))
            && place.geometry_kind == GeometryKind::AreaInteriorPoint
            && (place.address.building_number.is_some() || place.address.full.is_some());
    }
    matches!(
        place.category,
        Category::Airport
            | Category::Hotel
            | Category::Hospital
            | Category::Shopping
            | Category::Worship
            | Category::Transport
    )
}
fn address_outline(t: &Tags) -> bool {
    ground(t)
        && public_access(t)
        && tag(t, "barrier").is_none_or(|v| v == "no")
        && tag(t, "addr:interpolation").is_none()
}
fn site_way(t: &Tags, place: &Place) -> bool {
    if place.category == Category::Address {
        // addr:* may describe a plot or an interpolation. Require a building
        // outline and use only entrances in its own outer node references.
        return eligible_site(place)
            && tag(t, "addr:housenumber").map(str::trim)
                == place.address.building_number.as_deref()
            && tag(t, "addr:full").map(str::trim) == place.address.full.as_deref()
            && address_outline(t)
            && tag(t, "type").is_none_or(|v| v == "multipolygon")
            && tag(t, "building").is_some_and(|v| {
                !matches!(
                    v.trim(),
                    "" | "no" | "construction" | "disused" | "abandoned" | "ruins" | "roof"
                )
            });
    }
    if place.category == Category::Airport {
        return tag(t, "aeroway") == Some("terminal");
    }
    tag(t, "building").is_some_and(|x| x != "no")
        || ["amenity", "shop", "tourism", "railway", "healthcare"]
            .iter()
            .any(|k| tag(t, k).is_some())
}
#[derive(Clone)]
struct SourceNode {
    coordinate: Coordinate,
    walk_block: bool,
}
struct RawWay {
    id: i64,
    refs: Vec<i64>,
    direction: i8,
}
fn refs(r: &Record) -> Vec<i64> {
    r.references
        .iter()
        .filter(|x| x.kind == "node")
        .filter_map(|x| x.id.parse().ok())
        .collect()
}
pub fn build(
    snapshot: &Snapshot,
    a: &Artifact,
    g: &RoadGraph,
    bounds: [f64; 4],
) -> Result<AccessArtifact> {
    ensure!(
        !g.region().motorcar(),
        "taxi access requires a taxi graph profile"
    );
    storage::validate(a)?;
    ensure!(valid_bounds(g, bounds), "invalid regional access extent");
    ensure!(
        snapshot.meta.manifest_sha256 == a.source.manifest_sha256
            && g.artifact().source == a.source
            && g.region().policy() == a.region_policy.as_ref()
            && a.graph_sha256 == g.fingerprint(),
        "catalog, graph and gazetteer mismatch"
    );
    ensure!(
        snapshot
            .meta
            .manifest
            .inputs
            .iter()
            .any(|i| i.dataset == a.source.dataset
                && i.provider == Provider::OpenStreetMap
                && i.license == "ODbL-1.0"),
        "OSM source required"
    );
    let graph_ways: HashSet<_> = g.artifact().edges.iter().map(|e| e.osm_way).collect();
    let site_places: HashMap<_, _> = a
        .places
        .iter()
        .filter(|p| eligible_site(p) && in_bounds(bounds, p.coordinate))
        .map(|p| (p.id.as_str(), p))
        .collect();
    let mut coords = HashMap::new();
    let mut entries = BTreeMap::new();
    let mut blocked = BTreeMap::new();
    let mut ways = Vec::new();
    let mut refs_count = 0usize;
    let mut site_refs_count = 0usize;
    let mut restricted = BTreeSet::new();
    // Candidate sites are bounded by the gazetteer and the reference budget.
    // MAX_SITE_LINKS applies to actual links after removing empty outlines.
    let mut sites: BTreeMap<String, (Category, Vec<i64>)> = BTreeMap::new();
    let mut stats = Stats::default();
    snapshot.for_each_dataset(&a.source.dataset, |r| {
        let id: i64 = r.id.parse().context("invalid OSM identity")?;
        match r.kind.as_str() {
            "node" => {
                if let Some(c) = point(&r).filter(|c| g.contains(*c) && in_bounds(bounds, *c)) {
                    ensure!(
                        coords.len() < g.region().source_node_limit(),
                        "partition access source"
                    );
                    coords.insert(
                        id,
                        SourceNode {
                            coordinate: c,
                            walk_block: walking_barrier(&r.properties),
                        },
                    );
                    if let Some(kind) = entry_kind(&r.properties) {
                        entries.insert(
                            id,
                            Entry {
                                osm_id: id,
                                coordinate: c,
                                kind,
                            },
                        );
                    }
                    if pickup_hazard(&r.properties) {
                        blocked.insert(
                            id,
                            WalkNode {
                                osm_id: id,
                                coordinate: c,
                            },
                        );
                    }
                }
            }
            "way" => {
                if graph_ways.contains(&id) && road_restricted(&r.properties) {
                    restricted.insert(id);
                }
                if walk_type(&r.properties) {
                    if walk_allowed(&r.properties) {
                        let rr = refs(&r);
                        ensure!(
                            rr.len() == r.references.len(),
                            "invalid pedestrian way refs"
                        );
                        refs_count += rr.len();
                        ensure!(refs_count <= MAX_EDGES, "access path reference budget");
                        let direction = match tag(&r.properties, "oneway:foot") {
                            Some("yes" | "1") => 1,
                            Some("-1") => -1,
                            _ => 0,
                        };
                        ways.push(RawWay {
                            id,
                            refs: rr,
                            direction,
                        });
                        stats.eligible_walk_ways += 1;
                    } else {
                        stats.rejected_walk_ways += 1;
                    }
                }
                let key = format!("way:{id}");
                if let Some(place) = site_places
                    .get(key.as_str())
                    .filter(|p| site_way(&r.properties, p))
                {
                    let rr = refs(&r);
                    site_refs_count += rr.len();
                    ensure!(
                        rr.len() <= 50_000 && site_refs_count <= MAX_EDGES,
                        "site reference budget"
                    );
                    sites.insert(key, (place.category, rr));
                }
            }
            "relation" => {
                let key = format!("relation:{id}");
                if let Some(place) = site_places
                    .get(key.as_str())
                    .filter(|p| site_way(&r.properties, p))
                {
                    // Exact outer membership. No proximity-based entrance-to-building association.
                    let mut rr = Vec::new();
                    for m in r
                        .references
                        .iter()
                        .filter(|m| m.kind == "way" && m.role.as_deref() == Some("outer"))
                    {
                        let Some(w) = snapshot.get(&a.source.dataset, "way", &m.id)? else {
                            if place.category == Category::Address {
                                return Ok(());
                            }
                            continue;
                        };
                        // An outer member can carry a restriction of its own.
                        if place.category == Category::Address && !address_outline(&w.properties) {
                            return Ok(());
                        }
                        rr.extend(refs(&w));
                        ensure!(rr.len() <= 50_000, "site reference budget");
                    }
                    site_refs_count += rr.len();
                    ensure!(site_refs_count <= MAX_EDGES, "site reference budget");
                    sites.insert(key, (place.category, rr));
                }
            }
            _ => {}
        }
        Ok(())
    })?;
    let mut raw_edges = BTreeSet::new();
    let mut used = BTreeSet::new();
    for w in ways {
        for r in w.refs.windows(2) {
            let (x, y) = (r[0], r[1]);
            let (Some(a), Some(b)) = (coords.get(&x), coords.get(&y)) else {
                stats.missing_or_blocked_segments += 1;
                continue;
            };
            if a.walk_block || b.walk_block || x == y || a.coordinate.distance_m(b.coordinate) < 0.1
            {
                stats.missing_or_blocked_segments += 1;
                continue;
            }
            used.extend([x, y]);
            if w.direction >= 0 {
                raw_edges.insert((x, y, w.id));
            }
            if w.direction <= 0 {
                raw_edges.insert((y, x, w.id));
            }
            ensure!(
                raw_edges.len() <= MAX_EDGES && used.len() <= MAX_NODES,
                "partition pedestrian graph"
            );
        }
    }
    let nodes: Vec<_> = used
        .into_iter()
        .map(|id| WalkNode {
            osm_id: id,
            coordinate: coords[&id].coordinate,
        })
        .collect();
    let index: HashMap<_, _> = nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.osm_id, i as u32))
        .collect();
    let edges: Vec<_> = raw_edges
        .into_iter()
        .map(|(f, t, way)| WalkEdge {
            from: index[&f],
            to: index[&t],
            way,
        })
        .collect();
    let sites: Vec<_> = sites
        .into_iter()
        .filter_map(|(id, (category, rr))| {
            let entrances: BTreeSet<_> = rr
                .into_iter()
                .filter(|id| {
                    entries
                        .get(id)
                        .is_some_and(|e| e.kind != EntryKind::TaxiStand)
                })
                .collect();
            (!entrances.is_empty()).then(|| Site {
                place_id: id,
                category,
                entrances: entrances.into_iter().collect(),
            })
        })
        .collect();
    stats.walk_nodes = nodes.len();
    stats.directed_walk_edges = edges.len();
    stats.entrances = entries
        .values()
        .filter(|e| e.kind != EntryKind::TaxiStand)
        .count();
    stats.taxi_stands = entries.len() - stats.entrances;
    stats.restricted_nodes = blocked.len();
    stats.restricted_road_ways = restricted.len();
    stats.linked_sites = sites.len();
    stats.shared_road_walk_nodes = nodes
        .iter()
        .filter(|n| {
            g.node_index(n.osm_id).is_some_and(|i| {
                g.artifact().nodes[i as usize]
                    .coordinate
                    .distance_m(n.coordinate)
                    < 0.1
            })
        })
        .count();
    let result = AccessArtifact {
        profile: profile(g).into(),
        source: a.source.clone(),
        graph_sha256: a.graph_sha256.clone(),
        gazetteer_sha256: storage::fingerprint(a)?,
        bounds,
        nodes,
        edges,
        entries: entries.into_values().collect(),
        blocked: blocked.into_values().collect(),
        restricted_ways: restricted.into_iter().collect(),
        sites,
        stats,
    };
    result.validate(a, g)?;
    Ok(result)
}
impl AccessArtifact {
    pub fn validate(&self, a: &Artifact, g: &RoadGraph) -> Result<()> {
        ensure!(
            !g.region().motorcar()
                && self.profile == profile(g)
                && g.region().policy() == a.region_policy.as_ref()
                && self.source == a.source
                && self.source == g.artifact().source
                && self.graph_sha256 == a.graph_sha256
                && self.graph_sha256 == g.fingerprint()
                && self.gazetteer_sha256 == storage::fingerprint(a)?
                && valid_bounds(g, self.bounds),
            "access provenance mismatch"
        );
        ensure!(
            self.nodes.len() <= MAX_NODES
                && self.edges.len() <= MAX_EDGES
                && self.entries.len() <= MAX_NODES
                && self.blocked.len() <= MAX_NODES
                && self.sites.len() <= MAX_SITE_LINKS
                && self.restricted_ways.len() <= 300_000,
            "access artifact budget"
        );
        ensure!(
            self.nodes.windows(2).all(|w| w[0].osm_id < w[1].osm_id)
                && self.edges.windows(2).all(|w| w[0] < w[1])
                && self.entries.windows(2).all(|w| w[0].osm_id < w[1].osm_id)
                && self.blocked.windows(2).all(|w| w[0].osm_id < w[1].osm_id)
                && self.restricted_ways.windows(2).all(|w| w[0] < w[1])
                && self.sites.windows(2).all(|w| w[0].place_id < w[1].place_id),
            "access IDs not ordered/unique"
        );
        for n in self.nodes.iter().chain(&self.blocked) {
            ensure!(
                g.contains(n.coordinate) && in_bounds(self.bounds, n.coordinate),
                "invalid access node"
            );
        }
        for n in &self.entries {
            ensure!(
                g.contains(n.coordinate) && in_bounds(self.bounds, n.coordinate),
                "invalid entrance coordinate"
            );
        }
        for e in &self.edges {
            ensure!(
                e.from != e.to
                    && (e.from as usize) < self.nodes.len()
                    && (e.to as usize) < self.nodes.len(),
                "invalid walk edge"
            );
            ensure!(
                self.nodes[e.from as usize]
                    .coordinate
                    .distance_m(self.nodes[e.to as usize].coordinate)
                    >= 0.1,
                "degenerate walk edge"
            );
        }
        let graph_ways: HashSet<_> = g.artifact().edges.iter().map(|e| e.osm_way).collect();
        ensure!(
            self.restricted_ways
                .iter()
                .all(|id| graph_ways.contains(id)),
            "unknown restricted road"
        );
        for p in a.places.iter().filter(|p| p.pickup_evidence) {
            if let Some(id) =
                p.id.strip_prefix("node:")
                    .and_then(|v| v.parse::<i64>().ok())
            {
                if let Ok(i) = self.entries.binary_search_by_key(&id, |e| e.osm_id) {
                    ensure!(
                        self.entries[i].coordinate.distance_m(p.coordinate) <= 0.1,
                        "access entry differs from gazetteer position"
                    );
                }
            }
        }
        let places: HashMap<_, _> = a
            .places
            .iter()
            .filter(|p| eligible_site(p) && in_bounds(self.bounds, p.coordinate))
            .map(|p| (&p.id, p.category))
            .collect();
        ensure!(
            self.sites.iter().map(|s| s.entrances.len()).sum::<usize>() <= MAX_SITE_LINKS,
            "site link count exceeds budget"
        );
        for s in &self.sites {
            ensure!(
                places.get(&s.place_id) == Some(&s.category)
                    && !s.entrances.is_empty()
                    && s.entrances.len() <= 4096
                    && s.entrances.windows(2).all(|w| w[0] < w[1]),
                "invalid site link"
            );
            ensure!(
                s.entrances.iter().all(|id| self
                    .entries
                    .binary_search_by_key(id, |e| e.osm_id)
                    .is_ok_and(|i| self.entries[i].kind != EntryKind::TaxiStand)),
                "unknown site entrance"
            );
        }
        ensure!(
            self.stats.walk_nodes == self.nodes.len()
                && self.stats.directed_walk_edges == self.edges.len()
                && self.stats.linked_sites == self.sites.len()
                && self.stats.restricted_nodes == self.blocked.len()
                && self.stats.restricted_road_ways == self.restricted_ways.len()
                && self.stats.entrances + self.stats.taxi_stands == self.entries.len(),
            "access counts mismatch"
        );
        Ok(())
    }
}
pub fn save(data: &AccessArtifact, a: &Artifact, g: &RoadGraph, path: &Path) -> Result<String> {
    data.validate(a, g)?;
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent)?;
    let mut f = tempfile::NamedTempFile::new_in(parent)?;
    {
        let mut w = BufWriter::new(f.as_file_mut());
        serde_json::to_writer(&mut w, data)?;
        w.flush()?;
    }
    ensure!(
        f.as_file().metadata()?.len() <= MAX_FILE,
        "access file too large"
    );
    let sha = crate::fusion::file_sha256(f.as_file_mut())?;
    f.as_file().sync_all()?;
    f.persist_noclobber(path).map_err(|e| e.error)?;
    #[cfg(unix)]
    File::open(parent)?.sync_all()?;
    Ok(sha)
}
pub fn load(path: &Path, sha: &str, a: &Artifact, g: &RoadGraph) -> Result<AccessIndex> {
    let mut f = File::open(path)?;
    ensure!(
        crate::fusion::is_sha(sha)
            && f.metadata()?.len() <= MAX_FILE
            && crate::fusion::file_sha256(&mut f)? == sha,
        "access file size/checksum mismatch"
    );
    let data: AccessArtifact = serde_json::from_reader(BufReader::new(f))?;
    data.validate(a, g)?;
    AccessIndex::new(data, sha.to_owned(), g)
}
#[derive(Clone, Copy)]
struct Spatial {
    index: u32,
    point: [f64; 2],
}
impl rstar::RTreeObject for Spatial {
    type Envelope = AABB<[f64; 2]>;
    fn envelope(&self) -> Self::Envelope {
        AABB::from_point(self.point)
    }
}
pub struct AccessIndex {
    pub(crate) data: AccessArtifact,
    sha: String,
    walk: RTree<Spatial>,
    blocked: RTree<Spatial>,
    adjacency: Vec<Vec<(u32, u32)>>,
    reverse: Vec<Vec<(u32, u32)>>,
    node_ids: HashMap<i64, u32>,
    site_ids: HashMap<i64, Vec<String>>,
    junctions: HashSet<u32>,
}
fn tree(nodes: &[WalkNode]) -> RTree<Spatial> {
    RTree::bulk_load(
        nodes
            .iter()
            .enumerate()
            .map(|(i, n)| Spatial {
                index: i as u32,
                point: [n.coordinate.lon, n.coordinate.lat],
            })
            .collect(),
    )
}
fn envelope(c: Coordinate, r: f64) -> AABB<[f64; 2]> {
    let dy = r / 100_000.;
    let dx = dy / (c.lat.abs() + dy).to_radians().cos();
    AABB::from_corners([c.lon - dx, c.lat - dy], [c.lon + dx, c.lat + dy])
}
impl AccessIndex {
    fn new(data: AccessArtifact, sha: String, g: &RoadGraph) -> Result<Self> {
        let walk = tree(&data.nodes);
        let blocked = tree(&data.blocked);
        let node_ids = data
            .nodes
            .iter()
            .enumerate()
            .map(|(i, n)| (n.osm_id, i as u32))
            .collect();
        let mut adjacency = vec![Vec::new(); data.nodes.len()];
        let mut reverse = vec![Vec::new(); data.nodes.len()];
        for e in &data.edges {
            let cm = (data.nodes[e.from as usize]
                .coordinate
                .distance_m(data.nodes[e.to as usize].coordinate)
                * 100.)
                .ceil()
                .clamp(1., f64::from(u32::MAX / 4)) as u32;
            adjacency[e.from as usize].push((e.to, cm));
            reverse[e.to as usize].push((e.from, cm));
        }
        let mut site_ids: HashMap<i64, Vec<String>> = HashMap::new();
        for s in &data.sites {
            for id in &s.entrances {
                site_ids.entry(*id).or_default().push(s.place_id.clone());
            }
        }
        // Count physical neighboring segments, not opposite directed duplicates.
        let mut physical = HashSet::new();
        let mut degree = vec![0u32; g.artifact().nodes.len()];
        for e in &g.artifact().edges {
            let pair = (e.from.min(e.to), e.from.max(e.to));
            if physical.insert(pair) {
                degree[e.from as usize] += 1;
                degree[e.to as usize] += 1;
            }
        }
        let junctions = degree
            .into_iter()
            .enumerate()
            .filter_map(|(i, d)| (d >= 3).then_some(i as u32))
            .collect();
        Ok(Self {
            data,
            sha,
            walk,
            blocked,
            adjacency,
            reverse,
            node_ids,
            site_ids,
            junctions,
        })
    }
    pub fn sha256(&self) -> &str {
        &self.sha
    }
    pub fn data(&self) -> &AccessArtifact {
        &self.data
    }
    pub(crate) fn entry(&self, id: i64) -> Option<&Entry> {
        self.data
            .entries
            .binary_search_by_key(&id, |e| e.osm_id)
            .ok()
            .map(|i| &self.data.entries[i])
    }
    pub(crate) fn site_ids(&self, id: i64) -> Vec<String> {
        self.site_ids.get(&id).cloned().unwrap_or_default()
    }
    pub(crate) fn allows(&self, g: &RoadGraph, edge_id: u32, c: Coordinate) -> bool {
        let Some(edge) = g.edge(edge_id) else {
            return false;
        };
        if [edge.from, edge.to].iter().any(|i| {
            self.junctions.contains(i)
                && g.artifact().nodes[*i as usize].coordinate.distance_m(c) <= 8.
        }) {
            return false;
        }
        let way = edge.osm_way;
        in_bounds(self.data.bounds, c)
            && self.data.restricted_ways.binary_search(&way).is_err()
            && !self
                .blocked
                .locate_in_envelope_intersecting(&envelope(c, 8.))
                .any(|x| self.data.blocked[x.index as usize].coordinate.distance_m(c) <= 8.)
    }
    pub(crate) fn walk_context(&self, c: Coordinate, dropoff: bool) -> WalkContext {
        if !in_bounds(self.data.bounds, c) {
            return WalkContext::Failure(WalkingEvidence::OutsideCoverage);
        }
        let mut near = Vec::new();
        let mut local = HashSet::new();
        for e in self
            .walk
            .locate_in_envelope_intersecting(&envelope(c, WALK_RADIUS))
        {
            if local.len() >= MAX_LOCAL {
                return WalkContext::Failure(WalkingEvidence::BudgetExceeded);
            }
            let d = self.data.nodes[e.index as usize].coordinate.distance_m(c);
            if d <= WALK_RADIUS {
                local.insert(e.index);
                if d <= ANCHOR_M {
                    near.push((e.index, d));
                }
            }
        }
        near.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
        let Some(&(start, gap)) = near.first() else {
            return WalkContext::Failure(WalkingEvidence::NoPassengerAnchor);
        };
        // A near tie between distinct source nodes is not a verified side of a road.
        if gap > 0.5 && near.get(1).is_some_and(|x| x.1 - gap < 2.) {
            return WalkContext::Failure(WalkingEvidence::AmbiguousPassengerAnchor);
        }
        let mut graph = DiGraphMap::<u32, u32>::new();
        graph.add_node(start);
        // One local search rooted at the passenger. Reverse the graph for
        // drop-off, so distances represent travel *towards* the passenger.
        let edges = if dropoff {
            &self.reverse
        } else {
            &self.adjacency
        };
        for &i in &local {
            graph.add_node(i);
            for &(j, w) in &edges[i as usize] {
                if local.contains(&j) && w <= MAX_WALK_CM {
                    let weight = graph.edge_weight(i, j).copied().map_or(w, |v| v.min(w));
                    graph.add_edge(i, j, weight);
                }
            }
        }
        let distances: HashMap<_, _> = dijkstra(&graph, start, None, |e| *e.2)
            .into_iter()
            .filter(|(_, d)| *d <= MAX_WALK_CM)
            .collect();
        WalkContext::Mapped(Box::new(WalkSearch {
            gap,
            start,
            distances,
            graph,
            dropoff,
            via: None,
        }))
    }

    pub(crate) fn walking(
        &self,
        ctx: &mut WalkContext,
        g: &RoadGraph,
        edge_id: u32,
        c: Coordinate,
        entry: Option<i64>,
    ) -> WalkingEvidence {
        let search = match ctx {
            WalkContext::Failure(f) => return f.clone(),
            WalkContext::Mapped(s) => s,
        };
        let Some(edge) = g.edge(edge_id) else {
            return WalkingEvidence::NoMappedRoadConnection;
        };
        // ID equality is essential here. Nearby but disconnected paths are
        // insufficient evidence for the selected entrance or taxi stand.
        let via = match entry {
            None => search.start,
            Some(id) => {
                let Some(&v) = self.node_ids.get(&id) else {
                    return WalkingEvidence::NoMappedPath;
                };
                if self.entry(id).is_none_or(|e| {
                    e.coordinate
                        .distance_m(self.data.nodes[v as usize].coordinate)
                        > 0.1
                }) {
                    return WalkingEvidence::NoMappedPath;
                }
                v
            }
        };
        let Some(&prefix) = search.distances.get(&via) else {
            return WalkingEvidence::NoMappedPath;
        };
        // Candidate directions and nearby streets for one entrance are
        // contiguous. Keep just the last continuation, not a matrix per pin.
        let distances = if via == search.start {
            &search.distances
        } else {
            if search.via.as_ref().is_none_or(|(id, _)| *id != via) {
                let d = dijkstra(&search.graph, via, None, |e| *e.2)
                    .into_iter()
                    .filter(|(_, d)| *d <= MAX_WALK_CM - prefix)
                    .collect();
                search.via = Some((via, d));
            }
            &search.via.as_ref().expect("populated above").1
        };
        let mut shared = false;
        let mut best: Option<(u32, f64, u32)> = None;
        for i in [edge.from, edge.to] {
            let n = &g.artifact().nodes[i as usize];
            let Some(&j) = self.node_ids.get(&n.osm_id) else {
                continue;
            };
            let node = self.data.nodes[j as usize].coordinate;
            let end_gap = c.distance_m(n.coordinate);
            if end_gap > ANCHOR_M || n.coordinate.distance_m(node) > 0.1 {
                continue;
            }
            shared = true;
            if let Some(&d) = distances.get(&j) {
                if best.is_none_or(|(bd, bg, bi)| {
                    let cost = f64::from(d) / 100. + end_gap;
                    let prior = f64::from(bd) / 100. + bg;
                    cost < prior || (entry.is_some() && cost == prior && j < bi)
                }) {
                    best = Some((d, end_gap, j));
                }
            }
        }
        let Some((d, end_gap, end)) = best else {
            return if shared {
                WalkingEvidence::NoMappedPath
            } else {
                WalkingEvidence::NoMappedRoadConnection
            };
        };
        // A single anchor and two unverified gaps do not establish an access path.
        if entry.is_some() && prefix + d == 0 {
            return WalkingEvidence::NoMappedPath;
        }
        let mut path = vec![end];
        let mut current = end;
        let parents = if search.dropoff {
            &self.adjacency
        } else {
            &self.reverse
        };
        for (target, costs) in [(via, distances), (search.start, &search.distances)] {
            while current != target {
                if path.len() >= 256 {
                    return WalkingEvidence::BudgetExceeded;
                }
                let cost = costs[&current];
                let Some(prev) = parents[current as usize]
                    .iter()
                    .filter_map(|(n, w)| {
                        costs
                            .get(n)
                            .is_some_and(|d| d.checked_add(*w) == Some(cost))
                            .then_some(*n)
                    })
                    .min()
                else {
                    return WalkingEvidence::NoMappedPath;
                };
                if entry.is_some() && path.contains(&prev) {
                    // Do not use a detour that doubles back through the same connector.
                    return WalkingEvidence::NoMappedPath;
                }
                path.push(prev);
                current = prev;
            }
        }
        if !search.dropoff {
            path.reverse();
        }
        let geometry: Vec<_> = path
            .into_iter()
            .map(|i| self.data.nodes[i as usize].coordinate)
            .collect();
        WalkingEvidence::MappedPath {
            distance_m: f64::from(prefix + d) / 100.,
            passenger_gap_m: search.gap,
            road_gap_m: end_gap,
            from: geometry[0],
            to: geometry[geometry.len() - 1],
            geometry,
        }
    }
}
pub(crate) enum WalkContext {
    Failure(WalkingEvidence),
    Mapped(Box<WalkSearch>),
}

pub(crate) struct WalkSearch {
    gap: f64,
    start: u32,
    distances: HashMap<u32, u32>,
    graph: DiGraphMap<u32, u32>,
    dropoff: bool,
    via: Option<(u32, HashMap<u32, u32>)>,
}

#[cfg(test)]
mod address_tests {
    use super::*;
    use crate::model::Address;
    use spector_map_data::Catalog;
    use spector_road_graph::model::BuildLimits;

    #[test]
    fn only_addressed_accessible_footprints_can_link_entrances() {
        let mut place = Place {
            id: "way:900".into(),
            category: Category::Address,
            coordinate: Coordinate {
                lon: 46.671,
                lat: 24.7,
            },
            geometry_kind: GeometryKind::AreaInteriorPoint,
            name: None,
            name_ar: None,
            name_en: None,
            names_by_locale: BTreeMap::new(),
            aliases: vec![],
            address: Address {
                building_number: Some("١٢٣٤".into()),
                ..Address::default()
            },
            pickup_evidence: false,
        };
        let mut tags = Tags::new();
        tags.insert("addr:housenumber".into(), "١٢٣٤".into());
        assert!(eligible_site(&place));
        assert!(!site_way(&tags, &place));
        tags.insert("building".into(), "apartments".into());
        assert!(site_way(&tags, &place));
        for (key, value) in [
            ("addr:housenumber", "١٢٣٥"),
            ("building", "no"),
            ("building", "construction"),
            ("addr:interpolation", "odd"),
            ("access", "private"),
            ("foot:conditional", "no @ (Mo-Fr)"),
            ("locked", "yes"),
            ("layer", "1"),
            ("type", "boundary"),
        ] {
            let mut rejected = tags.clone();
            rejected.insert(key.into(), value.into());
            assert!(!site_way(&rejected, &place), "{key}={value}");
        }
        place.id = "relation:901".into();
        tags.insert("type".into(), "multipolygon".into());
        tags.remove("addr:housenumber");
        assert!(!site_way(&tags, &place));
        place.address.building_number = None;
        assert!(!eligible_site(&place));
        place.address.full = Some("1234 Palm Street".into());
        tags.insert("addr:full".into(), "1234 Palm Street".into());
        assert!(eligible_site(&place) && site_way(&tags, &place));
        place.geometry_kind = GeometryKind::RelationLabel;
        assert!(!eligible_site(&place));
        place.id = "node:902".into();
        place.geometry_kind = GeometryKind::MappedPoint;
        assert!(!eligible_site(&place));
    }

    #[test]
    fn gazetteer_alone_cannot_turn_a_hotel_entrance_into_a_residential_link() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let catalog = Catalog::new(dir.path());
        let manifest =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples/access/manifest.json");
        catalog.sync(&manifest, true)?;
        let snapshot = catalog.open("saudi-access-synthetic", Some("v1"))?;
        let g = RoadGraph::new(spector_road_graph::build(
            &snapshot,
            "osm",
            BuildLimits::default(),
        )?)?;
        let mut a = crate::build(&snapshot, "osm", &g)?;
        let bounds = [46.66, 24.69, 46.68, 24.71];
        let original = build(&snapshot, &a, &g, bounds)?;
        assert!(original
            .sites
            .iter()
            .any(|s| s.place_id == "way:600" && s.entrances == [41]));
        // The source building has the exact entrance node, but no addr:housenumber.
        let site = a.places.iter_mut().find(|p| p.id == "way:600").unwrap();
        site.category = Category::Address;
        site.address.building_number = Some("1234".into());
        assert!(eligible_site(site));
        let mut layer = build(&snapshot, &a, &g, bounds)?;
        assert!(layer.sites.iter().all(|s| s.place_id != "way:600"));
        // A real standalone address node cannot be linked as a building on reload.
        layer.sites.push(Site {
            place_id: "node:29".into(),
            category: Category::Address,
            entrances: vec![41],
        });
        layer.sites.sort_by(|a, b| a.place_id.cmp(&b.place_id));
        layer.stats.linked_sites += 1;
        assert!(layer.validate(&a, &g).is_err());
        Ok(())
    }
}
