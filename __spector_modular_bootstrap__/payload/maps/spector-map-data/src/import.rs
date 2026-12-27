//! Adapters built on open-source parsers, preserving original road topology.
use crate::model::{self, Format, Input, Provider, Record, Reference};
use anyhow::{bail, ensure, Context, Result};
use geo_traits::{to_geo::ToGeoGeometry, GeometryTrait};
use osmpbf::{BlobDecode, BlobReader, Element, RelMemberType};
use parquet::{
    file::reader::{FileReader, SerializedFileReader},
    record::Field,
};
use serde_json::{json, Map, Value};
use std::{
    fs::File,
    io::{BufRead, BufReader},
    path::Path,
};

pub fn read_input(
    input: &Input,
    path: &Path,
    mut emit: impl FnMut(Record) -> Result<()>,
) -> Result<()> {
    match input.format {
        Format::OsmPbf => osm(input, path, &mut emit),
        Format::GeoJson => geojson_file(input, path, &mut emit),
        Format::GeoJsonl => geojson_lines(input, path, &mut emit),
        Format::GeoParquet => parquet(input, path, &mut emit),
    }
}
fn tags<'a>(items: impl Iterator<Item = (&'a str, &'a str)>) -> Map<String, Value> {
    items
        .map(|(k, v)| (k.to_string(), Value::String(v.to_string())))
        .collect()
}
fn osm(input: &Input, path: &Path, emit: &mut impl FnMut(Record) -> Result<()>) -> Result<()> {
    let mut header = false;
    for blob in BlobReader::from_path(path)? {
        let blob = blob?;
        match blob.decode()? {
            BlobDecode::OsmHeader(h) => {
                ensure!(!header, "duplicate OSM header");
                ensure!(
                    h.required_features()
                        .iter()
                        .all(|v| matches!(v.as_str(), "OsmSchema-V0.6" | "DenseNodes")),
                    "unsupported OSM required feature (history/diff snapshots are not supported)"
                );
                header = true;
            }
            BlobDecode::OsmData(block) => {
                ensure!(header, "OSM data before header");
                for e in block.elements() {
                    let mut r = Record {
                        dataset: input.dataset.clone(),
                        kind: String::new(),
                        id: String::new(),
                        version: None,
                        geometry: None,
                        properties: Map::new(),
                        references: Vec::new(),
                    };
                    match e {
                        Element::Node(n) => {
                            ensure!(n.info().visible(), "historical/deleted OSM object");
                            r.kind = "node".into();
                            r.id = n.id().to_string();
                            r.version = n.info().version().map(i64::from);
                            r.geometry =
                                Some(json!({"type":"Point","coordinates":[n.lon(),n.lat()]}));
                            r.properties = tags(n.tags());
                        }
                        Element::DenseNode(n) => {
                            if let Some(i) = n.info() {
                                ensure!(i.visible(), "historical/deleted OSM node");
                                r.version = Some(i64::from(i.version()));
                            }
                            r.kind = "node".into();
                            r.id = n.id().to_string();
                            r.geometry =
                                Some(json!({"type":"Point","coordinates":[n.lon(),n.lat()]}));
                            r.properties = tags(n.tags());
                        }
                        Element::Way(w) => {
                            ensure!(w.info().visible(), "historical/deleted OSM way");
                            r.kind = "way".into();
                            r.id = w.id().to_string();
                            r.version = w.info().version().map(i64::from);
                            r.properties = tags(w.tags());
                            r.references = w
                                .refs()
                                .map(|id| Reference {
                                    kind: "node".into(),
                                    id: id.to_string(),
                                    role: None,
                                })
                                .collect();
                            ensure!(!r.references.is_empty(), "empty OSM way");
                        }
                        Element::Relation(rel) => {
                            ensure!(rel.info().visible(), "historical/deleted OSM relation");
                            r.kind = "relation".into();
                            r.id = rel.id().to_string();
                            r.version = rel.info().version().map(i64::from);
                            r.properties = tags(rel.tags());
                            for m in rel.members() {
                                let kind = match m.member_type {
                                    RelMemberType::Node => "node",
                                    RelMemberType::Way => "way",
                                    RelMemberType::Relation => "relation",
                                };
                                r.references.push(Reference {
                                    kind: kind.into(),
                                    id: m.member_id.to_string(),
                                    role: Some(m.role()?.to_string()),
                                });
                            }
                        }
                    }
                    ensure!(
                        r.id.parse::<i64>().is_ok_and(|id| id > 0),
                        "OSM snapshot IDs must be positive"
                    );
                    ensure!(
                        r.references
                            .iter()
                            .all(|v| v.id.parse::<i64>().is_ok_and(|id| id > 0)),
                        "invalid OSM reference ID"
                    );
                    emit(r)?;
                }
            }
            BlobDecode::Unknown(_) => {}
        }
    }
    ensure!(header, "PBF contains no OSM header");
    Ok(())
}

fn geojson_file(
    input: &Input,
    path: &Path,
    emit: &mut impl FnMut(Record) -> Result<()>,
) -> Result<()> {
    // Use bounded whole-document parsing for FeatureCollection and single Feature;
    // GeoJSONL/PBF/Parquet are streaming for large extracts.
    ensure!(
        path.metadata()?.len() <= 128 * 1024 * 1024,
        "GeoJSON exceeds 128 MiB; use GeoJSONL/GeoParquet/PBF"
    );
    match geojson::GeoJson::from_reader(BufReader::new(File::open(path)?))? {
        geojson::GeoJson::Feature(f) => emit(feature(input, f)?),
        geojson::GeoJson::FeatureCollection(fc) => {
            for f in fc.features {
                emit(feature(input, f)?)?;
            }
            Ok(())
        }
        _ => bail!("GeoJSON must contain features"),
    }
}
fn geojson_lines(
    input: &Input,
    path: &Path,
    emit: &mut impl FnMut(Record) -> Result<()>,
) -> Result<()> {
    let mut reader = BufReader::new(File::open(path)?);
    let mut line = Vec::new();
    loop {
        line.clear();
        // Cap memory even for a malformed line without a terminator.
        let n = std::io::Read::take(&mut reader, (model::MAX_RECORD_BYTES + 1) as u64)
            .read_until(b'\n', &mut line)?;
        if n == 0 {
            break;
        }
        ensure!(n <= model::MAX_RECORD_BYTES, "GeoJSONL line exceeds limit");
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let f: geojson::Feature = serde_json::from_slice(&line)?;
        emit(feature(input, f)?)?;
    }
    Ok(())
}
fn feature(input: &Input, f: geojson::Feature) -> Result<Record> {
    let geometry = serde_json::to_value(f.geometry.context("feature missing geometry")?)?;
    let mut props = f.properties.unwrap_or_default();
    if let Some(foreign) = f.foreign_members {
        for (k, v) in foreign {
            if props.contains_key(&k) {
                ensure!(props.get(&k) == Some(&v), "conflicting feature property");
            } else {
                props.insert(k, v);
            }
        }
    }
    let id = f.id.map(|v| match v {
        geojson::feature::Id::String(s) => s,
        geojson::feature::Id::Number(n) => n.to_string(),
    });
    make_feature(input, id, geometry, props)
}

fn make_feature(
    input: &Input,
    id: Option<String>,
    geometry: Value,
    mut props: Map<String, Value>,
) -> Result<Record> {
    model::validate_geometry(&geometry, 0)?;
    let property_id = props.get("id").and_then(|v| match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    });
    if let (Some(a), Some(b)) = (&id, &property_id) {
        ensure!(a == b, "feature ID conflicts with property ID");
    }
    let id = id.or(property_id);
    let mut kind = "feature".to_string();
    let mut references = Vec::new();
    let version = props.get("version").and_then(Value::as_i64);
    if input.provider == Provider::Overture {
        ensure!(id.is_some(), "Overture feature requires stable ID");
        let theme = input.theme.as_deref().context("missing Overture theme")?;
        ensure!(
            props.get("theme").and_then(Value::as_str) == Some(theme),
            "Overture feature theme mismatch"
        );
        let ty = props
            .get("type")
            .and_then(Value::as_str)
            .context("Overture feature type required")?;
        ensure!(model::safe_name(ty), "invalid Overture type");
        kind = ty.to_owned();
        // Places is multi-licensed upstream. A CDLA-only manifest must not
        // silently include Apache/CC0/unknown records. Retain source arrays.
        if theme == "places" && input.license == "CDLA-Permissive-2.0" {
            let sources = props
                .get("sources")
                .and_then(Value::as_array)
                .context("CDLA-only Overture places require explicit sources")?;
            ensure!(
                !sources.is_empty()
                    && sources.iter().all(|source| {
                        source.get("license").and_then(Value::as_str) == Some("CDLA-Permissive-2.0")
                    }),
                "CDLA-only Overture places contain another or unknown source license"
            );
        }
        if theme == "transportation" {
            match ty {
                "connector" => ensure!(
                    geometry.get("type").and_then(Value::as_str) == Some("Point"),
                    "connector must be Point"
                ),
                "segment" => {
                    ensure!(
                        geometry.get("type").and_then(Value::as_str) == Some("LineString"),
                        "segment must be LineString"
                    );
                    if let Some(c) = props.get("connectors").filter(|v| !v.is_null()) {
                        for entry in c.as_array().context("invalid segment connectors")? {
                            let id = entry
                                .get("connector_id")
                                .and_then(Value::as_str)
                                .context("missing connector_id")?;
                            references.push(Reference {
                                kind: "connector".into(),
                                id: id.into(),
                                role: None,
                            });
                        }
                    }
                }
                _ => bail!("unexpected transportation feature type"),
            }
        }
    }
    // Avoid content duplicates caused by presence/absence of redundant ID field.
    props.remove("id");
    let id = match id {
        Some(id) => id,
        None => format!(
            "sha256-{}",
            model::sha_hex(&serde_json::to_vec(&(&geometry, &props))?)
        ),
    };
    Ok(Record {
        dataset: input.dataset.clone(),
        kind,
        id,
        version,
        geometry: Some(geometry),
        properties: props,
        references,
    })
}

fn parquet(input: &Input, path: &Path, emit: &mut impl FnMut(Record) -> Result<()>) -> Result<()> {
    let reader = SerializedFileReader::new(File::open(path)?)?;
    let kv = reader
        .metadata()
        .file_metadata()
        .key_value_metadata()
        .context("GeoParquet metadata required")?;
    let geo = kv
        .iter()
        .find(|v| v.key == "geo")
        .and_then(|v| v.value.as_ref())
        .context("missing GeoParquet geo metadata")?;
    let m: Value = serde_json::from_str(geo)?;
    ensure!(
        m.get("version")
            .and_then(Value::as_str)
            .is_some_and(|v| v.starts_with("1.")),
        "unsupported GeoParquet metadata version"
    );
    let primary = m
        .get("primary_column")
        .and_then(Value::as_str)
        .context("missing geometry column")?;
    let column = m
        .get("columns")
        .and_then(|v| v.get(primary))
        .context("missing geometry metadata")?;
    ensure!(
        column.get("encoding").and_then(Value::as_str) == Some("WKB"),
        "only GeoParquet WKB encoding is supported"
    );
    // GeoParquet absent CRS means OGC:CRS84. Explicit null means unknown: reject.
    if let Some(crs) = column.get("crs") {
        let id = crs.get("id").context("explicit CRS needs authority/code")?;
        let authority = id.get("authority").and_then(Value::as_str);
        let code = id.get("code").context("CRS code missing")?;
        ensure!(
            (authority == Some("OGC") && code.as_str() == Some("CRS84"))
                || (authority == Some("EPSG")
                    && (code.as_u64() == Some(4326) || code.as_str() == Some("4326"))),
            "only WGS84/CRS84 accepted; reproject upstream"
        );
    }
    for row in reader.get_row_iter(None)? {
        let row = row?;
        let mut geom = None;
        let mut props = Map::new();
        for (name, field) in row.get_column_iter() {
            if name == primary {
                let Field::Bytes(bytes) = field else {
                    bail!("geometry column must contain WKB bytes");
                };
                ensure!(
                    bytes.data().len() <= model::MAX_RECORD_BYTES,
                    "WKB exceeds record limit"
                );
                let g = wkb::reader::read_wkb(bytes.data())?;
                ensure!(
                    g.dim() == geo_traits::Dimensions::Xy,
                    "GeoParquet geometry must be 2D (no silent altitude loss)"
                );
                let gt = g.to_geometry();
                let geo = geojson::Geometry::new(geojson::GeometryValue::from(&gt));
                geom = Some(serde_json::to_value(geo)?);
            } else {
                props.insert(name.clone(), field.to_json_value());
            }
        }
        emit(make_feature(
            input,
            None,
            geom.context("row missing geometry")?,
            props,
        )?)?;
    }
    Ok(())
}
