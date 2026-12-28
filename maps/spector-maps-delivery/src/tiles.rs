//! WebMercator tile indexing, GeoRust clipping, GeoZero MVT encoding.
use crate::{
    model::{Options, BUFFER, EXTENT, MAX_TILE_BYTES},
    source::Feature,
};
use anyhow::{ensure, Result};
use geo::orient::Direction;
use geo::{
    Area, BooleanOps, Coord, CoordsIter, Geometry, LineString, MultiLineString, MultiPolygon,
    Orient, Point, Polygon, Rect, Simplify, Validation,
};
use geozero::{
    mvt::{tile, Message, TagsBuilder, Tile, TileValue},
    ToMvt,
};
use pmtiles::{TileCoord, TileId};
use rstar::{primitives::GeomWithData, RTree, AABB};
use std::collections::BTreeMap;
use tile_grid::{BoundingBox, Tms, Xyz};

pub(crate) fn enumerate(grid: &Tms, bounds: [f64; 4], options: Options) -> Result<Vec<TileCoord>> {
    options.validate()?;
    let [w, s, e, n] = bounds;
    let mut coords = Vec::new();
    for z in options.min_zoom..=options.max_zoom {
        let a = grid.tile(w, n, z)?;
        let b = grid.tile(e, s, z)?;
        let count = (b.x - a.x + 1)
            .checked_mul(b.y - a.y + 1)
            .ok_or_else(|| anyhow::anyhow!("tile count overflow"))?;
        ensure!(
            count <= options.max_tiles.saturating_sub(coords.len()) as u64,
            "tile budget exceeded; split regional extract or lower max zoom"
        );
        for x in a.x..=b.x {
            for y in a.y..=b.y {
                coords.push(TileCoord::new(z, x as u32, y as u32)?);
            }
        }
    }
    coords.sort_by_key(|c| TileId::from(*c));
    Ok(coords)
}
type Indexed = GeomWithData<RectIndex, usize>;
#[derive(Clone)]
struct RectIndex(AABB<[f64; 2]>);
impl rstar::RTreeObject for RectIndex {
    type Envelope = AABB<[f64; 2]>;
    fn envelope(&self) -> Self::Envelope {
        self.0
    }
}
fn envelope(r: Rect<f64>) -> AABB<[f64; 2]> {
    AABB::from_corners([r.min().x, r.min().y], [r.max().x, r.max().y])
}
pub(crate) struct Renderer<'a> {
    graph_field: &'static str,
    features: &'a [Feature],
    grid: &'a Tms,
    index: RTree<Indexed>,
}
fn quantize(p: Coord<f64>, b: &BoundingBox) -> Coord<f64> {
    Coord {
        x: ((p.x - b.left) * f64::from(EXTENT) / (b.right - b.left)).round(),
        y: ((b.top - p.y) * f64::from(EXTENT) / (b.top - b.bottom)).round(),
    }
}
fn line(l: &LineString<f64>, b: &BoundingBox) -> LineString<f64> {
    let mut points: Vec<_> = l.0.iter().map(|p| quantize(*p, b)).collect();
    points.dedup();
    LineString(points)
}
fn polygon(p: Polygon<f64>, b: &BoundingBox) -> Option<Polygon<f64>> {
    let ext = line(p.exterior(), b);
    if ext.0.len() < 4 || Polygon::new(ext.clone(), vec![]).unsigned_area() == 0. {
        return None;
    }
    let mut holes = Vec::new();
    for h in p.interiors() {
        let ring = line(h, b);
        if ring.0.len() >= 4 && Polygon::new(ring.clone(), vec![]).unsigned_area() > 0. {
            holes.push(ring);
        }
    }
    let p = Polygon::new(ext, holes);
    p.is_valid().then(|| p.orient(Direction::Default))
}
fn clipped(
    f: &Feature,
    b: &BoundingBox,
    clip: &Polygon<f64>,
    grid: &Tms,
    xyz: &Xyz,
) -> Option<Geometry<f64>> {
    match &f.geometry {
        Geometry::Point(p) => {
            if grid.xy_tile(p.x(), p.y(), xyz.z) != *xyz {
                return None;
            }
            let q = quantize(p.0, b);
            Some(Geometry::Point(Point(q)))
        }
        Geometry::MultiLineString(l) => {
            let l = MultiLineString(
                clip.clip(l, false)
                    .0
                    .iter()
                    .map(|l| {
                        let l = if xyz.z < 13 {
                            l.simplify((b.right - b.left) / f64::from(EXTENT) * 1.0)
                        } else {
                            l.clone()
                        };
                        line(&l, b)
                    })
                    .filter(|l| l.0.len() >= 2)
                    .collect(),
            );
            (!l.0.is_empty()).then_some(Geometry::MultiLineString(l))
        }
        Geometry::MultiPolygon(p) => {
            let p = MultiPolygon(
                clip.intersection(p)
                    .0
                    .into_iter()
                    .filter_map(|p| polygon(p, b))
                    .collect(),
            );
            (!p.0.is_empty() && p.is_valid()).then_some(Geometry::MultiPolygon(p))
        }
        _ => None,
    }
}
impl<'a> Renderer<'a> {
    pub(crate) fn new(features: &'a [Feature], grid: &'a Tms, graph_field: &'static str) -> Self {
        let index = RTree::bulk_load(
            features
                .iter()
                .enumerate()
                .map(|(i, f)| GeomWithData::new(RectIndex(envelope(f.envelope)), i))
                .collect(),
        );
        Self {
            graph_field,
            features,
            grid,
            index,
        }
    }
    pub(crate) fn tile(&self, c: TileCoord) -> Result<(Vec<u8>, usize)> {
        let xyz = Xyz::new(c.x() as u64, c.y() as u64, c.z());
        let b = self.grid.xy_bounds(&xyz);
        let pad = (b.right - b.left) * BUFFER / f64::from(EXTENT);
        let rect = Rect::new((b.left - pad, b.bottom - pad), (b.right + pad, b.top + pad));
        let clip = rect.to_polygon();
        let mut candidates: Vec<_> = self
            .index
            .locate_in_envelope_intersecting(&envelope(rect))
            .filter(|f| self.features[f.data].min_zoom <= xyz.z)
            .map(|f| f.data)
            .take(40_001)
            .collect();
        ensure!(candidates.len() <= 40_000, "tile candidate budget exceeded");
        candidates.sort_unstable();
        let mut layers: BTreeMap<&str, (TagsBuilder, Vec<tile::Feature>)> = BTreeMap::new();
        let mut count = 0usize;
        let mut vertices = 0usize;
        for i in candidates {
            let f = &self.features[i];
            let Some(g) = clipped(f, &b, &clip, self.grid, &xyz) else {
                continue;
            };
            count += 1;
            vertices += g.coords_count();
            ensure!(
                count <= 10_000 && vertices <= 250_000,
                "tile feature/vertex budget exceeded; adjust regional profile"
            );
            let mut feature = g.to_mvt_unscaled()?;
            let (tags, features) = layers.entry(f.layer).or_default();
            let mut add = |key: &str, value: TileValue| {
                let (k, v) = tags.insert_ref(key, value);
                feature.tags.extend([k, v]);
            };
            if let Some(a) = &f.source_attribution {
                add("source_id", TileValue::Str(f.osm_id.clone()));
                add("source_attribution", TileValue::Str(a.clone()));
            } else {
                add("osm_id", TileValue::Str(f.osm_id.clone()));
            }
            if let Some(h) = f.height_m {
                add("height_m", TileValue::Double(h));
            }
            add("class", TileValue::Str(f.class.clone()));
            if let Some(number) = &f.number {
                add("number", TileValue::Str(number.clone()));
            }
            for (key, name) in ["name", "name_ar", "name_en"].into_iter().zip(&f.names) {
                if let Some(n) = name {
                    add(key, TileValue::Str(n.clone()));
                }
            }
            for (lang, name) in &f.names_by_locale {
                add(&format!("name_{lang}"), TileValue::Str(name.clone()));
            }
            if let Some(member) = f.graph_member {
                add(self.graph_field, TileValue::Bool(member));
            }
            if let Some(flag) = f.structure.bridge {
                add("bridge", TileValue::Bool(flag));
            }
            if let Some(flag) = f.structure.tunnel {
                add("tunnel", TileValue::Bool(flag));
            }
            if let Some(value) = f.structure.layer {
                add("layer", TileValue::Double(f64::from(value)));
            }
            features.push(feature);
        }
        let tile = Tile {
            layers: layers
                .into_iter()
                .map(|(name, (tags, features))| {
                    let (keys, values) = tags.into_tags();
                    tile::Layer {
                        version: 2,
                        name: name.into(),
                        features,
                        keys,
                        values: values.into_iter().map(Into::into).collect(),
                        extent: Some(EXTENT),
                    }
                })
                .collect(),
        };
        let raw = tile.encode_to_vec();
        ensure!(
            raw.len() <= MAX_TILE_BYTES,
            "encoded tile byte budget exceeded"
        );
        Ok((raw, count))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use geo::BoundingRect;
    use geozero::ToGeo;

    #[test]
    fn buffered_neighbor_tiles_keep_crossing_road() -> Result<()> {
        let grid = tile_grid::tms().lookup("WebMercatorQuad")?;
        let t = grid.tile(46.67, 24.7, 16)?;
        let b = grid.xy_bounds(&t);
        let y = (b.top + b.bottom) / 2.;
        let width = b.right - b.left;
        let geometry = Geometry::MultiLineString(MultiLineString(vec![LineString::from(vec![
            (b.right - width * 0.3, y),
            (b.right + width * 0.3, y),
        ])]));
        let feature = Feature {
            layer: "roads",
            class: "primary".into(),
            min_zoom: 10,
            osm_id: "way:1".into(),
            names: [None, None, None],
            number: None,
            names_by_locale: Default::default(),
            graph_member: Some(true),
            structure: crate::source::RoadStructure {
                bridge: Some(true),
                tunnel: Some(false),
                layer: Some(2),
            },
            height_m: None,
            source_attribution: None,
            envelope: geometry.bounding_rect().unwrap(),
            geometry,
        };
        let features = [feature];
        let r = Renderer::new(&features, &grid, "taxi_graph_member");
        let (left, _) = r.tile(TileCoord::new(t.z, t.x as u32, t.y as u32)?)?;
        let (right, _) = r.tile(TileCoord::new(t.z, t.x as u32 + 1, t.y as u32)?)?;
        for raw in [&left, &right] {
            let tile = Tile::decode(raw.as_slice())?;
            let layer = &tile.layers[0];
            let props = layer.features[0]
                .tags
                .as_chunks::<2>()
                .0
                .iter()
                .map(|p| {
                    (
                        layer.keys[p[0] as usize].as_str(),
                        &layer.values[p[1] as usize],
                    )
                })
                .collect::<BTreeMap<_, _>>();
            assert_eq!(props["bridge"].bool_value, Some(true));
            assert_eq!(props["tunnel"].bool_value, Some(false));
            assert_eq!(props["layer"].double_value, Some(2.0));
        }
        let l = Tile::decode(&left[..])?.layers[0].features[0]
            .to_geo()?
            .bounding_rect()
            .unwrap();
        let r = Tile::decode(&right[..])?.layers[0].features[0]
            .to_geo()?
            .bounding_rect()
            .unwrap();
        assert_eq!(l.max().x, f64::from(EXTENT) + BUFFER);
        assert_eq!(r.min().x, -BUFFER);
        assert_eq!(l.min().y, r.min().y);
        Ok(())
    }

    #[test]
    fn tile_budget_checked_before_allocation() -> Result<()> {
        let grid = tile_grid::tms().lookup("WebMercatorQuad")?;
        assert!(enumerate(&grid, [33., 15., 57., 34.], Options::default()).is_err());
        assert!(enumerate(
            &grid,
            [46.67, 24.7, 46.671, 24.701],
            Options {
                min_zoom: 18,
                max_zoom: 17,
                max_tiles: 1
            }
        )
        .is_err());
        Ok(())
    }
}
