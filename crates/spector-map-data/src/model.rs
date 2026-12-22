//! Versioned map record and trusted import-manifest contracts.
use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

pub const SCHEMA_VERSION: u32 = 1;
pub const MAX_RECORD_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_INPUT_BYTES: u64 = 500 * 1024 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Provider {
    OpenStreetMap,
    Overture,
    Regional,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    OsmPbf,
    GeoJson,
    GeoJsonl,
    GeoParquet,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Input {
    pub dataset: String,
    pub provider: Provider,
    pub format: Format,
    pub upstream_release: String,
    pub theme: Option<String>,
    pub license: String,
    pub attribution: String,
    pub source_url: String,
    pub sha256: String,
    pub bytes: u64,
    /// Relative path beside manifest. If absent, download source_url using HTTPS.
    pub file: Option<PathBuf>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub schema_version: u32,
    pub region: String,
    pub release: String,
    #[serde(default)]
    pub strict_references: bool,
    pub inputs: Vec<Input>,
}
pub fn safe_name(s: &str) -> bool {
    (1..=80).contains(&s.len())
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        && s != "."
        && s != ".."
}
pub fn sha_hex(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}
fn https_url(s: &str) -> bool {
    if let Some(rest) = s.strip_prefix("https://") {
        let host = rest.split(['/', '?', '#']).next().unwrap_or("");
        !host.is_empty()
            && !host.contains('@')
            && !s.contains('#')
            && !s.contains('?')
            && s.len() <= 2048
            && !s.chars().any(|c| c.is_control() || c.is_whitespace())
    } else {
        false
    }
}
impl Manifest {
    pub fn load(path: &Path) -> Result<Self> {
        let file = fs::File::open(path).context("open map manifest")?;
        ensure!(
            file.metadata()?.len() <= 1024 * 1024,
            "manifest exceeds 1 MiB"
        );
        let m: Self = serde_json::from_reader(file).context("parse map manifest")?;
        m.validate()?;
        Ok(m)
    }
    pub fn fingerprint(&self) -> Result<String> {
        Ok(sha_hex(&serde_json::to_vec(self)?))
    }
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.schema_version == SCHEMA_VERSION,
            "unsupported manifest schema"
        );
        ensure!(
            safe_name(&self.region) && safe_name(&self.release),
            "invalid region/release slug"
        );
        ensure!(
            !self.inputs.is_empty() && self.inputs.len() <= 4096,
            "manifest requires 1..4096 inputs"
        );
        let mut datasets = BTreeMap::new();
        let mut total = 0u64;
        for i in &self.inputs {
            ensure!(
                safe_name(&i.dataset) && safe_name(&i.upstream_release),
                "invalid dataset/upstream release"
            );
            ensure!(
                i.bytes > 0 && i.bytes <= MAX_INPUT_BYTES,
                "invalid expected input size"
            );
            total = total
                .checked_add(i.bytes)
                .context("total input size overflow")?;
            ensure!(
                total <= MAX_INPUT_BYTES,
                "release exceeds maximum input size"
            );
            ensure!(
                i.sha256.len() == 64
                    && i.sha256
                        .bytes()
                        .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f')),
                "SHA-256 must be lowercase hex"
            );
            ensure!(
                https_url(&i.source_url),
                "source URL must be public HTTPS without credentials, query or fragment"
            );
            ensure!(
                !i.attribution.trim().is_empty() && i.attribution.len() <= 4096,
                "attribution is required"
            );
            ensure!(
                matches!(
                    i.license.as_str(),
                    "ODbL-1.0" | "CDLA-Permissive-2.0" | "CC-BY-4.0" | "CC0-1.0"
                ),
                "unsupported data license"
            );
            if let Some(p) = &i.file {
                ensure!(
                    p.components()
                        .all(|c| matches!(c, std::path::Component::Normal(_)))
                        && !p.as_os_str().is_empty(),
                    "input paths must be relative within manifest directory"
                );
            }
            match i.provider {
                Provider::OpenStreetMap => {
                    ensure!(
                        i.license == "ODbL-1.0" && i.format == Format::OsmPbf && i.theme.is_none(),
                        "OSM input requires PBF and ODbL-1.0"
                    );
                    ensure!(
                        i.attribution.contains("OpenStreetMap"),
                        "OSM attribution must identify OpenStreetMap"
                    );
                }
                Provider::Overture => {
                    let theme = i
                        .theme
                        .as_deref()
                        .context("Overture input requires theme")?;
                    ensure!(
                        matches!(
                            theme,
                            "transportation"
                                | "addresses"
                                | "base"
                                | "buildings"
                                | "divisions"
                                | "places"
                        ),
                        "unsupported Overture theme"
                    );
                    ensure!(
                        i.format == Format::GeoParquet
                            || i.format == Format::GeoJson
                            || i.format == Format::GeoJsonl,
                        "invalid Overture input format"
                    );
                    if theme == "transportation" {
                        ensure!(
                            i.license == "ODbL-1.0",
                            "Overture transportation must retain ODbL"
                        );
                    }
                    ensure!(
                        i.attribution.contains("Overture"),
                        "Overture attribution required"
                    );
                    if i.license == "ODbL-1.0" {
                        ensure!(i.attribution.contains("OpenStreetMap"),"ODbL Overture input must also attribute OpenStreetMap where applicable");
                    }
                }
                Provider::Regional => {
                    ensure!(i.format != Format::OsmPbf, "PBF inputs must identify OSM");
                }
            }
            let contract = (
                i.provider,
                i.theme.as_deref(),
                i.upstream_release.as_str(),
                i.license.as_str(),
                i.attribution.as_str(),
            );
            if let Some(previous) = datasets.insert(&i.dataset, contract) {
                ensure!(
                    previous == contract,
                    "inconsistent dataset provenance across shards"
                );
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reference {
    pub kind: String,
    pub id: String,
    pub role: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Record {
    pub dataset: String,
    pub kind: String,
    pub id: String,
    pub version: Option<i64>,
    pub geometry: Option<Value>,
    pub properties: Map<String, Value>,
    pub references: Vec<Reference>,
}
impl Record {
    pub fn key(&self) -> String {
        key(&self.dataset, &self.kind, &self.id)
    }
    pub fn validate(&self) -> Result<()> {
        ensure!(
            safe_name(&self.dataset) && safe_name(&self.kind),
            "invalid record namespace"
        );
        ensure!(
            !self.id.is_empty() && self.id.len() <= 512 && !self.id.chars().any(char::is_control),
            "invalid record ID"
        );
        if let Some(g) = &self.geometry {
            validate_geometry(g, 0)?;
        }
        ensure!(
            self.references.iter().all(|r| safe_name(&r.kind)
                && !r.id.is_empty()
                && r.id.len() <= 512
                && !r.id.chars().any(char::is_control)),
            "invalid feature reference"
        );
        Ok(())
    }
}
pub fn key(dataset: &str, kind: &str, id: &str) -> String {
    format!("{dataset}:{kind}:{id}")
}

fn position(value: &Value) -> Result<()> {
    let p = value.as_array().context("coordinate must be array")?;
    ensure!((2..=3).contains(&p.len()), "coordinate must be 2D or 3D");
    let x = p[0].as_f64().context("invalid longitude")?;
    let y = p[1].as_f64().context("invalid latitude")?;
    ensure!(
        x.is_finite()
            && y.is_finite()
            && (-180.0..=180.0).contains(&x)
            && (-90.0..=90.0).contains(&y),
        "coordinate outside WGS84"
    );
    if p.len() == 3 {
        ensure!(
            p[2].as_f64().is_some_and(f64::is_finite),
            "invalid altitude"
        );
    }
    Ok(())
}
fn positions(v: &Value, min: usize) -> Result<()> {
    let a = v.as_array().context("invalid coordinate array")?;
    ensure!(a.len() >= min, "insufficient coordinates");
    for p in a {
        position(p)?;
    }
    Ok(())
}
fn polygon(v: &Value) -> Result<()> {
    let a = v.as_array().context("invalid polygon")?;
    ensure!(!a.is_empty(), "empty polygon");
    for ring in a {
        positions(ring, 4)?;
        let r = ring.as_array().context("invalid ring")?;
        ensure!(r.first() == r.last(), "polygon ring is not closed");
    }
    Ok(())
}
pub fn validate_geometry(g: &Value, depth: usize) -> Result<()> {
    ensure!(depth <= 32, "geometry nesting exceeds limit");
    let ty = g
        .get("type")
        .and_then(Value::as_str)
        .context("geometry type required")?;
    if ty == "GeometryCollection" {
        let items = g
            .get("geometries")
            .and_then(Value::as_array)
            .context("invalid geometry collection")?;
        ensure!(!items.is_empty(), "empty geometry collection");
        for i in items {
            validate_geometry(i, depth + 1)?;
        }
        return Ok(());
    }
    let c = g.get("coordinates").context("coordinates required")?;
    match ty {
        "Point" => position(c),
        "MultiPoint" => positions(c, 1),
        "LineString" => positions(c, 2),
        "MultiLineString" => {
            let a = c.as_array().context("invalid multilinestring")?;
            ensure!(!a.is_empty(), "empty multilinestring");
            for v in a {
                positions(v, 2)?;
            }
            Ok(())
        }
        "Polygon" => polygon(c),
        "MultiPolygon" => {
            let a = c.as_array().context("invalid multipolygon")?;
            ensure!(!a.is_empty(), "empty multipolygon");
            for v in a {
                polygon(v)?;
            }
            Ok(())
        }
        _ => bail!("unsupported geometry type"),
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Stats {
    pub input_records: u64,
    pub unique_records: u64,
    pub duplicate_records: u64,
    pub missing_way_nodes: u64,
    pub missing_relation_members: u64,
    pub missing_overture_connectors: u64,
    pub kinds: BTreeMap<String, u64>,
    pub datasets: BTreeMap<String, u64>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Release {
    pub manifest: Manifest,
    pub manifest_sha256: String,
    pub created_at: String,
    pub stats: Stats,
}
