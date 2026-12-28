//! OSM-to-visual-feature adapter. Graph membership is not legal access or pickup approval.
use crate::model::Stats;
use anyhow::{ensure, Context, Result};
use geo::{BoundingRect, Coord, Geometry, LineString, MultiLineString, MultiPolygon, Rect};
use serde_json::{Map, Value};
use spector_geocoding::{
    model::{Artifact, Category},
    relation_geometry, way_polygon,
};
use spector_map_data::{
    model::{Provider, Reference},
    Snapshot,
};
use spector_road_graph::{model::Coordinate, RoadGraph};
use std::collections::{BTreeMap, HashMap, HashSet};
use tile_grid::Tms;

fn feature_limit(graph: &RoadGraph) -> usize {
    if graph.region().is_legacy() {
        350_000
    } else {
        650_000
    }
}
const MAX_VERTICES: usize = 8_000_000;
const MAX_REFS: usize = 6_000_000;
const MAX_TEXT: usize = 128 * 1024 * 1024;
type Tags = Map<String, Value>;

/// Preserve only observed OSM structure tags. Missing and unsupported values
/// remain absent. The fallback drawing order is not an observed elevation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct RoadStructure {
    pub bridge: Option<bool>,
    pub tunnel: Option<bool>,
    pub layer: Option<i8>,
}
impl RoadStructure {
    fn from_tags(t: &Tags) -> Self {
        let flag = |key| match tag(t, key)?.trim() {
            "yes" | "true" | "1" => Some(true),
            "no" | "false" | "0" => Some(false),
            "viaduct" | "aqueduct" | "movable" | "boardwalk" | "cantilever" | "covered"
            | "trestle" | "low_water_crossing"
                if key == "bridge" =>
            {
                Some(true)
            }
            "building_passage" | "culvert" | "avalanche_protector" | "flooded"
                if key == "tunnel" =>
            {
                Some(true)
            }
            _ => None,
        };
        Self {
            bridge: flag("bridge"),
            tunnel: flag("tunnel"),
            layer: tag(t, "layer")
                .and_then(|s| s.trim().parse::<i8>().ok())
                .filter(|n| n.abs_diff(0) <= crate::model::MAX_ROAD_LAYER),
        }
    }
    pub fn draw_level(self) -> i8 {
        self.layer.unwrap_or_else(|| {
            i8::from(self.bridge == Some(true)) - i8::from(self.tunnel == Some(true))
        })
    }
}

#[derive(Clone)]
pub(crate) struct Feature {
    pub layer: &'static str,
    pub class: String,
    pub min_zoom: u8,
    pub osm_id: String,
    pub names: [Option<String>; 3],
    pub number: Option<String>,
    pub names_by_locale: BTreeMap<String, String>,
    pub graph_member: Option<bool>,
    pub structure: RoadStructure,
    pub height_m: Option<f64>,
    pub source_attribution: Option<String>,
    pub geometry: Geometry<f64>,
    pub envelope: Rect<f64>,
}
fn tag<'a>(tags: &'a Tags, key: &str) -> Option<&'a str> {
    tags.get(key).and_then(Value::as_str)
}
fn clean(s: &str) -> Option<String> {
    let s = s.trim();
    (!s.is_empty()
        && s.len() <= 512
        && !s
            .chars()
            .any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')))
    .then(|| s.to_owned())
}
pub(crate) use spector_geocoding::card::valid_house_number as valid_number;

fn explicit_number(tags: &Tags) -> Option<String> {
    if matches!(tag(tags, "access"), Some("no" | "private"))
        || matches!(
            tag(tags, "building"),
            Some("construction" | "demolished" | "abandoned")
        )
        || tag(tags, "disused") == Some("yes")
        || tag(tags, "abandoned") == Some("yes")
        || tag(tags, "construction").is_some_and(|c| c != "no")
        || tags.contains_key("addr:interpolation")
    {
        return None;
    }
    let number = tag(tags, "addr:housenumber")?.trim();
    valid_number(number).then(|| number.to_owned())
}

fn area_anchor(polygon: &MultiPolygon<f64>) -> Option<Coordinate> {
    use geo::{Contains, InteriorPoint};
    let point = polygon.interior_point()?;
    if !polygon.contains(&point) {
        return None;
    }
    Coordinate::new(point.x(), point.y()).ok()
}
fn names(t: &Tags) -> [Option<String>; 3] {
    ["name", "name:ar", "name:en"].map(|key| tag(t, key).and_then(clean))
}
fn road_zoom(class: &str) -> Option<u8> {
    Some(match class {
        "motorway" | "trunk" | "motorway_link" | "trunk_link" => 8,
        "primary" | "primary_link" => 10,
        "secondary" | "secondary_link" => 11,
        "tertiary" | "tertiary_link" => 12,
        "residential" | "unclassified" | "living_street" => 13,
        "service" => 14,
        "pedestrian" | "footway" | "path" | "steps" | "cycleway" | "track" => 15,
        _ => return None,
    })
}
fn area(t: &Tags) -> Option<(&'static str, String, u8)> {
    let natural = tag(t, "natural");
    let landuse = tag(t, "landuse");
    if natural == Some("water")
        || landuse == Some("reservoir")
        || tag(t, "waterway") == Some("riverbank")
    {
        return Some(("water", "water".into(), 10));
    }
    if let Some(b) =
        tag(t, "building").filter(|s| !matches!(*s, "no" | "construction" | "demolished"))
    {
        return Some(("buildings", clean(b)?, 15));
    }
    if let Some(c) = landuse.filter(|s| {
        matches!(
            *s,
            "residential"
                | "commercial"
                | "retail"
                | "industrial"
                | "grass"
                | "forest"
                | "cemetery"
                | "recreation_ground"
                | "farmland"
                | "railway"
        )
    }) {
        return Some(("landuse", c.into(), 11));
    }
    if let Some(c) = natural.filter(|s| matches!(*s, "wood" | "scrub" | "sand" | "grassland")) {
        return Some(("landuse", c.into(), 11));
    }
    if matches!(tag(t, "leisure"), Some("park" | "garden" | "pitch")) {
        return Some(("landuse", tag(t, "leisure")?.into(), 13));
    }
    None
}
fn category(c: Category) -> Option<(&'static str, u8)> {
    Some(match c {
        Category::Address | Category::Road | Category::Other => return None,
        Category::Settlement => ("settlement", 8),
        Category::Airport => ("airport", 10),
        Category::Transport => ("transport", 13),
        Category::Worship => ("worship", 13),
        Category::Hospital => ("hospital", 13),
        Category::Hotel => ("hotel", 14),
        Category::Shopping => ("shopping", 14),
        Category::TaxiStand => ("mapped_taxi_stand", 16),
        Category::Entrance => ("mapped_entrance", 16),
    })
}
struct Draft {
    layer: &'static str,
    class: String,
    min_zoom: u8,
    osm_id: String,
    names: [Option<String>; 3],
    number: Option<String>,
    names_by_locale: BTreeMap<String, String>,
    graph_member: Option<bool>,
    structure: RoadStructure,
    height_m: Option<f64>,
    source_attribution: Option<String>,
}
impl Draft {
    fn new(
        kind: &'static str,
        class: String,
        min_zoom: u8,
        id: String,
        tags: &Tags,
        locales: &[String],
    ) -> Self {
        Self {
            layer: kind,
            class,
            min_zoom,
            osm_id: id,
            number: if kind == "buildings" && !locales.is_empty() {
                explicit_number(tags)
            } else {
                None
            },
            names_by_locale: if kind == "buildings" {
                BTreeMap::new()
            } else {
                spector_geocoding::localized_labels(tags, locales)
            },
            names: if kind == "buildings" {
                [None, None, None]
            } else {
                names(tags)
            },
            graph_member: None,
            structure: if kind == "roads" {
                RoadStructure::from_tags(tags)
            } else {
                RoadStructure::default()
            },
            height_m: if kind == "buildings" {
                tag(tags, "height")
                    .and_then(|v| {
                        v.trim()
                            .strip_suffix(" m")
                            .unwrap_or(v.trim())
                            .parse::<f64>()
                            .ok()
                    })
                    .filter(|v| v.is_finite() && *v > 0. && *v <= 1000.)
            } else {
                None
            },
            source_attribution: None,
        }
    }
}
struct Collector<'a> {
    graph: &'a RoadGraph,
    grid: &'a Tms,
    features: Vec<Feature>,
    bounds: Option<Rect<f64>>,
    vertices: usize,
    text: usize,
}
impl Collector<'_> {
    fn push_number(&mut self, id: String, number: String, coordinate: Coordinate) -> Result<()> {
        if self.graph.region().is_legacy() || !self.graph.region().contains(coordinate) {
            return Ok(());
        }
        self.push(
            Draft {
                layer: "addresses",
                class: "house_number".into(),
                min_zoom: crate::model::NUMBER_ZOOM,
                osm_id: id,
                number: Some(number),
                names: [None, None, None],
                names_by_locale: BTreeMap::new(),
                graph_member: None,
                structure: RoadStructure::default(),
                height_m: None,
                source_attribution: None,
            },
            Geometry::Point(coordinate.point()),
        )
    }
    fn push_area(&mut self, mut d: Draft, polygon: MultiPolygon<f64>) -> Result<()> {
        if let Some(number) = d.number.take() {
            if let Some(anchor) = area_anchor(&polygon) {
                self.push_number(d.osm_id.clone(), number, anchor)?;
            }
        }
        self.push(d, Geometry::MultiPolygon(polygon))
    }
    fn push(&mut self, mut d: Draft, geometry: Geometry<f64>) -> Result<()> {
        use geo::{CoordsIter, MapCoords};
        if !self.graph.region().is_legacy() && matches!(d.layer, "places" | "overture_places") {
            crate::style::clean_poi_labels(&mut d.names, &mut d.names_by_locale);
        }
        ensure!(
            self.features.len() < feature_limit(self.graph),
            "visual feature budget exceeded; split region"
        );
        self.vertices += geometry.coords_count();
        ensure!(
            self.vertices <= MAX_VERTICES,
            "visual vertex budget exceeded; split region"
        );
        self.text += d.osm_id.len()
            + d.class.len()
            + d.number.as_ref().map_or(0, String::len)
            + d.names.iter().flatten().map(String::len).sum::<usize>()
            + d.names_by_locale
                .iter()
                .map(|(k, v)| k.len() + v.len())
                .sum::<usize>();
        ensure!(self.text <= MAX_TEXT, "visual text budget exceeded");
        let rect = geometry.bounding_rect().context("empty geometry")?;
        let rect = if let Some(b) = self.bounds {
            Rect::new(
                Coord {
                    x: b.min().x.min(rect.min().x),
                    y: b.min().y.min(rect.min().y),
                },
                Coord {
                    x: b.max().x.max(rect.max().x),
                    y: b.max().y.max(rect.max().y),
                },
            )
        } else {
            rect
        };
        self.bounds = Some(rect);
        let geometry = geometry.try_map_coords(|p| -> Result<Coord<f64>> {
            ensure!(
                self.graph
                    .region()
                    .graph_contains(Coordinate::new(p.x, p.y)?),
                "feature outside operational envelope"
            );
            let c = self.grid.xy(p.x, p.y)?;
            Ok(Coord { x: c.x, y: c.y })
        })?;
        let envelope = geometry
            .bounding_rect()
            .context("empty projected geometry")?;
        self.features.push(Feature {
            layer: d.layer,
            class: d.class,
            min_zoom: d.min_zoom,
            osm_id: d.osm_id,
            names: d.names,
            number: d.number,
            names_by_locale: d.names_by_locale,
            graph_member: d.graph_member,
            structure: d.structure,
            height_m: d.height_m,
            source_attribution: d.source_attribution,
            geometry,
            envelope,
        });
        Ok(())
    }
}
pub(crate) fn collect(
    snapshot: &Snapshot,
    graph: &RoadGraph,
    gazetteer: &Artifact,
    grid: &Tms,
    fusion: Option<&crate::fusion::Selection>,
) -> Result<(Vec<Feature>, [f64; 4], Stats)> {
    let source = &graph.artifact().source;
    let locales = graph
        .region()
        .policy()
        .map_or(&[][..], |p| p.locales.as_slice());
    ensure!(
        source.region == snapshot.meta.manifest.region
            && source.map_release == snapshot.meta.manifest.release
            && source.manifest_sha256 == snapshot.meta.manifest_sha256,
        "snapshot/graph provenance mismatch"
    );
    let i = snapshot
        .meta
        .manifest
        .inputs
        .iter()
        .find(|i| i.dataset == source.dataset)
        .context("missing source dataset")?;
    ensure!(
        i.provider == Provider::OpenStreetMap
            && i.upstream_release == source.upstream_release
            && i.license == source.license
            && i.attribution == source.attribution,
        "source metadata mismatch"
    );
    spector_geocoding::storage::validate(gazetteer)?;
    ensure!(
        gazetteer.source == *source
            && gazetteer.region_policy.as_ref() == graph.region().policy()
            && gazetteer.graph_sha256
                == spector_road_graph::storage::fingerprint(graph.artifact())?,
        "gazetteer/graph provenance mismatch"
    );
    let graph_ways: HashSet<_> = graph.artifact().edges.iter().map(|e| e.osm_way).collect();
    let mut stats = Stats::default();
    let mut refs = 0usize;
    let mut pending_text = 0usize;
    let mut nodes: HashMap<i64, Coordinate> = HashMap::new();
    let mut ways: HashMap<i64, Vec<i64>> = HashMap::new();
    let mut node_numbers = Vec::new();
    let mut lines = Vec::<(i64, Draft)>::new();
    let mut areas = Vec::<(i64, Draft)>::new();
    let mut relations = Vec::<(Vec<Reference>, Draft)>::new();
    snapshot.for_each_dataset(&source.dataset, |r| {
        refs = refs
            .checked_add(r.references.len())
            .context("reference overflow")?;
        ensure!(refs <= MAX_REFS, "source reference budget exceeded");
        let id = r.id.parse::<i64>()?;
        let object = format!("{}:{}", r.kind, r.id);
        let old_lengths = (lines.len(), areas.len(), relations.len());
        match r.kind.as_str() {
            "node" => {
                stats.source_nodes += 1;
                ensure!(
                    stats.source_nodes <= graph.region().source_node_limit(),
                    "node budget exceeded"
                );
                if let Some(c) = r
                    .geometry
                    .as_ref()
                    .filter(|g| g["type"] == "Point")
                    .and_then(|g| g["coordinates"].as_array())
                    .and_then(|p| Coordinate::new(p.first()?.as_f64()?, p.get(1)?.as_f64()?).ok())
                    .filter(|p| graph.region().graph_contains(*p))
                {
                    ensure!(nodes.insert(id, c).is_none(), "duplicate node");
                    if !graph.region().is_legacy() {
                        if let Some(number) = explicit_number(&r.properties) {
                            pending_text += object.len() + number.len();
                            node_numbers.push((object, number, c));
                        }
                    }
                }
            }
            "way" => {
                stats.source_ways += 1;
                ensure!(
                    stats.source_ways <= graph.region().source_way_limit(),
                    "way budget exceeded"
                );
                let points = r
                    .references
                    .iter()
                    .map(|r| {
                        ensure!(r.kind == "node", "invalid way reference");
                        Ok(r.id.parse::<i64>()?)
                    })
                    .collect::<Result<Vec<_>>>()?;
                ensure!(ways.insert(id, points).is_none(), "duplicate way");
                if tag(&r.properties, "area") != Some("yes") {
                    if let Some((class, z)) =
                        tag(&r.properties, "highway").and_then(|c| Some((c, road_zoom(c)?)))
                    {
                        let mut d = Draft::new(
                            "roads",
                            class.into(),
                            z,
                            object.clone(),
                            &r.properties,
                            locales,
                        );
                        d.graph_member = Some(graph_ways.contains(&id));
                        lines.push((id, d));
                    }
                    if let Some(c) = tag(&r.properties, "railway")
                        .filter(|c| matches!(*c, "rail" | "light_rail" | "subway" | "tram"))
                    {
                        lines.push((
                            id,
                            Draft::new(
                                "railways",
                                c.into(),
                                12,
                                object.clone(),
                                &r.properties,
                                locales,
                            ),
                        ));
                    }
                    if let Some(c) =
                        tag(&r.properties, "aeroway").filter(|c| matches!(*c, "runway" | "taxiway"))
                    {
                        lines.push((
                            id,
                            Draft::new(
                                "aviation",
                                c.into(),
                                if c == "runway" { 10 } else { 14 },
                                object.clone(),
                                &r.properties,
                                locales,
                            ),
                        ));
                    }
                    if let Some(c) = tag(&r.properties, "waterway")
                        .filter(|c| matches!(*c, "river" | "stream" | "canal" | "drain"))
                    {
                        lines.push((
                            id,
                            Draft::new(
                                "waterways",
                                c.into(),
                                12,
                                object.clone(),
                                &r.properties,
                                locales,
                            ),
                        ));
                    }
                }
                if tag(&r.properties, "area") != Some("no") {
                    if let Some((kind, class, z)) = area(&r.properties) {
                        areas.push((
                            id,
                            Draft::new(kind, class, z, object, &r.properties, locales),
                        ));
                    }
                }
            }
            "relation" => {
                stats.source_relations += 1;
                ensure!(
                    stats.source_relations <= 100_000,
                    "relation budget exceeded"
                );
                if tag(&r.properties, "type") == Some("multipolygon") {
                    if let Some((kind, class, z)) = area(&r.properties) {
                        relations.push((
                            r.references,
                            Draft::new(kind, class, z, object, &r.properties, locales),
                        ));
                    }
                }
            }
            _ => {}
        }
        // Bound candidate memory before assembling geometry.
        for d in lines[old_lengths.0..]
            .iter()
            .map(|(_, d)| d)
            .chain(areas[old_lengths.1..].iter().map(|(_, d)| d))
            .chain(relations[old_lengths.2..].iter().map(|(_, d)| d))
        {
            pending_text += d.osm_id.len()
                + d.class.len()
                + d.number.as_ref().map_or(0, String::len)
                + d.names.iter().flatten().map(String::len).sum::<usize>()
                + d.names_by_locale
                    .iter()
                    .map(|(k, v)| k.len() + v.len())
                    .sum::<usize>();
        }
        ensure!(
            pending_text <= MAX_TEXT
                && lines.len() + areas.len() + relations.len() + node_numbers.len()
                    <= feature_limit(graph),
            "visual candidate budget exceeded"
        );
        Ok(())
    })?;
    let mut collector = Collector {
        graph,
        grid,
        features: vec![],
        bounds: None,
        vertices: 0,
        text: 0,
    };
    for (id, number, coordinate) in node_numbers {
        collector.push_number(id, number, coordinate)?;
    }
    // Valid multipolygon outer ways must not be painted twice in the same layer.
    let mut covered = HashSet::new();
    for (refs, d) in relations {
        if let Some(p) = relation_geometry(&refs, &ways, &nodes) {
            for r in &refs {
                if r.kind == "way" && matches!(r.role.as_deref(), Some("outer" | "inner")) {
                    covered.insert((d.layer, r.id.parse::<i64>()?));
                }
            }
            collector.push_area(d, p)?;
        } else {
            stats.skipped_invalid_geometry += 1;
        }
    }
    for (id, d) in areas {
        if covered.contains(&(d.layer, id)) {
            continue;
        }
        if let Some(p) = way_polygon(&ways[&id], &nodes) {
            collector.push_area(d, MultiPolygon(vec![p]))?;
        } else {
            stats.skipped_invalid_geometry += 1;
        }
    }
    for (id, d) in lines {
        let refs = &ways[&id];
        if refs.len() > 4096 || refs.len() < 2 {
            stats.skipped_invalid_geometry += 1;
            continue;
        }
        let Some(mut p) = refs
            .iter()
            .map(|i| nodes.get(i).map(|p| Coord { x: p.lon, y: p.lat }))
            .collect::<Option<Vec<_>>>()
        else {
            stats.skipped_invalid_geometry += 1;
            continue;
        };
        p.dedup();
        if p.len() < 2 {
            stats.skipped_invalid_geometry += 1;
            continue;
        }
        collector.push(
            d,
            Geometry::MultiLineString(MultiLineString(vec![LineString(p)])),
        )?;
    }
    for p in &gazetteer.places {
        let Some((class, min_zoom)) = category(p.category) else {
            continue;
        };
        let names = [p.name.clone(), p.name_ar.clone(), p.name_en.clone()];
        // Never export address fields, private names of unclassified objects or aliases.
        if names.iter().all(Option::is_none)
            && p.names_by_locale.is_empty()
            && !matches!(p.category, Category::TaxiStand | Category::Entrance)
        {
            continue;
        }
        collector.push(
            Draft {
                layer: "places",
                number: None,
                class: class.into(),
                min_zoom,
                osm_id: p.id.clone(),
                names,
                names_by_locale: p.names_by_locale.clone(),
                graph_member: None,
                structure: RoadStructure::default(),
                height_m: None,
                source_attribution: None,
            },
            Geometry::Point(p.coordinate.point()),
        )?;
    }
    if let Some(fusion) = fusion {
        fusion.validate_region(graph.region())?;
        snapshot.for_each_dataset(&fusion.provenance.dataset, |r| {
            if let Some(((class, names, position, attribution), names_by_locale)) =
                fusion.regional_feature(&r, graph.region())?
            {
                collector.push(
                    Draft {
                        layer: "overture_places",
                        number: None,
                        class,
                        min_zoom: 14,
                        osm_id: r.id.clone(),
                        names,
                        names_by_locale,
                        graph_member: None,
                        structure: RoadStructure::default(),
                        height_m: None,
                        source_attribution: Some(attribution),
                    },
                    Geometry::Point(position.point()),
                )?;
                stats.overture_features += 1;
            }
            Ok(())
        })?;
    }
    collector
        .features
        .sort_by(|a, b| (a.layer, &a.osm_id).cmp(&(b.layer, &b.osm_id)));
    let b = collector.bounds.context("no supported visual features")?;
    stats.source_features = collector.features.len();
    for f in &collector.features {
        if f.layer == "roads" {
            stats.road_levels.insert(f.structure.draw_level());
        }
        *stats.source_layers.entry(f.layer.into()).or_default() += 1;
    }
    Ok((
        collector.features,
        [b.min().x, b.min().y, b.max().x, b.max().y],
        stats,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn house_number_filters_sensitive_malformed_and_ambiguous_tags() {
        for ok in ["12", "17А", "2/1", "٧٣٢٤", "۱۲۳", "5-б", "026A"] {
            assert_eq!(
                explicit_number(json!({"addr:housenumber":ok}).as_object().unwrap()).as_deref(),
                Some(ok)
            );
        }
        for bad in [
            "",
            "Riyadh",
            "+998 90 123 45 67",
            "123456789",
            "12 Main St",
            "3;5",
            "1\n2",
            "1\u{202e}2",
            "12-",
        ] {
            assert!(!valid_number(bad), "{bad:?}");
        }
        for tags in [
            json!({"addr:unit":"3"}),
            json!({"addr:housenumber":"10","access":"private"}),
            json!({"addr:housenumber":"10","addr:interpolation":"all"}),
            json!({"addr:housenumber":"10","building":"demolished"}),
        ] {
            assert!(explicit_number(tags.as_object().unwrap()).is_none());
        }
    }

    #[test]
    fn house_number_anchor_avoids_courtyard() {
        use geo::{Contains, Polygon};
        let outer = Rect::new((1., 1.), (4., 4.)).to_polygon();
        let hole = Rect::new((2., 2.), (3., 3.)).to_polygon();
        let area = MultiPolygon(vec![Polygon::new(
            outer.exterior().clone(),
            vec![hole.exterior().clone()],
        )]);
        let p = area_anchor(&area).unwrap().point();
        assert!(area.contains(&p) && !hole.contains(&p));
        assert!(area_anchor(&MultiPolygon(vec![])).is_none());
    }

    #[test]
    fn road_levels_keep_explicit_zero_and_unknown_separate() {
        let read = |tags: Value| RoadStructure::from_tags(tags.as_object().unwrap());
        let bridge = read(json!({"bridge":"viaduct","tunnel":"no","layer":"+2"}));
        assert_eq!(
            (
                bridge.bridge,
                bridge.tunnel,
                bridge.layer,
                bridge.draw_level()
            ),
            (Some(true), Some(false), Some(2), 2)
        );
        let passage = read(json!({"tunnel":"building_passage"}));
        assert_eq!((passage.layer, passage.draw_level()), (None, -1));
        assert_eq!(read(json!({"bridge":"yes","layer":"0"})).draw_level(), 0);
        assert_eq!(read(json!({"bridge":"yes","tunnel":"yes"})).draw_level(), 0);
        for layer in ["999999", "-128", "1;2", "1.5", "level one"] {
            assert_eq!(
                read(json!({"bridge":"proposed","tunnel":"unknown","layer":layer})),
                RoadStructure::default()
            );
        }
    }
}
