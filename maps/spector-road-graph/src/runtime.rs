//! Immutable validated graph, library-backed adjacency and road segment spatial queries.
use crate::{builder::components, model::*, region::RegionContext};
use anyhow::{ensure, Context, Result};
use geo::{Closest, ClosestPoint, Distance, Euclidean, Line, Point};
use petgraph::graph::{DiGraph, NodeIndex};
use rstar::{RTree, RTreeObject, AABB};
use serde::Serialize;
use std::collections::{HashMap, HashSet};

const MAX_SPATIAL_CANDIDATES: usize = 100_000;
pub(crate) fn validate(a: &Artifact) -> Result<Vec<u32>> {
    let region = RegionContext::for_artifact(a)?;
    let s = &a.source;
    ensure!(
        spector_map_data::model::safe_name(&s.region)
            && spector_map_data::model::safe_name(&s.map_release)
            && spector_map_data::model::safe_name(&s.dataset)
            && spector_map_data::model::safe_name(&s.upstream_release)
            && s.license == "ODbL-1.0"
            && s.attribution.contains("OpenStreetMap")
            && s.manifest_sha256.len() == 64
            && s.manifest_sha256
                .bytes()
                .all(|v| v.is_ascii_digit() || (b'a'..=b'f').contains(&v)),
        "invalid graph provenance"
    );
    ensure!(
        !a.nodes.is_empty()
            && !a.edges.is_empty()
            && a.nodes.len() < u32::MAX as usize
            && a.edges.len() < u32::MAX as usize,
        "empty or oversized graph"
    );
    let mut identities = HashSet::new();
    for n in &a.nodes {
        n.coordinate.validate()?;
        ensure!(
            n.osm_id > 0 && region.graph_contains(n.coordinate) && identities.insert(n.osm_id),
            "invalid or duplicate graph node"
        );
    }
    ensure!(
        a.nodes.iter().any(|n| region.contains(n.coordinate)),
        "graph has no nodes inside pinned coverage"
    );
    let mut keys = HashSet::new();
    let mut used = vec![false; a.nodes.len()];
    for e in &a.edges {
        let from = a
            .nodes
            .get(e.from as usize)
            .context("invalid from-node index")?;
        let to = a
            .nodes
            .get(e.to as usize)
            .context("invalid to-node index")?;
        ensure!(
            e.from != e.to && e.osm_way > 0 && keys.insert((e.osm_way, e.segment, e.direction)),
            "invalid or duplicate edge"
        );
        used[e.from as usize] = true;
        used[e.to as usize] = true;
        let expected = from.coordinate.distance_m(to.coordinate);
        ensure!(
            e.length_m.is_finite() && e.length_m >= 0.01 && (e.length_m - expected).abs() <= 0.001,
            "invalid edge length"
        );
        ensure!(
            e.posted_speed_kmh
                .is_none_or(|v| v.is_finite() && (1.0..=250.0).contains(&v))
                && e.baseline_speed_kmh.is_finite()
                && e.baseline_speed_kmh > 0.0
                && e.baseline_speed_kmh <= f64::from(region.baseline_kmh(e.class, e.link))
                && e.posted_speed_kmh.is_none_or(|v| e.baseline_speed_kmh <= v),
            "invalid edge speed"
        );
    }
    ensure!(used.iter().all(|x| *x), "isolated artifact node");
    let mut previous = None;
    for t in &a.forbidden_turns {
        let i = a
            .edges
            .get(t.incoming as usize)
            .context("invalid incoming restriction edge")?;
        let o = a
            .edges
            .get(t.outgoing as usize)
            .context("invalid outgoing restriction edge")?;
        ensure!(
            i.to == o.from && previous.is_none_or(|p| p < *t),
            "invalid or unsorted turn restriction"
        );
        previous = Some(*t);
    }
    ensure!(
        a.path_restrictions.len() <= crate::path_rules::MAX_VIA_RULES,
        "too many path restrictions"
    );
    let mut total_path_edges = 0usize;
    let mut previous_path = None;
    for path in &a.path_restrictions {
        ensure!(
            (3..=crate::path_rules::MAX_PATH_EDGES).contains(&path.edges.len())
                && previous_path.is_none_or(|p: &PathRestriction| p < path),
            "invalid or unsorted path restriction"
        );
        for pair in path.edges.windows(2) {
            let a1 = a.edges.get(pair[0] as usize).context("invalid path edge")?;
            let a2 = a.edges.get(pair[1] as usize).context("invalid path edge")?;
            ensure!(a1.to == a2.from, "disconnected path restriction");
        }
        total_path_edges = total_path_edges
            .checked_add(path.edges.len())
            .context("path edge budget overflow")?;
        ensure!(
            total_path_edges < crate::path_rules::MAX_PATH_STATES,
            "path restriction budget exceeded"
        );
        previous_path = Some(path);
    }
    ensure!(
        a.stats.path_restrictions == a.path_restrictions.len() as u64,
        "path restriction statistics mismatch"
    );
    let (components, largest, labels) = components(a.nodes.len(), &a.edges);
    ensure!(
        a.stats.nodes == a.nodes.len() as u64
            && a.stats.directed_edges == a.edges.len() as u64
            && a.stats.forbidden_turns == a.forbidden_turns.len() as u64
            && a.stats.weak_components == components as u64
            && a.stats.largest_component_nodes == largest as u64
            && a.stats.edges_without_posted_speed
                == a.edges
                    .iter()
                    .filter(|e| e.posted_speed_kmh.is_none())
                    .count() as u64,
        "graph statistics mismatch"
    );
    Ok(labels)
}

#[derive(Clone)]
struct SpatialEdge {
    id: u32,
    bounds: AABB<[f64; 2]>,
}
impl RTreeObject for SpatialEdge {
    type Envelope = AABB<[f64; 2]>;
    fn envelope(&self) -> Self::Envelope {
        self.bounds
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Snap {
    pub edge_id: u32,
    pub osm_way: i64,
    pub direction: Direction,
    pub coordinate: Coordinate,
    pub distance_m: f64,
    /// Fraction from the directed edge's start, in the local projection.
    pub fraction: f64,
}
pub struct RoadGraph {
    canonical_sha256: String,
    snap_bounds: Option<[f64; 4]>,
    artifact: Artifact,
    region: RegionContext,
    weak_components: Vec<u32>,
    graph: DiGraph<(), u32>,
    spatial: RTree<SpatialEdge>,
    osm_nodes: HashMap<i64, u32>,
    forbidden: HashSet<ForbiddenTurn>,
    paths: crate::path_rules::Machine,
}
impl RoadGraph {
    pub fn new(artifact: Artifact) -> Result<Self> {
        let canonical_sha256 = crate::storage::fingerprint(&artifact)?;
        Self::from_checksummed(artifact, canonical_sha256)
    }
    pub(crate) fn from_checksummed(artifact: Artifact, canonical_sha256: String) -> Result<Self> {
        let weak_components = validate(&artifact)?;
        let region = RegionContext::for_artifact(&artifact)?;
        let mut graph = DiGraph::with_capacity(artifact.nodes.len(), artifact.edges.len());
        let mut osm_nodes = HashMap::with_capacity(artifact.nodes.len());
        for (i, n) in artifact.nodes.iter().enumerate() {
            graph.add_node(());
            osm_nodes.insert(n.osm_id, u32::try_from(i)?);
        }
        let mut entries = Vec::with_capacity(artifact.edges.len());
        for (i, e) in artifact.edges.iter().enumerate() {
            let id = u32::try_from(i)?;
            graph.add_edge(
                NodeIndex::new(e.from as usize),
                NodeIndex::new(e.to as usize),
                id,
            );
            let a = artifact.nodes[e.from as usize].coordinate;
            let b = artifact.nodes[e.to as usize].coordinate;
            entries.push(SpatialEdge {
                id,
                bounds: AABB::from_corners(
                    [a.lon.min(b.lon), a.lat.min(b.lat)],
                    [a.lon.max(b.lon), a.lat.max(b.lat)],
                ),
            });
        }
        let forbidden = artifact.forbidden_turns.iter().copied().collect();
        let paths = crate::path_rules::Machine::new(&artifact.path_restrictions)?;
        Ok(Self {
            canonical_sha256,
            snap_bounds: None,
            artifact,
            region,
            weak_components,
            graph,
            spatial: RTree::bulk_load(entries),
            osm_nodes,
            forbidden,
            paths,
        })
    }
    /// Computed once from the immutable serialized graph, not its runtime index.
    pub fn fingerprint(&self) -> &str {
        &self.canonical_sha256
    }
    /// A signed visual release may narrow the legacy endpoint footprint without
    /// discarding connecting road geometry in the halo.
    pub fn with_snap_bounds(mut self, bounds: [f64; 4]) -> Result<Self> {
        let [w, s, e, n] = bounds;
        ensure!(
            w < e
                && s < n
                && self.region.graph_contains(Coordinate { lon: w, lat: s })
                && self.region.graph_contains(Coordinate { lon: e, lat: n }),
            "invalid snap bounds"
        );
        self.snap_bounds = Some(bounds);
        Ok(self)
    }
    fn accepts_snap(&self, p: Coordinate) -> bool {
        self.contains(p)
            && self
                .snap_bounds
                .is_none_or(|b| crate::region::in_bounds(p, b))
    }
    pub fn region(&self) -> &RegionContext {
        &self.region
    }
    pub fn contains(&self, coordinate: Coordinate) -> bool {
        self.region.contains(coordinate)
    }
    pub fn artifact(&self) -> &Artifact {
        &self.artifact
    }
    pub fn node_index(&self, osm_id: i64) -> Option<u32> {
        self.osm_nodes.get(&osm_id).copied()
    }
    pub fn edge(&self, id: u32) -> Option<&Edge> {
        self.artifact.edges.get(id as usize)
    }
    /// Opaque within this graph. Different components prove disconnection.
    /// Equal components do not prove legal, directed reachability.
    pub fn weak_component(&self, node: u32) -> Option<u32> {
        self.weak_components.get(node as usize).copied()
    }
    pub fn outgoing(&self, node: u32) -> Result<impl Iterator<Item = (u32, &Edge)> + '_> {
        ensure!(
            (node as usize) < self.artifact.nodes.len(),
            "unknown graph node"
        );
        Ok(self
            .graph
            .edges(NodeIndex::new(node as usize))
            .map(|e| (*e.weight(), &self.artifact.edges[*e.weight() as usize])))
    }
    /// Explicit mapped restriction check. The routing engine must carry the incoming edge.
    /// This is not a full traffic-law or temporary-closure check.
    pub fn turn_allowed(&self, incoming: u32, outgoing: u32) -> bool {
        match (self.edge(incoming), self.edge(outgoing)) {
            (Some(i), Some(o)) => {
                i.to == o.from
                    && !self
                        .forbidden
                        .contains(&ForbiddenTurn { incoming, outgoing })
            }
            _ => false,
        }
    }
    /// Advance the via-way restriction context. Begin a new trip with state 0.
    /// Pairwise turn_allowed must be checked independently.
    pub fn advance_restrictions(&self, state: u32, edge: u32) -> Option<u32> {
        self.edge(edge)?;
        self.paths.step(state, edge)
    }
    /// R*-tree envelope query and GeoRust closest point in a local tangent approximation.
    /// Radius <=5 km and the pinned coverage only; directions remain separate candidates.
    pub fn snap(&self, query: Coordinate, radius_m: f64, limit: usize) -> Result<Vec<Snap>> {
        query.validate()?;
        ensure!(
            self.accepts_snap(query),
            "query outside pinned region coverage"
        );
        ensure!(
            radius_m.is_finite() && radius_m > 0.0 && radius_m <= 5000.0,
            "radius must be in (0, 5000] metres"
        );
        ensure!((1..=100).contains(&limit), "snap limit must be 1..100");
        // 100 km/degree conservative envelope; actual filtering uses WGS84 geodesic.
        let lat_delta = radius_m / 100_000.0;
        let lon_delta = lat_delta / (query.lat.abs() + lat_delta).to_radians().cos();
        let envelope = AABB::from_corners(
            [query.lon - lon_delta, query.lat - lat_delta],
            [query.lon + lon_delta, query.lat + lat_delta],
        );
        let scale = query.lat.to_radians().cos();
        let project = |c: Coordinate| Point::new((c.lon - query.lon) * scale, c.lat - query.lat);
        let origin = Point::new(0.0, 0.0);
        let mut matches = Vec::new();
        for (count, candidate) in self
            .spatial
            .locate_in_envelope_intersecting(&envelope)
            .enumerate()
        {
            ensure!(
                count < MAX_SPATIAL_CANDIDATES,
                "spatial query candidate budget exceeded; use smaller radius"
            );
            let edge = &self.artifact.edges[candidate.id as usize];
            let from = self.artifact.nodes[edge.from as usize].coordinate;
            let to = self.artifact.nodes[edge.to as usize].coordinate;
            let a = project(from);
            let b = project(to);
            let line = Line::new(a.0, b.0);
            let p = match line.closest_point(&origin) {
                Closest::SinglePoint(p) | Closest::Intersection(p) => p,
                Closest::Indeterminate => continue,
            };
            let fraction = (Euclidean.distance(a, p) / Euclidean.distance(a, b)).clamp(0.0, 1.0);
            let coordinate = Coordinate::new(query.lon + p.x() / scale, query.lat + p.y())?;
            let distance_m = query.distance_m(coordinate);
            if distance_m <= radius_m && self.accepts_snap(coordinate) {
                matches.push(Snap {
                    edge_id: candidate.id,
                    osm_way: edge.osm_way,
                    direction: edge.direction,
                    coordinate,
                    distance_m,
                    fraction,
                });
            }
        }
        matches.sort_by(|a, b| {
            a.distance_m
                .total_cmp(&b.distance_m)
                .then(a.edge_id.cmp(&b.edge_id))
        });
        matches.truncate(limit);
        Ok(matches)
    }
}
