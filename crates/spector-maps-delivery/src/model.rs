use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use spector_road_graph::model::{Coordinate, Provenance};

pub const PROFILE: &str = "saudi-vector-basemap-v1";
pub const EXTENT: u32 = 4096;
pub const BUFFER: f64 = 64.;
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
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FusionProvenance {
    pub sha256: String,
    pub version: String,
    pub dataset: String,
    pub attribution: String,
    pub license: String,
}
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
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.schema_version == 1 && self.profile == PROFILE,
            "unsupported map pack"
        );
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
                && Coordinate::new(w, s)?.in_saudi_envelope()
                && Coordinate::new(e, n)?.in_saudi_envelope(),
            "invalid regional data extent"
        );
        if let Some([sw, ss, se, sn]) = self.source_bounds {
            ensure!(
                [sw, ss, se, sn].iter().all(|v| v.is_finite())
                    && sw <= w
                    && ss <= s
                    && se >= e
                    && sn >= n,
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
            self.stats.written_tiles > 0
                && self.stats.written_tiles <= self.stats.examined_tiles
                && self.stats.examined_tiles <= MAX_TILES
                && self.stats.max_tile_bytes <= MAX_TILE_BYTES
                && self.stats.source_features > 0,
            "invalid build statistics"
        );
        Ok(())
    }
}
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
    LAYERS.iter().filter(|(_,min)| *min <= max_zoom).map(|(id,min)| {
        let mut fields = serde_json::json!({"osm_id":"String","class":"String","name":"String","name_ar":"String","name_en":"String"});
        if *id == "roads" { fields["taxi_graph_member"] = "Boolean".into(); }
        if *id == "buildings" { fields["height_m"] = "Number".into(); }
        if *id == "overture_places" { fields.as_object_mut().unwrap().remove("osm_id"); fields["source_id"]="String".into(); fields["source_attribution"]="String".into(); }
        serde_json::json!({"id":id,"minzoom":(*min).max(min_zoom),"maxzoom":max_zoom,"fields":fields})
    }).collect()
}
