use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use spector_road_graph::model::{Coordinate, Provenance};

use spector_road_graph::region::{RegionContext, RegionPolicy};
pub const REGIONAL_PROFILE: &str = "regional-vector-basemap-v2";
pub const PROFILE: &str = "saudi-vector-basemap-v1";
pub const EXTENT: u32 = 4096;
pub const BUFFER: f64 = 64.;
/// Bounded materialized stack for interchanges. Never interpret a floor
/// number, height, or unparseable value as a road layer.
pub(crate) const MAX_ROAD_LAYER: u8 = 10;
pub const MAX_TILES: usize = 100_000;
pub const MAX_TILE_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_PACK_BYTES: u64 = 8 * 1024 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Options {
    pub min_zoom: u8,
    pub max_zoom: u8,
    pub max_tiles: usize,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            min_zoom: 8,
            max_zoom: 17,
            max_tiles: 50_000,
        }
    }
}
impl Options {
    pub fn validate(self) -> Result<()> {
        ensure!(
            self.min_zoom <= self.max_zoom && self.max_zoom <= 18,
            "invalid zoom range (0..18)"
        );
        ensure!(
            (1..=MAX_TILES).contains(&self.max_tiles),
            "invalid regional tile budget"
        );
        Ok(())
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Stats {
    pub source_nodes: usize,
    pub source_ways: usize,
    pub source_relations: usize,
    pub source_features: usize,
    #[serde(default)]
    pub overture_features: usize,
    #[serde(default)]
    pub source_layers: std::collections::BTreeMap<String, usize>,
    #[serde(default)]
    pub raw_tile_bytes: u64,
    /// Empty for pre-17.1 archives. New packs enumerate actual draw groups.
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub road_levels: std::collections::BTreeSet<i8>,
    pub skipped_invalid_geometry: usize,
    pub examined_tiles: usize,
    pub written_tiles: usize,
    pub encoded_features: usize,
    pub max_tile_bytes: usize,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub schema_version: u32,
    pub profile: String,
    pub source: Provenance,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region_policy: Option<RegionPolicy>,
    pub graph_sha256: String,
    pub gazetteer_sha256: String,
    /// Data extent, not an assertion of complete coverage or national boundary.
    pub bounds: [f64; 4],
    /// Observed source feature extent before operator-selected tile coverage.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_bounds: Option<[f64; 4]>,
    pub min_zoom: u8,
    pub max_zoom: u8,
    pub stats: Stats,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fusion: Option<FusionProvenance>,
}
pub use spector_geocoding::fusion::FusionProvenance;
impl Manifest {
    pub fn attribution(&self) -> String {
        self.fusion.as_ref().map_or_else(
            || self.source.attribution.clone(),
            |f| format!("{}; {}", self.source.attribution, f.attribution),
        )
    }
}
pub fn is_sha(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}
impl Manifest {
    pub fn graph_field(&self) -> &'static str {
        if self
            .region_policy
            .as_ref()
            .is_some_and(|p| p.access_model == "osm-motorcar-conservative-v1")
        {
            "motorcar_graph_member"
        } else {
            "taxi_graph_member"
        }
    }
    pub fn vector_layers(&self) -> Vec<serde_json::Value> {
        let mut layers = vector_layers_for_locales(
            self.min_zoom,
            self.max_zoom,
            self.region_policy
                .as_ref()
                .map_or(&[], |p| p.locales.as_slice()),
            self.graph_field(),
            !self.stats.road_levels.is_empty(),
        );
        if self.has_house_numbers() {
            layers.push(serde_json::json!({
                "id":"addresses", "minzoom":self.min_zoom.max(NUMBER_ZOOM),
                "maxzoom":self.max_zoom,
                "fields":{"osm_id":"String","class":"String","number":"String"}
            }));
        }
        layers
    }
    pub fn has_house_numbers(&self) -> bool {
        self.region_policy.is_some()
            && self.max_zoom >= NUMBER_ZOOM
            && self
                .stats
                .source_layers
                .get("addresses")
                .is_some_and(|n| *n > 0)
    }
    pub fn validate(&self) -> Result<()> {
        let region = match (
            self.schema_version,
            self.profile.as_str(),
            self.region_policy.as_ref(),
        ) {
            (1, PROFILE, None) => RegionContext::legacy(),
            (2, REGIONAL_PROFILE, Some(policy)) if policy.region_id == self.source.region => {
                RegionContext::new(Some(policy.clone()))?
            }
            _ => anyhow::bail!("unsupported map pack or region policy mismatch"),
        };
        ensure!(
            is_sha(&self.source.manifest_sha256)
                && is_sha(&self.graph_sha256)
                && is_sha(&self.gazetteer_sha256),
            "bad provenance hashes"
        );
        ensure!(
            !self.source.attribution.trim().is_empty() && !self.source.license.trim().is_empty(),
            "missing data attribution"
        );
        if let Some(f) = &self.fusion {
            ensure!(
                is_sha(&f.sha256)
                    && f.license == "CDLA-Permissive-2.0"
                    && f.attribution.contains("Overture"),
                "invalid fusion provenance"
            );
        }
        let [w, s, e, n] = self.bounds;
        ensure!(
            w <= e
                && s <= n
                && region.graph_contains(Coordinate::new(w, s)?)
                && region.graph_contains(Coordinate::new(e, n)?),
            "invalid regional data extent"
        );
        if let Some([sw, ss, se, sn]) = self.source_bounds {
            ensure!(
                [sw, ss, se, sn].iter().all(|v| v.is_finite())
                    && sw <= w
                    && ss <= s
                    && se >= e
                    && sn >= n
                    && region.graph_contains(Coordinate::new(sw, ss)?)
                    && region.graph_contains(Coordinate::new(se, sn)?),
                "coverage exceeds source extent"
            );
        }
        Options {
            min_zoom: self.min_zoom,
            max_zoom: self.max_zoom,
            max_tiles: MAX_TILES,
        }
        .validate()?;
        ensure!(
            self.stats
                .road_levels
                .iter()
                .all(|level| level.abs_diff(0) <= MAX_ROAD_LAYER)
                && self.stats.written_tiles > 0
                && self.stats.written_tiles <= self.stats.examined_tiles
                && self.stats.examined_tiles <= MAX_TILES
                && self.stats.max_tile_bytes <= MAX_TILE_BYTES
                && self.stats.source_features > 0,
            "invalid build statistics"
        );
        Ok(())
    }
}
pub const NUMBER_ZOOM: u8 = 16;
pub const LAYERS: &[(&str, u8)] = &[
    ("roads", 8),
    ("water", 10),
    ("waterways", 12),
    ("landuse", 11),
    ("buildings", 15),
    ("places", 8),
    ("railways", 12),
    ("aviation", 10),
    ("overture_places", 14),
];
pub fn vector_layers(min_zoom: u8, max_zoom: u8) -> Vec<serde_json::Value> {
    vector_layers_for_locales(min_zoom, max_zoom, &[], "taxi_graph_member", true)
}
fn vector_layers_for_locales(
    min_zoom: u8,
    max_zoom: u8,
    locales: &[String],
    graph_field: &str,
    road_structure: bool,
) -> Vec<serde_json::Value> {
    LAYERS.iter().filter(|(_,min)| *min <= max_zoom).map(|(id,min)| {
        let mut fields = serde_json::json!({"osm_id":"String","class":"String","name":"String","name_ar":"String","name_en":"String"});
        for locale in locales {
            fields[format!("name_{locale}")] = "String".into();
        }
        if *id == "roads" {
            fields[graph_field] = "Boolean".into();
            if road_structure {
                fields["bridge"] = "Boolean".into();
                fields["tunnel"] = "Boolean".into();
                fields["layer"] = "Number".into();
            }
        }
        if *id == "buildings" { fields["height_m"] = "Number".into(); }
        if *id == "overture_places" { fields.as_object_mut().unwrap().remove("osm_id"); fields["source_id"]="String".into(); fields["source_attribution"]="String".into(); }
        serde_json::json!({"id":id,"minzoom":(*min).max(min_zoom),"maxzoom":max_zoom,"fields":fields})
    }).collect()
}
