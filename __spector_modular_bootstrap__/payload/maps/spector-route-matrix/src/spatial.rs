//! MAPS-13: versioned, regional spatial contracts for Mobility Core and Lab.
//! No availability, allocation, pricing, or live traffic claim. One immutable graph.
use crate::{MatrixEngine, MatrixRequest, MatrixStats, TargetCell, TargetMetrics};
use anyhow::{ensure, Context, Result};
use geo::{algorithm::Validation, BoundingRect, Contains, Intersects, LineString, Polygon};
use rstar::{RTree, RTreeObject, AABB};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use spector_road_graph::{model::Coordinate, RoadGraph, Snap};
use spector_routing::model::RouteOptions;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Deref;
use std::sync::Arc;

pub const SCHEMA: u32 = 1;
pub const MAX_ZONES: usize = 2048;
pub const MAX_CATALOG_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_VERTICES: usize = 100_000;
pub const MAX_ANCHORS_PER_ZONE: usize = 8;
pub const MAX_SUPPLY: usize = 128;
pub const MAX_ANCHOR_AXIS: usize = 64;
pub const MAX_SNAP_GAP_M: f64 = 1.0;
pub const BASIS: &str = "static_directed_road_model";
fn token(s: &str) -> bool {
    (1..=128).contains(&s.len())
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.' | b':'))
}
fn hash(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|x| x.is_ascii_digit() || (b'a'..=b'f').contains(&x))
}
fn valid(graph: &RoadGraph, p: Coordinate, b: [f64; 4]) -> bool {
    graph.contains(p) && p.lon >= b[0] && p.lon <= b[2] && p.lat >= b[1] && p.lat <= b[3]
}
fn valid_bounds(graph: &RoadGraph, b: [f64; 4]) -> bool {
    b.iter().all(|v| v.is_finite())
        && b[0] < b[2]
        && b[1] < b[3]
        && graph.region().graph_contains(Coordinate {
            lon: b[0],
            lat: b[1],
        })
        && graph.region().graph_contains(Coordinate {
            lon: b[2],
            lat: b[3],
        })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ZoneCatalog {
    pub schema_version: u32,
    pub region: String,
    pub map_release: String,
    pub zone_release: String,
    pub graph_sha256: String,
    /// WGS84 [west,south,east,north], regional policy extent, not proof of road coverage.
    pub bounds: [f64; 4],
    pub zones: Vec<Zone>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Zone {
    pub id: String,
    /// Overlap across and within layers is explicit; no automatic exclusive assignment.
    pub layer: String,
    pub rings: Vec<Vec<Coordinate>>,
    pub anchors: Vec<Anchor>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Anchor {
    pub id: String,
    /// OSM road-graph node, not authorization to stop or board at this location.
    pub osm_node_id: i64,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(deny_unknown_fields)]
pub struct AnchorRef {
    pub zone_id: String,
    pub anchor_id: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MembershipKind {
    Interior,
    Boundary,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Membership {
    pub zone_id: String,
    pub layer: String,
    pub kind: MembershipKind,
}
#[derive(Debug, Clone, Serialize)]
pub struct Lookup {
    pub coordinate: Coordinate,
    pub within_bounds: bool,
    pub memberships: Vec<Membership>,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ReleasePin {
    pub schema_version: u32,
    pub region: String,
    pub map_release: String,
    pub zone_release: String,
    pub graph_sha256: String,
    /// SHA256 of the exact catalog bytes, pinned independently of the graph.
    pub zone_sha256: String,
}
struct Entry {
    id: usize,
    bounds: AABB<[f64; 2]>,
}
impl RTreeObject for Entry {
    type Envelope = AABB<[f64; 2]>;
    fn envelope(&self) -> Self::Envelope {
        self.bounds
    }
}

enum SpatialGraph<'g> {
    Borrowed(&'g RoadGraph),
    Shared(Arc<RoadGraph>),
}
impl Deref for SpatialGraph<'_> {
    type Target = RoadGraph;
    fn deref(&self) -> &RoadGraph {
        match self {
            Self::Borrowed(g) => g,
            Self::Shared(g) => g,
        }
    }
}

pub struct SpatialEngine<'g> {
    graph: SpatialGraph<'g>,
    catalog: ZoneCatalog,
    pin: ReleasePin,
    polygons: Vec<Polygon<f64>>,
    index: RTree<Entry>,
    anchors: BTreeMap<AnchorRef, u32>,
    matrix: MatrixEngine<'g>,
}
impl SpatialEngine<'static> {
    pub fn from_active(
        active: &crate::region::ActiveRegion,
        bytes: &[u8],
        expected_zone_sha256: &str,
        expected_bounds: [f64; 4],
    ) -> Result<Self> {
        Self::prepare(
            SpatialGraph::Shared(active.shared_graph()),
            Some(active.matrix().clone()),
            bytes,
            expected_zone_sha256,
            expected_bounds,
        )
    }
    /// Own the same immutable graph as the active regional runtime. Prepare the
    /// matrix router and polygon index once for the pinned catalog.
    pub fn from_shared(
        graph: Arc<RoadGraph>,
        bytes: &[u8],
        expected_zone_sha256: &str,
        expected_bounds: [f64; 4],
    ) -> Result<Self> {
        Self::prepare(
            SpatialGraph::Shared(graph),
            None,
            bytes,
            expected_zone_sha256,
            expected_bounds,
        )
    }
}
impl<'g> SpatialEngine<'g> {
    /// Trusted boot-time loading. Caller must supply exact expected catalog hash.
    /// Bounds must be independently pinned by region configuration.
    pub fn load(
        graph: &'g RoadGraph,
        bytes: &[u8],
        expected_zone_sha256: &str,
        expected_bounds: [f64; 4],
    ) -> Result<Self> {
        Self::prepare(
            SpatialGraph::Borrowed(graph),
            None,
            bytes,
            expected_zone_sha256,
            expected_bounds,
        )
    }
    fn prepare(
        graph: SpatialGraph<'g>,
        prepared: Option<MatrixEngine<'g>>,
        bytes: &[u8],
        expected_zone_sha256: &str,
        expected_bounds: [f64; 4],
    ) -> Result<Self> {
        ensure!(
            !bytes.is_empty() && bytes.len() <= MAX_CATALOG_BYTES,
            "zone catalog size"
        );
        let zone_sha256 = format!("{:x}", Sha256::digest(bytes));
        ensure!(
            hash(expected_zone_sha256) && zone_sha256 == expected_zone_sha256,
            "zone catalog checksum mismatch"
        );
        let catalog: ZoneCatalog = serde_json::from_slice(bytes).context("decode zone catalog")?;
        let matrix = if let Some(matrix) = prepared {
            matrix
        } else {
            match &graph {
                SpatialGraph::Borrowed(g) => MatrixEngine::new(g)?,
                SpatialGraph::Shared(g) => MatrixEngine::from_shared(Arc::clone(g))?,
            }
        };
        let graph_sha256 = matrix.router().graph_sha256().to_owned();
        let source = &graph.artifact().source;
        ensure!(
            catalog.schema_version == SCHEMA
                && catalog.graph_sha256 == graph_sha256
                && catalog.region == source.region
                && catalog.map_release == source.map_release
                && token(&catalog.zone_release),
            "zone catalog version or graph mismatch"
        );
        ensure!(
            valid_bounds(&graph, catalog.bounds) && catalog.bounds == expected_bounds,
            "zone extent mismatch"
        );
        ensure!(
            (1..=MAX_ZONES).contains(&catalog.zones.len()),
            "zone count outside budget"
        );
        let mut ids = BTreeSet::new();
        let mut polygons = Vec::new();
        let mut entries = Vec::new();
        let mut anchors = BTreeMap::new();
        let mut vertices = 0usize;
        for (i, z) in catalog.zones.iter().enumerate() {
            ensure!(
                token(&z.id) && token(&z.layer) && ids.insert(z.id.clone()),
                "invalid or duplicate zone ID"
            );
            ensure!(
                (1..=16).contains(&z.rings.len()),
                "zone requires exterior and <=15 holes"
            );
            let mut rings = Vec::new();
            for ring in &z.rings {
                vertices = vertices
                    .checked_add(ring.len())
                    .context("vertex count overflow")?;
                ensure!(
                    vertices <= MAX_VERTICES
                        && (4..=256).contains(&ring.len())
                        && ring.first() == ring.last()
                        && ring.iter().all(|&p| valid(&graph, p, catalog.bounds)),
                    "invalid ring or vertex budget"
                );
                rings.push(LineString::from(
                    ring.iter().map(|p| (p.lon, p.lat)).collect::<Vec<_>>(),
                ));
            }
            let polygon = Polygon::new(rings.remove(0), rings);
            ensure!(
                polygon.is_valid() && graph.region().contains_polygon(&polygon),
                "invalid or out-of-coverage polygon for {}",
                z.id
            );
            let rect = polygon.bounding_rect().context("empty polygon")?;
            entries.push(Entry {
                id: i,
                bounds: AABB::from_corners(
                    [rect.min().x, rect.min().y],
                    [rect.max().x, rect.max().y],
                ),
            });
            ensure!(z.anchors.len() <= MAX_ANCHORS_PER_ZONE, "anchor budget");
            let mut anchor_nodes = BTreeSet::new();
            for a in &z.anchors {
                ensure!(
                    token(&a.id) && anchor_nodes.insert(a.osm_node_id),
                    "invalid or duplicate anchor node"
                );
                let node = graph
                    .node_index(a.osm_node_id)
                    .context("anchor absent from pinned graph")?;
                let point = graph.artifact().nodes[node as usize].coordinate;
                ensure!(
                    polygon.contains(&point.point()),
                    "anchor must be strictly inside zone"
                );
                let key = AnchorRef {
                    zone_id: z.id.clone(),
                    anchor_id: a.id.clone(),
                };
                ensure!(anchors.insert(key, node).is_none(), "duplicate anchor ID");
            }
            polygons.push(polygon);
        }
        let pin = ReleasePin {
            schema_version: SCHEMA,
            region: catalog.region.clone(),
            map_release: catalog.map_release.clone(),
            zone_release: catalog.zone_release.clone(),
            graph_sha256,
            zone_sha256,
        };
        Ok(Self {
            graph,
            catalog,
            pin,
            polygons,
            index: RTree::bulk_load(entries),
            anchors,
            matrix,
        })
    }
    pub fn matrix_engine(&self) -> &MatrixEngine<'g> {
        &self.matrix
    }
    pub fn pin(&self) -> &ReleasePin {
        &self.pin
    }
    pub fn lookup(&self, p: Coordinate) -> Result<Lookup> {
        p.validate()?;
        let within_bounds = valid(&self.graph, p, self.catalog.bounds);
        let mut memberships = Vec::new();
        if within_bounds {
            let pt = p.point();
            for e in self
                .index
                .locate_in_envelope_intersecting(&AABB::from_point([p.lon, p.lat]))
            {
                let polygon = &self.polygons[e.id];
                let kind = if polygon.contains(&pt) {
                    MembershipKind::Interior
                } else if polygon.intersects(&pt) {
                    MembershipKind::Boundary
                } else {
                    continue;
                };
                let zone = &self.catalog.zones[e.id];
                memberships.push(Membership {
                    zone_id: zone.id.clone(),
                    layer: zone.layer.clone(),
                    kind,
                });
            }
            memberships.sort_by(|a, b| (&a.layer, &a.zone_id).cmp(&(&b.layer, &b.zone_id)));
        }
        Ok(Lookup {
            coordinate: p,
            within_bounds,
            memberships,
        })
    }
    fn resolve(&self, a: &AnchorRef) -> Result<u32> {
        self.anchors
            .get(a)
            .copied()
            .context("unknown zone/anchor in pinned release")
    }
    fn point(&self, node: u32) -> Coordinate {
        self.graph.artifact().nodes[node as usize].coordinate
    }
    // Near-coincident but topologically disconnected road segments are NOT this anchor.
    fn anchor_snap(&self, node: u32, snap: &Snap) -> bool {
        snap.distance_m <= 0.05
            && self.graph.edge(snap.edge_id).is_some_and(|e| {
                (e.from == node && snap.fraction <= 1e-6)
                    || (e.to == node && snap.fraction >= 1.0 - 1e-6)
            })
    }
    fn options(avoid_tolls: bool) -> RouteOptions {
        RouteOptions {
            snap_radius_m: MAX_SNAP_GAP_M,
            snap_slack_m: Some(0.5),
            avoid_tolls,
            ..RouteOptions::default()
        }
    }
    pub fn zone_matrix(&self, req: ZoneMatrixRequest) -> Result<ZoneMatrix> {
        ensure!(req.pin == self.pin, "release pin mismatch");
        ensure!(
            (1..=MAX_ANCHOR_AXIS).contains(&req.origins.len())
                && (1..=MAX_ANCHOR_AXIS).contains(&req.destinations.len()),
            "anchor axes outside budget"
        );
        let origin_nodes = req
            .origins
            .iter()
            .map(|a| self.resolve(a))
            .collect::<Result<Vec<_>>>()?;
        let dest_nodes = req
            .destinations
            .iter()
            .map(|a| self.resolve(a))
            .collect::<Result<Vec<_>>>()?;
        let matrix = self.matrix.spatial_matrix(MatrixRequest {
            origins: origin_nodes.iter().map(|&n| self.point(n)).collect(),
            destinations: dest_nodes.iter().map(|&n| self.point(n)).collect(),
            options: Self::options(req.avoid_tolls),
        })?;
        ensure!(
            matrix.rows.len() == origin_nodes.len()
                && matrix.rows.iter().all(|r| r.len() == dest_nodes.len()),
            "zone matrix shape mismatch"
        );
        let mut rows = Vec::with_capacity(origin_nodes.len());
        for (i, row) in matrix.rows.into_iter().enumerate() {
            let mut projected = Vec::with_capacity(dest_nodes.len());
            for (j, cell) in row.into_iter().enumerate() {
                projected.push(match cell {
                    TargetCell::Reachable { metrics }
                        if self.anchor_snap(origin_nodes[i], &metrics.origin_snap)
                            && self.anchor_snap(dest_nodes[j], &metrics.destination_snap) =>
                    {
                        ZoneCell::Reachable { metrics }
                    }
                    TargetCell::Reachable { .. } => ZoneCell::AnchorSnapMismatch,
                    TargetCell::NoOriginSnap => ZoneCell::NoOriginSnap,
                    TargetCell::NoDestinationSnap => ZoneCell::NoDestinationSnap,
                    TargetCell::Unreachable => ZoneCell::NoRouteUnderSnapPolicy,
                });
            }
            rows.push(projected);
        }
        Ok(ZoneMatrix {
            pin: self.pin.clone(),
            basis: BASIS,
            origins: req.origins,
            destinations: req.destinations,
            zone_wide_reachability_verified: false,
            stopping_permission_verified: false,
            cost_model: matrix.cost_model,
            options: matrix.options,
            underlying_search_stats: matrix.stats,
            rows,
        })
    }

    /// A GPS point alone cannot distinguish stacked roads. Check the raw
    /// directed candidates before the router folds endpoints or chooses a
    /// cheaper path. Avoiding tolls is not evidence of the physical road.
    fn ambiguous_road(&self, p: Coordinate, options: RouteOptions) -> Result<bool> {
        const LIMIT: usize = 100; // RoadGraph::snap maximum, before truncating routing candidates.
        const COINCIDENT_M: f64 = 0.05;
        let snaps = self.graph.snap(p, options.snap_radius_m, LIMIT)?;
        let Some(nearest) = snaps.iter().find(|s| {
            !options.avoid_tolls || !self.graph.artifact().edges[s.edge_id as usize].toll
        }) else {
            return Ok(false); // The matrix will return the appropriate no-snap status.
        };
        let cutoff = nearest.distance_m + options.snap_slack_m.unwrap_or(options.snap_radius_m);
        let end = snaps.partition_point(|s| s.distance_m <= cutoff);
        if end == LIMIT {
            // A potentially truncated set cannot establish a unique level.
            return Ok(true);
        }
        let close = &snaps[..end];
        let edges = &self.graph.artifact().edges;
        for (i, a) in close.iter().enumerate() {
            let x = &edges[a.edge_id as usize];
            for b in &close[i + 1..] {
                let y = &edges[b.edge_id as usize];
                // Reverse directions and actual intersections share an OSM
                // node. A bridge approach can legitimately change its tags.
                if x.from == y.from || x.from == y.to || x.to == y.from || x.to == y.to {
                    continue;
                }
                // Older artifacts retain bridge/tunnel flags but no numeric
                // layer. Also guard coincident, topologically separate roads
                // when tags are identical or absent.
                if (x.bridge, x.tunnel) != (y.bridge, y.tunnel)
                    || ((b.distance_m - a.distance_m) <= COINCIDENT_M
                        && a.coordinate.distance_m(b.coordinate) <= COINCIDENT_M)
                {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// Evaluate every eligible provided fix. A coordinate ambiguous at either
    /// endpoint cannot establish modeled reachability or travel time.
    /// A trusted caller defines the scope and the candidate set; no availability assertion.
    /// Entire request fails on matrix budget errors; absence is never treated as zero ETA.
    pub fn road_time(&self, req: RoadTimeRequest) -> Result<RoadTime> {
        ensure!(
            req.pin == self.pin
                && token(&req.scope.id)
                && req.as_of_ms > 0
                && (1..=30_000).contains(&req.max_age_ms)
                && (1..=1800).contains(&req.max_road_seconds)
                && (1..=MAX_SUPPLY).contains(&req.vehicles.len()),
            "invalid road-time request"
        );
        ensure!(
            valid(&self.graph, req.pickup, self.catalog.bounds),
            "pickup outside regional extent"
        );
        let route_options = RouteOptions {
            snap_radius_m: 25.0,
            snap_slack_m: Some(5.0),
            avoid_tolls: req.avoid_tolls,
            ..RouteOptions::default()
        };
        let ambiguous_pickup = self.ambiguous_road(req.pickup, route_options)?;
        let mut ids = BTreeSet::new();
        let mut pending = Vec::new();
        let mut results = Vec::with_capacity(req.vehicles.len());
        for (i, v) in req.vehicles.iter().enumerate() {
            ensure!(
                token(&v.id)
                    && ids.insert(v.id.clone())
                    && v.fix_at_ms > 0
                    && v.fix_at_ms <= req.as_of_ms
                    && v.coordinate.validate().is_ok()
                    && v.accuracy_m.is_finite()
                    && v.accuracy_m > 0.0
                    && v.accuracy_m <= 10_000.0,
                "invalid vehicle fix or duplicate ID"
            );
            let status = if req.as_of_ms - v.fix_at_ms > req.max_age_ms {
                SupplyStatus::Stale
            } else if v.accuracy_m > 25.0 {
                SupplyStatus::LowAccuracy
            } else if !valid(&self.graph, v.coordinate, self.catalog.bounds) {
                SupplyStatus::OutsideRegionExtent
            } else if ambiguous_pickup || self.ambiguous_road(v.coordinate, route_options)? {
                SupplyStatus::AmbiguousRoad
            } else {
                pending.push(i);
                SupplyStatus::NotEvaluated
            };
            results.push(SupplyResult {
                id: v.id.clone(),
                status,
                road_seconds: None,
                distance_m: None,
                origin_gap_m: None,
                pickup_gap_m: None,
                origin_edge_id: None,
                pickup_edge_id: None,
            });
        }
        if !pending.is_empty() {
            // Endpoint search is coordinate based; does not infer a matched direction from GPS.
            let matrix = self.matrix.spatial_matrix(MatrixRequest {
                origins: pending
                    .iter()
                    .map(|&i| req.vehicles[i].coordinate)
                    .collect(),
                destinations: vec![req.pickup],
                options: route_options,
            })?;
            ensure!(
                matrix.rows.len() == pending.len() && matrix.rows.iter().all(|r| r.len() == 1),
                "road-time matrix shape mismatch"
            );
            for (&i, row) in pending.iter().zip(matrix.rows) {
                let r = &mut results[i];
                r.status = match row.first().context("missing road-time matrix cell")? {
                    TargetCell::NoOriginSnap => SupplyStatus::NoOriginSnap,
                    TargetCell::NoDestinationSnap => SupplyStatus::NoPickupSnap,
                    TargetCell::Unreachable => SupplyStatus::NoRouteUnderSnapPolicy,
                    TargetCell::Reachable { metrics: m } => {
                        r.road_seconds = Some(m.baseline_duration_s);
                        r.distance_m = Some(m.distance_m);
                        r.origin_gap_m = Some(m.origin_snap.distance_m);
                        r.pickup_gap_m = Some(m.destination_snap.distance_m);
                        r.origin_edge_id = Some(m.origin_snap.edge_id);
                        r.pickup_edge_id = Some(m.destination_snap.edge_id);
                        if m.baseline_duration_s <= f64::from(req.max_road_seconds) {
                            SupplyStatus::WithinModeledTime
                        } else {
                            SupplyStatus::AboveModeledTime
                        }
                    }
                };
            }
        }
        Ok(RoadTime {
            pin: self.pin.clone(),
            scope: req.scope,
            as_of_ms: req.as_of_ms,
            max_age_ms: req.max_age_ms,
            max_road_seconds: req.max_road_seconds,
            pickup: req.pickup,
            basis: BASIS,
            route_options,
            evaluated_count: pending.len(),
            candidate_set_complete: false,
            availability_verified: false,
            matched_direction_verified: false,
            stopping_permission_verified: false,
            results,
        })
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ZoneMatrixRequest {
    pub pin: ReleasePin,
    pub origins: Vec<AnchorRef>,
    pub destinations: Vec<AnchorRef>,
    #[serde(default)]
    pub avoid_tolls: bool,
}
#[derive(Debug, Serialize)]
pub struct ZoneMatrix {
    pub pin: ReleasePin,
    pub basis: &'static str,
    pub origins: Vec<AnchorRef>,
    pub destinations: Vec<AnchorRef>,
    pub zone_wide_reachability_verified: bool,
    pub stopping_permission_verified: bool,
    pub cost_model: &'static str,
    pub options: RouteOptions,
    /// Underlying search statistics, before rejecting mismatched anchor snaps.
    pub underlying_search_stats: MatrixStats,
    pub rows: Vec<Vec<ZoneCell>>,
}
#[derive(Debug, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ZoneCell {
    Reachable { metrics: TargetMetrics },
    AnchorSnapMismatch,
    NoOriginSnap,
    NoDestinationSnap,
    NoRouteUnderSnapPolicy,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DataMode {
    Synthetic,
    OperatorReplay,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scope {
    pub id: String,
    pub mode: DataMode,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VehicleFix {
    pub id: String,
    pub coordinate: Coordinate,
    pub fix_at_ms: i64,
    pub accuracy_m: f64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoadTimeRequest {
    pub pin: ReleasePin,
    pub scope: Scope,
    pub as_of_ms: i64,
    pub max_age_ms: i64,
    pub max_road_seconds: u32,
    pub pickup: Coordinate,
    #[serde(default)]
    pub avoid_tolls: bool,
    pub vehicles: Vec<VehicleFix>,
}
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SupplyStatus {
    Stale,
    LowAccuracy,
    OutsideRegionExtent,
    NotEvaluated,
    NoOriginSnap,
    NoPickupSnap,
    AmbiguousRoad,
    NoRouteUnderSnapPolicy,
    WithinModeledTime,
    AboveModeledTime,
}
#[derive(Debug, Serialize)]
pub struct SupplyResult {
    pub id: String,
    pub status: SupplyStatus,
    pub road_seconds: Option<f64>,
    pub distance_m: Option<f64>,
    pub origin_gap_m: Option<f64>,
    pub pickup_gap_m: Option<f64>,
    pub origin_edge_id: Option<u32>,
    pub pickup_edge_id: Option<u32>,
}
#[derive(Debug, Serialize)]
pub struct RoadTime {
    pub pin: ReleasePin,
    pub scope: Scope,
    pub as_of_ms: i64,
    pub max_age_ms: i64,
    pub max_road_seconds: u32,
    pub pickup: Coordinate,
    pub basis: &'static str,
    pub route_options: RouteOptions,
    pub evaluated_count: usize,
    pub candidate_set_complete: bool,
    pub availability_verified: bool,
    pub matched_direction_verified: bool,
    pub stopping_permission_verified: bool,
    pub results: Vec<SupplyResult>,
}
