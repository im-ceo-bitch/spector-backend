//! OSM adapter: normalize only sourced labels, addresses and geometries.
use crate::model::*;
use anyhow::{ensure, Context, Result};
use geo::{
    Contains, Geodesic, InteriorPoint, InterpolatePoint, LineString, MultiPolygon, Polygon,
    Validation,
};
use serde_json::{Map, Value};
use spector_map_data::{
    model::{Provider, Record, Reference},
    Snapshot,
};
use spector_road_graph::{model::Coordinate, storage, RoadGraph};
use std::collections::{BTreeMap, BTreeSet, HashMap};

const MAX_REFS: usize = 6_000_000;
const MAX_RELATIONS: usize = 100_000;
const MAX_GEOMETRY_REFS: usize = 4096;
const MAX_FIELD_BYTES: usize = 512;
type Tags = Map<String, Value>;

fn tag<'a>(t: &'a Tags, key: &str) -> Option<&'a str> {
    t.get(key).and_then(Value::as_str)
}
fn clean(s: &str) -> Option<String> {
    let s = s.trim();
    if s.is_empty()
        || s.len() > MAX_FIELD_BYTES
        || s.chars()
            .any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
    {
        None
    } else {
        Some(s.to_owned())
    }
}
fn value(t: &Tags, key: &str) -> Option<String> {
    tag(t, key).and_then(clean)
}
fn restriction(v: &str) -> bool {
    matches!(
        v,
        "no" | "private"
            | "customers"
            | "delivery"
            | "permit"
            | "destination"
            | "agricultural"
            | "forestry"
            | "emergency"
            | "no_stopping"
            | "no_parking"
            | "restricted"
    )
}
fn restricted(t: &Tags) -> bool {
    for key in [
        "access",
        "vehicle",
        "motor_vehicle",
        "motorcar",
        "taxi",
        "foot",
    ] {
        if tag(t, key).is_some_and(restriction) {
            return true;
        }
    }
    t.iter().any(|(k, v)| {
        let relevant = [
            "access",
            "vehicle",
            "motor_vehicle",
            "motorcar",
            "taxi",
            "foot",
            "parking",
            "stopping",
        ]
        .iter()
        .any(|prefix| k == prefix || k.starts_with(&format!("{prefix}:")));
        relevant
            && (k.contains(":conditional")
                || v.as_str().is_some_and(|v| v.split(';').any(restriction)))
    })
}
fn forbidden_pickup_way(t: &Tags) -> bool {
    restricted(t)
        || matches!(
            tag(t, "service"),
            Some("driveway" | "drive-through" | "emergency_access")
        )
        || matches!(tag(t, "stopping"), Some("no"))
        || matches!(tag(t, "parking"), Some("no" | "no_stopping" | "no_parking"))
        || matches!(tag(t,"construction"),Some(v) if !v.is_empty() && v!="no")
}
fn coordinate(r: &Record) -> Option<Coordinate> {
    let g = r.geometry.as_ref()?;
    if g.get("type")?.as_str()? != "Point" {
        return None;
    }
    let a = g.get("coordinates")?.as_array()?;
    Coordinate::new(a.first()?.as_f64()?, a.get(1)?.as_f64()?).ok()
}
fn category(t: &Tags, is_road: bool, kind: &str) -> Option<Category> {
    if tag(t, "disused") == Some("yes")
        || tag(t, "abandoned") == Some("yes")
        || tag(t, "construction").is_some_and(|s| s != "no")
        || tag(t, "building") == Some("construction")
    {
        return None;
    }
    let amenity = tag(t, "amenity");
    let tourism = tag(t, "tourism");
    if is_road {
        return Some(Category::Road);
    }
    if matches!(
        tag(t, "type"),
        Some("route" | "route_master" | "restriction" | "building")
    ) {
        return None;
    }
    if amenity == Some("taxi") {
        return Some(Category::TaxiStand);
    }
    if kind == "node" && tag(t, "entrance").is_some_and(|v| v != "no") {
        return Some(Category::Entrance);
    }
    if matches!(tag(t, "aeroway"), Some("aerodrome" | "terminal" | "gate")) {
        return Some(Category::Airport);
    }
    if matches!(
        tourism,
        Some("hotel" | "guest_house" | "hostel" | "motel" | "apartment")
    ) {
        return Some(Category::Hotel);
    }
    if amenity == Some("place_of_worship") {
        return Some(Category::Worship);
    }
    if matches!(
        tag(t, "shop"),
        Some("mall" | "supermarket" | "department_store")
    ) {
        return Some(Category::Shopping);
    }
    if matches!(amenity, Some("hospital" | "clinic"))
        || matches!(tag(t, "healthcare"), Some("hospital" | "clinic"))
    {
        return Some(Category::Hospital);
    }
    if matches!(amenity, Some("bus_station" | "ferry_terminal"))
        || matches!(
            tag(t, "public_transport"),
            Some("station" | "platform" | "stop_position")
        )
        || tag(t, "railway") == Some("station")
    {
        return Some(Category::Transport);
    }
    if tag(t, "place").is_some() || tag(t, "boundary") == Some("administrative") {
        return Some(Category::Settlement);
    }
    if t.keys().any(|k| k.starts_with("addr:")) {
        return Some(Category::Address);
    }
    if tag(t, "highway").is_some() {
        return None;
    }
    Some(Category::Other)
}
/// A closed linear way is not automatically an area (e.g. a circular track).
fn area_like(t: &Tags) -> bool {
    if tag(t, "area") == Some("no") {
        return false;
    }
    tag(t, "area") == Some("yes")
        || [
            "building",
            "landuse",
            "leisure",
            "amenity",
            "shop",
            "tourism",
            "office",
            "healthcare",
        ]
        .iter()
        .any(|k| tag(t, k).is_some_and(|v| v != "no"))
        || matches!(tag(t, "aeroway"), Some("terminal" | "aerodrome" | "apron"))
        || t.keys().any(|k| k.starts_with("addr:"))
}
/// Preserve only operator-selected localized labels, never aliases or addresses in tiles.
pub fn localized_labels(t: &Map<String, Value>, locales: &[String]) -> BTreeMap<String, String> {
    locales
        .iter()
        .filter(|l| !matches!(l.as_str(), "ar" | "en"))
        .filter_map(|lang| {
            let v = value(t, &format!("name:{lang}")).or_else(|| {
                if lang == "uz-Latn" {
                    value(t, "name:uz")
                } else {
                    None
                }
            })?;
            Some((lang.clone(), v))
        })
        .collect()
}
fn draft(r: &Record, is_road: bool, locales: &[String]) -> Option<Place> {
    let t = &r.properties;
    let category = category(t, is_road, &r.kind)?;
    let address = Address {
        building_number: value(t, "addr:housenumber"),
        street: value(t, "addr:street"),
        district: value(t, "addr:district").or_else(|| value(t, "addr:suburb")),
        city: value(t, "addr:city"),
        postcode: value(t, "addr:postcode"),
        unit: value(t, "addr:unit"),
        full: value(t, "addr:full"),
    };
    let name = value(t, "name");
    let name_ar = value(t, "name:ar");
    let name_en = value(t, "name:en");
    let names_by_locale = localized_labels(t, locales);
    let aliases = [
        "alt_name",
        "alt_name:ar",
        "alt_name:en",
        "official_name",
        "short_name",
        "ref",
    ]
    .into_iter()
    .filter_map(|k| tag(t, k))
    .flat_map(|s| s.split(';').take(6))
    .filter_map(clean)
    .take(12)
    .collect::<Vec<_>>();
    let named = name.is_some()
        || name_ar.is_some()
        || name_en.is_some()
        || !names_by_locale.is_empty()
        || !aliases.is_empty()
        || address.values().next().is_some();
    if !named && !matches!(category, Category::TaxiStand | Category::Entrance) {
        return None;
    }
    let pickup_evidence = r.kind == "node"
        && !restricted(t)
        && !t.contains_key("barrier")
        && (category == Category::TaxiStand
            || (category == Category::Entrance
                && matches!(
                    tag(t, "entrance"),
                    Some("main" | "yes" | "entrance" | "public")
                )));
    Some(Place {
        id: format!("{}:{}", r.kind, r.id),
        category,
        coordinate: Coordinate { lon: 0., lat: 0. },
        geometry_kind: GeometryKind::MappedPoint,
        name,
        name_ar,
        name_en,
        names_by_locale,
        aliases,
        address,
        pickup_evidence,
    })
}
fn ring(ids: &[i64], nodes: &HashMap<i64, Coordinate>) -> Option<LineString<f64>> {
    if ids.len() < 4 || ids.len() > MAX_GEOMETRY_REFS || ids.first() != ids.last() {
        return None;
    }
    let coords = ids
        .iter()
        .map(|id| nodes.get(id).map(|p| (p.lon, p.lat)))
        .collect::<Option<Vec<_>>>()?;
    Some(LineString::from(coords))
}
fn polygon_point(poly: &Polygon<f64>) -> Option<Coordinate> {
    if !poly.is_valid() {
        return None;
    }
    let p = poly.interior_point()?;
    if !poly.contains(&p) {
        return None;
    }
    Coordinate::new(p.x(), p.y()).ok()
}
/// Join unambiguous OSM endpoint references. GeoRust validates topology and
/// computes interior points; partial/branched/missing rings never get a fake centre.
fn join_rings(parts: Vec<Vec<i64>>) -> Option<Vec<Vec<i64>>> {
    let total = parts
        .iter()
        .try_fold(0usize, |n, p| n.checked_add(p.len()))?;
    if total > MAX_GEOMETRY_REFS {
        return None;
    }
    let mut result = Vec::new();
    let mut open = Vec::new();
    let mut ends: HashMap<i64, Vec<usize>> = HashMap::new();
    for p in parts {
        if p.len() < 2 {
            return None;
        }
        if p.first() == p.last() {
            result.push(p);
            continue;
        }
        let i = open.len();
        ends.entry(p[0]).or_default().push(i);
        ends.entry(*p.last()?).or_default().push(i);
        open.push(Some(p));
    }
    if ends.values().any(|v| v.len() != 2) {
        return None;
    }
    for i in 0..open.len() {
        let Some(mut chain) = open[i].take() else {
            continue;
        };
        while chain.first() != chain.last() {
            let last = *chain.last()?;
            let mut p = ends.get(&last)?.iter().find_map(|&j| open[j].take())?;
            if p.first() != Some(&last) {
                p.reverse();
            }
            if p.first() != Some(&last) {
                return None;
            }
            chain.extend(p.into_iter().skip(1));
        }
        result.push(chain);
    }
    Some(result)
}
fn relation_point(
    refs: &[Reference],
    ways: &HashMap<i64, Vec<i64>>,
    nodes: &HashMap<i64, Coordinate>,
) -> Option<(Coordinate, GeometryKind)> {
    // Explicit source label is a representative point, not an inferred address.
    if let Some(p) = refs
        .iter()
        .find(|r| r.kind == "node" && r.role.as_deref() == Some("label"))
        .and_then(|r| r.id.parse::<i64>().ok())
        .and_then(|id| nodes.get(&id))
    {
        return Some((*p, GeometryKind::RelationLabel));
    }
    let multi = relation_geometry(refs, ways, nodes)?;
    let p = multi.interior_point()?;
    if !multi.contains(&p) {
        return None;
    }
    Some((
        Coordinate::new(p.x(), p.y()).ok()?,
        GeometryKind::AreaInteriorPoint,
    ))
}
/// Assemble a complete validated OSM multipolygon for downstream map delivery.
pub fn relation_geometry(
    refs: &[Reference],
    ways: &HashMap<i64, Vec<i64>>,
    nodes: &HashMap<i64, Coordinate>,
) -> Option<MultiPolygon<f64>> {
    if refs.len() > MAX_GEOMETRY_REFS {
        return None;
    }
    let mut outer = Vec::new();
    let mut inner = Vec::new();
    let mut count = 0usize;
    for r in refs {
        if r.kind == "node" && matches!(r.role.as_deref(), Some("label" | "admin_centre")) {
            continue;
        }
        if r.kind != "way" {
            return None;
        }
        let points = ways.get(&r.id.parse::<i64>().ok()?)?;
        count = count.checked_add(points.len())?;
        if count > MAX_GEOMETRY_REFS {
            return None;
        }
        match r.role.as_deref() {
            Some("outer") => outer.push(points.clone()),
            Some("inner") => inner.push(points.clone()),
            _ => return None,
        }
    }
    let outers = join_rings(outer)?
        .into_iter()
        .map(|r| ring(&r, nodes).map(|line| Polygon::new(line, vec![])))
        .collect::<Option<Vec<_>>>()?;
    if outers.is_empty() || outers.len() > 64 || outers.iter().any(|p| !p.is_valid()) {
        return None;
    }
    let mut holes = vec![Vec::new(); outers.len()];
    for r in join_rings(inner)? {
        let line = ring(&r, nodes)?;
        let hole = Polygon::new(line.clone(), vec![]);
        if !hole.is_valid() {
            return None;
        }
        let parents: Vec<_> = outers
            .iter()
            .enumerate()
            .filter(|(_, p)| p.contains(&hole))
            .map(|(i, _)| i)
            .collect();
        if parents.len() != 1 {
            return None;
        }
        holes[parents[0]].push(line);
    }
    let polygons: Vec<_> = outers
        .into_iter()
        .zip(holes)
        .map(|(p, h)| Polygon::new(p.exterior().clone(), h))
        .collect();
    let multi = MultiPolygon::new(polygons);
    if !multi.is_valid() {
        return None;
    }
    Some(multi)
}
/// Reuse the same complete-ring validation for map areas.
pub fn way_polygon(ids: &[i64], nodes: &HashMap<i64, Coordinate>) -> Option<Polygon<f64>> {
    let polygon = Polygon::new(ring(ids, nodes)?, vec![]);
    polygon.is_valid().then_some(polygon)
}

fn push(
    graph: &RoadGraph,
    places: &mut Vec<Place>,
    stats: &mut BuildStats,
    mut p: Place,
    position: Option<(Coordinate, GeometryKind)>,
    total_text: &mut usize,
) -> Result<()> {
    let Some((position, kind)) = position else {
        stats.missing_or_invalid_geometry += 1;
        return Ok(());
    };
    if !graph.contains(position) {
        stats.outside_envelope += 1;
        return Ok(());
    }
    ensure!(
        places.len() < place_limit(graph.region()),
        "gazetteer place budget exceeded; split the region"
    );
    *total_text = total_text
        .checked_add(p.text_fields().map(str::len).sum::<usize>())
        .context("text size overflow")?;
    ensure!(
        *total_text <= MAX_TEXT_BYTES,
        "gazetteer text budget exceeded"
    );
    p.coordinate = position;
    p.geometry_kind = kind;
    if graph.region().motorcar() {
        p.pickup_evidence = false;
    }
    if p.pickup_evidence {
        stats.mapped_pickup_evidence += 1;
    }
    places.push(p);
    Ok(())
}

pub fn build(snapshot: &Snapshot, dataset: &str, graph: &RoadGraph) -> Result<Artifact> {
    let locales = graph
        .region()
        .policy()
        .map_or(&[][..], |p| p.locales.as_slice());
    let source = &graph.artifact().source;
    ensure!(
        source.dataset == dataset
            && source.region == snapshot.meta.manifest.region
            && source.map_release == snapshot.meta.manifest.release
            && source.manifest_sha256 == snapshot.meta.manifest_sha256,
        "snapshot/graph provenance mismatch"
    );
    let i = snapshot
        .meta
        .manifest
        .inputs
        .iter()
        .find(|i| i.dataset == dataset)
        .context("OSM dataset missing")?;
    ensure!(
        i.provider == Provider::OpenStreetMap
            && i.upstream_release == source.upstream_release
            && i.license == source.license
            && i.attribution == source.attribution,
        "source contract mismatch"
    );
    let mut road_edges: BTreeMap<i64, (f64, Coordinate)> = BTreeMap::new();
    for e in &graph.artifact().edges {
        if road_edges
            .get(&e.osm_way)
            .is_some_and(|(length, _)| *length >= e.length_m)
        {
            continue;
        }
        let a = graph.artifact().nodes[e.from as usize].coordinate;
        let b = graph.artifact().nodes[e.to as usize].coordinate;
        let p = Geodesic.point_at_ratio_between(a.point(), b.point(), 0.5);
        road_edges.insert(e.osm_way, (e.length_m, Coordinate::new(p.x(), p.y())?));
    }
    let mut stats = BuildStats::default();
    let mut nodes = HashMap::new();
    let mut ways = HashMap::new();
    let mut refs_count = 0usize;
    let mut places = Vec::new();
    let mut text_bytes = 0usize;
    let mut pending_text = 0usize;
    let mut pending_ways = Vec::new();
    let mut pending_relations = Vec::new();
    let mut excluded = BTreeSet::new();
    let mut seen_roads = BTreeSet::new();
    snapshot.for_each_dataset(dataset, |r| {
        match r.kind.as_str() {
            "node" => {
                stats.source_nodes += 1;
                ensure!(
                    stats.source_nodes <= graph.region().source_node_limit(),
                    "source node budget exceeded"
                );
                let position = coordinate(&r);
                if let Some(p) = position {
                    ensure!(
                        nodes.insert(r.id.parse::<i64>()?, p).is_none(),
                        "duplicate node"
                    );
                }
                if let Some(p) = draft(&r, false, locales) {
                    push(
                        graph,
                        &mut places,
                        &mut stats,
                        p,
                        position.map(|p| (p, GeometryKind::MappedPoint)),
                        &mut text_bytes,
                    )?;
                }
            }
            "way" => {
                stats.source_ways += 1;
                ensure!(
                    stats.source_ways <= graph.region().source_way_limit(),
                    "source way budget exceeded"
                );
                let id = r.id.parse::<i64>()?;
                refs_count = refs_count
                    .checked_add(r.references.len())
                    .context("ref count overflow")?;
                ensure!(refs_count <= MAX_REFS, "source reference budget exceeded");
                let refs = r
                    .references
                    .iter()
                    .map(|r| {
                        ensure!(r.kind == "node", "invalid way member");
                        Ok(r.id.parse::<i64>()?)
                    })
                    .collect::<Result<Vec<_>>>()?;
                let road = road_edges.get(&id);
                if road.is_some() {
                    seen_roads.insert(id);
                    if forbidden_pickup_way(&r.properties) {
                        excluded.insert(id);
                    }
                }
                if let Some(p) = draft(&r, road.is_some(), locales) {
                    if let Some((_, c)) = road {
                        push(
                            graph,
                            &mut places,
                            &mut stats,
                            p,
                            Some((*c, GeometryKind::RoadRepresentative)),
                            &mut text_bytes,
                        )?;
                    } else if area_like(&r.properties) {
                        ensure!(
                            pending_ways.len() + pending_relations.len() + places.len()
                                < place_limit(graph.region()),
                            "gazetteer candidate budget exceeded"
                        );
                        pending_text = pending_text
                            .checked_add(p.text_fields().map(str::len).sum::<usize>())
                            .context("pending text overflow")?;
                        pending_ways.push((id, p));
                    }
                }
                ensure!(ways.insert(id, refs).is_none(), "duplicate way");
            }
            "relation" => {
                stats.source_relations += 1;
                ensure!(
                    stats.source_relations <= MAX_RELATIONS,
                    "source relation budget exceeded"
                );
                refs_count = refs_count
                    .checked_add(r.references.len())
                    .context("ref count overflow")?;
                ensure!(refs_count <= MAX_REFS, "source reference budget exceeded");
                if matches!(
                    tag(&r.properties, "type"),
                    Some("multipolygon" | "boundary")
                ) {
                    if let Some(p) = draft(&r, false, locales) {
                        ensure!(
                            pending_ways.len() + pending_relations.len() + places.len()
                                < place_limit(graph.region()),
                            "gazetteer candidate budget exceeded"
                        );
                        if r.references.len() <= MAX_GEOMETRY_REFS {
                            pending_text = pending_text
                                .checked_add(p.text_fields().map(str::len).sum::<usize>())
                                .context("pending text overflow")?;
                            pending_relations.push((r.references, p));
                        } else {
                            stats.missing_or_invalid_geometry += 1;
                        }
                    }
                }
            }
            _ => {}
        }
        ensure!(
            places.len() + pending_ways.len() + pending_relations.len()
                <= place_limit(graph.region()),
            "gazetteer candidate budget exceeded"
        );
        ensure!(
            pending_text
                .checked_add(text_bytes)
                .is_some_and(|n| n <= MAX_TEXT_BYTES),
            "gazetteer text budget exceeded"
        );
        Ok(())
    })?;
    ensure!(
        seen_roads.len() == road_edges.len(),
        "graph road absent from pinned snapshot"
    );
    for (id, p) in pending_ways {
        let point = ways
            .get(&id)
            .and_then(|ids| ring(ids, &nodes))
            .and_then(|line| polygon_point(&Polygon::new(line, vec![])))
            .map(|p| (p, GeometryKind::AreaInteriorPoint));
        push(graph, &mut places, &mut stats, p, point, &mut text_bytes)?;
    }
    for (refs, p) in pending_relations {
        push(
            graph,
            &mut places,
            &mut stats,
            p,
            relation_point(&refs, &ways, &nodes),
            &mut text_bytes,
        )?;
    }
    places.sort_by(|a, b| a.id.cmp(&b.id));
    stats.indexed_places = places.len();
    stats.pickup_excluded_ways = excluded.len();
    Ok(Artifact {
        schema_version: if graph.region().is_legacy() {
            SCHEMA
        } else {
            2
        },
        profile: if graph.region().is_legacy() {
            PROFILE
        } else {
            REGIONAL_PROFILE
        }
        .into(),
        region_policy: graph.region().policy().cloned(),
        source: source.clone(),
        graph_sha256: storage::fingerprint(graph.artifact())?,
        stats,
        places,
        excluded_pickup_ways: excluded.into_iter().collect(),
    })
}
