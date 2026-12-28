//! Maps-01 regional quality inventory over an immutable catalog snapshot.
//! Geometry envelopes are diagnostics, not a polygon/road coverage guarantee.
use crate::{model::Record, Snapshot};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, str::FromStr};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Bounds {
    pub west: f64,
    pub south: f64,
    pub east: f64,
    pub north: f64,
}

impl Bounds {
    pub fn validate(self) -> Result<Self> {
        ensure!(
            self.west >= -180.0
                && self.east <= 180.0
                && self.south >= -90.0
                && self.north <= 90.0
                && self.west < self.east
                && self.south < self.north,
            "invalid non-antimeridian WGS84 bbox (west,south,east,north)"
        );
        Ok(self)
    }

    fn include(&mut self, other: Self) {
        self.west = self.west.min(other.west);
        self.south = self.south.min(other.south);
        self.east = self.east.max(other.east);
        self.north = self.north.max(other.north);
    }

    fn intersects(self, other: Self) -> bool {
        self.west <= other.east
            && self.east >= other.west
            && self.south <= other.north
            && self.north >= other.south
    }
}

impl FromStr for Bounds {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self> {
        let p = s
            .split(',')
            .map(|x| x.trim().parse::<f64>())
            .collect::<std::result::Result<Vec<_>, _>>()?;
        ensure!(p.len() == 4, "expected west,south,east,north");
        Self {
            west: p[0],
            south: p[1],
            east: p[2],
            north: p[3],
        }
        .validate()
    }
}

#[derive(Debug, Default, Serialize)]
pub struct DatasetInventory {
    pub records: u64,
    pub kinds: BTreeMap<String, u64>,
    pub with_geometry: u64,
    pub geometry_bbox_intersects_region: u64,
    pub geometry_bbox_outside_region: u64,
    pub observed_geometry_bounds: Option<Bounds>,
    pub osm_highway_ways: u64,
    pub osm_turn_restrictions: u64,
    pub missing_osm_restriction_members: u64,
    pub osm_entrance_nodes: u64,
    pub osm_address_features: u64,
    pub osm_house_numbers: u64,
    pub osm_street_and_number: u64,
    pub osm_buildings: u64,
    pub osm_buildings_with_number: u64,
    pub osm_buildings_with_height: u64,
    pub osm_named_highway_ways: u64,
    pub osm_explicit_uzbek_names: u64,
    pub osm_explicit_russian_names: u64,
    pub osm_explicit_arabic_names: u64,
    pub osm_explicit_english_names: u64,
}

#[derive(Debug, Serialize)]
pub struct RegionalAudit {
    pub schema_version: u32,
    pub region: String,
    pub release: String,
    pub manifest_sha256: String,
    pub normalized_records_sha256: String,
    pub query_bounds: Bounds,
    pub total_records: u64,
    pub datasets: BTreeMap<String, DatasetInventory>,
    pub missing_way_nodes: u64,
    pub missing_relation_members: u64,
    pub missing_overture_connectors: u64,
}

/// Aggregate geometry envelopes without copying coordinates into a new geometry.
/// Record::validate first guarantees valid positions and limited nesting.
fn geometry_bounds(g: &Value, result: &mut Option<Bounds>) {
    if let Some(items) = g.get("geometries").and_then(Value::as_array) {
        for item in items {
            geometry_bounds(item, result);
        }
    }
    if let Some(coordinates) = g.get("coordinates") {
        coordinate_bounds(coordinates, result);
    }
}

fn coordinate_bounds(v: &Value, result: &mut Option<Bounds>) {
    if let Some(a) = v.as_array() {
        if let (Some(x), Some(y)) = (
            a.first().and_then(Value::as_f64),
            a.get(1).and_then(Value::as_f64),
        ) {
            let point = Bounds {
                west: x,
                south: y,
                east: x,
                north: y,
            };
            merge(result, point);
        } else {
            for child in a {
                coordinate_bounds(child, result);
            }
        }
    }
}

fn merge(dst: &mut Option<Bounds>, bounds: Bounds) {
    match dst {
        Some(old) => old.include(bounds),
        None => *dst = Some(bounds),
    }
}

fn is_restriction(r: &Record) -> bool {
    r.kind == "relation"
        && r.properties
            .get("type")
            .and_then(Value::as_str)
            .is_some_and(|t| t == "restriction" || t.starts_with("restriction:"))
}

fn inventory(r: &Record, d: &mut DatasetInventory, bounds: Bounds, is_osm: bool) {
    d.records += 1;
    *d.kinds.entry(r.kind.clone()).or_default() += 1;
    if let Some(g) = &r.geometry {
        d.with_geometry += 1;
        let mut b = None;
        geometry_bounds(g, &mut b);
        if let Some(b) = b {
            merge(&mut d.observed_geometry_bounds, b);
            if b.intersects(bounds) {
                d.geometry_bbox_intersects_region += 1;
            } else {
                d.geometry_bbox_outside_region += 1;
            }
        }
    }
    if is_osm {
        let tag = |k: &str| {
            r.properties
                .get(k)
                .and_then(Value::as_str)
                .is_some_and(|v| !v.trim().is_empty())
        };
        if r.kind == "way" && tag("highway") {
            d.osm_highway_ways += 1;
        }
        if is_restriction(r) {
            d.osm_turn_restrictions += 1;
        }
        if r.kind == "node" && tag("entrance") {
            d.osm_entrance_nodes += 1;
        }
        if r.properties
            .keys()
            .any(|k| k.starts_with("addr:") && tag(k))
        {
            d.osm_address_features += 1;
        }
        let number = tag("addr:housenumber");
        let uz = tag("name:uz") || tag("name:uz-Latn") || tag("name:uz-Cyrl");
        d.osm_house_numbers += u64::from(number);
        d.osm_street_and_number += u64::from(number && tag("addr:street"));
        d.osm_explicit_uzbek_names += u64::from(uz);
        d.osm_explicit_russian_names += u64::from(tag("name:ru"));
        if r.kind == "way"
            && tag("highway")
            && (tag("name") || uz || tag("name:ru") || tag("name:ar") || tag("name:en"))
        {
            d.osm_named_highway_ways += 1;
        }
        if matches!(r.kind.as_str(), "way" | "relation")
            && tag("building")
            && !matches!(
                r.properties["building"].as_str(),
                Some("no" | "construction" | "demolished")
            )
        {
            d.osm_buildings += 1;
            d.osm_buildings_with_number += u64::from(number);
            d.osm_buildings_with_height += u64::from(tag("height"));
        }
        if tag("name:ar") {
            d.osm_explicit_arabic_names += 1;
        }
        if tag("name:en") {
            d.osm_explicit_english_names += 1;
        }
    }
}

/// Hash normalized records in catalog key order, framed by u64 big-endian
/// lengths. This excludes wall-clock metadata and redb page layout.
pub fn audit(snapshot: &Snapshot, bounds: Bounds) -> Result<RegionalAudit> {
    let bounds = bounds.validate()?;
    let meta = &snapshot.meta;
    let mut datasets = BTreeMap::<String, DatasetInventory>::new();
    let osm: BTreeMap<_, _> = meta
        .manifest
        .inputs
        .iter()
        .map(|i| {
            (
                i.dataset.as_str(),
                i.provider == crate::model::Provider::OpenStreetMap,
            )
        })
        .collect();
    let mut hash = Sha256::new();
    hash.update(b"spector-map-records-v1\0");
    let mut total = 0u64;
    snapshot.for_each(|r| {
        r.validate()?;
        let source_is_osm = *osm
            .get(r.dataset.as_str())
            .context("unknown dataset in snapshot")?;
        let bytes = serde_json::to_vec(&r)?;
        ensure!(
            bytes.len() <= crate::model::MAX_RECORD_BYTES,
            "record exceeds import limit"
        );
        hash.update((bytes.len() as u64).to_be_bytes());
        hash.update(&bytes);
        total += 1;
        let d = datasets.entry(r.dataset.clone()).or_default();
        inventory(&r, d, bounds, source_is_osm);
        if source_is_osm && is_restriction(&r) {
            for member in &r.references {
                if snapshot
                    .get(&r.dataset, &member.kind, &member.id)?
                    .is_none()
                {
                    d.missing_osm_restriction_members += 1;
                }
            }
        }
        Ok(())
    })?;
    let counts: BTreeMap<_, _> = datasets
        .iter()
        .map(|(k, v)| (k.clone(), v.records))
        .collect();
    ensure!(
        total == meta.stats.unique_records && counts == meta.stats.datasets,
        "audit inventory does not match release metadata"
    );
    Ok(RegionalAudit {
        schema_version: 1,
        region: meta.manifest.region.clone(),
        release: meta.manifest.release.clone(),
        manifest_sha256: meta.manifest_sha256.clone(),
        normalized_records_sha256: format!("{:x}", hash.finalize()),
        query_bounds: bounds,
        total_records: total,
        datasets,
        missing_way_nodes: meta.stats.missing_way_nodes,
        missing_relation_members: meta.stats.missing_relation_members,
        missing_overture_connectors: meta.stats.missing_overture_connectors,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn audit_distinguishes_an_outline_from_a_complete_address() {
        let mut counts = DatasetInventory::default();
        let bounds = "0,0,1,1".parse().unwrap();
        for props in [
            json!({"building":"apartments", "addr:housenumber":"9","name:ru":"Дом"}),
            json!({"building":"no","highway":"residential","name:uz":"Test","name:uz-Latn":"Test"}),
            json!({"building":"yes","addr:housenumber":"7B","addr:street":"Street","height":"9"}),
        ] {
            let record = serde_json::from_value(json!({"dataset":"osm","kind":"way","id":"1",
                "properties":props,"references":[]}))
            .unwrap();
            inventory(&record, &mut counts, bounds, true);
        }
        assert_eq!((counts.osm_buildings, counts.osm_street_and_number), (2, 1));
        assert_eq!(
            (counts.osm_house_numbers, counts.osm_buildings_with_height),
            (2, 1)
        );
        assert_eq!(
            (
                counts.osm_explicit_uzbek_names,
                counts.osm_explicit_russian_names
            ),
            (1, 1)
        );
        assert_eq!(counts.osm_named_highway_ways, 1);
    }
    #[test]
    fn bounds_and_nested_geometry_envelopes() {
        let area: Bounds = "46.45,24.45,47.05,25.05".parse().unwrap();
        for bad in ["NaN,0,1,2", "2,1,1,2", "0,0,181,1", "0,0,1", "0,0,1,0"] {
            assert!(bad.parse::<Bounds>().is_err());
        }
        let mut b = None;
        geometry_bounds(
            &json!({"type":"GeometryCollection","geometries":[
                {"type":"Point","coordinates":[46.6,24.7]},
                {"type":"LineString","coordinates":[[46.7,24.9],[47.1,25.1]]}
            ]}),
            &mut b,
        );
        let b = b.unwrap();
        assert_eq!(b.west, 46.6);
        assert_eq!(b.north, 25.1);
        assert!(b.intersects(area));
    }
}
