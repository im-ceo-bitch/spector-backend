use anyhow::Result;
use parquet::{
    data_type::{ByteArray, ByteArrayType},
    file::{metadata::KeyValue, properties::WriterProperties, writer::SerializedFileWriter},
    schema::parser::parse_message_type,
};
use serde_json::json;
use spector_map_data::{
    model::{sha_hex, Format, Input, Manifest, Provider},
    Catalog,
};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::Arc,
};
use tempfile::TempDir;

fn fixture(dir: &Path, name: &str, bytes: &[u8]) -> Result<PathBuf> {
    let p = dir.join(name);
    fs::write(&p, bytes)?;
    Ok(p)
}
fn input(
    dir: &Path,
    name: &str,
    dataset: &str,
    provider: Provider,
    format: Format,
) -> Result<Input> {
    let bytes = fs::read(dir.join(name))?;
    Ok(Input {
        dataset: dataset.into(),
        provider,
        format,
        upstream_release: "test-1".into(),
        theme: if provider == Provider::Overture {
            Some("transportation".into())
        } else {
            None
        },
        license: if provider == Provider::Regional {
            "CC0-1.0".into()
        } else {
            "ODbL-1.0".into()
        },
        attribution: match provider {
            Provider::OpenStreetMap => "OpenStreetMap contributors (synthetic parser fixture)",
            Provider::Overture => "Overture Maps; OpenStreetMap contributors (synthetic fixture)",
            Provider::Regional => "Spector synthetic fixture",
        }
        .into(),
        source_url: format!("https://example.org/{name}"),
        sha256: sha_hex(&bytes),
        bytes: bytes.len() as u64,
        file: Some(PathBuf::from(name)),
    })
}
fn manifest(dir: &Path, release: &str, inputs: Vec<Input>, strict: bool) -> Result<PathBuf> {
    let m = Manifest {
        schema_version: 1,
        region: "riyadh-test".into(),
        release: release.into(),
        strict_references: strict,
        inputs,
    };
    fixture(
        dir,
        &format!("{release}.json"),
        &serde_json::to_vec_pretty(&m)?,
    )
}
fn point(id: &str, x: f64) -> serde_json::Value {
    json!({"type":"Feature","id":id,"geometry":{"type":"Point","coordinates":[x,24.7]},"properties":{"name":"test"}})
}
fn collection(fs: Vec<serde_json::Value>) -> Vec<u8> {
    serde_json::to_vec(&json!({"type":"FeatureCollection","features":fs})).unwrap()
}
fn setup() -> (TempDir, Catalog) {
    let d = tempfile::tempdir().unwrap();
    let c = Catalog::new(d.path().join("catalog"));
    (d, c)
}

#[test]
fn osm_pbf_preserves_node_way_relation_topology() -> Result<()> {
    let (dir, c) = setup();
    fixture(
        dir.path(),
        "osm.pbf",
        include_bytes!("fixtures/osmpbf-test.osm.pbf"),
    )?;
    let m = manifest(
        dir.path(),
        "v1",
        vec![input(
            dir.path(),
            "osm.pbf",
            "osm",
            Provider::OpenStreetMap,
            Format::OsmPbf,
        )?],
        true,
    )?;
    let r = c.sync(&m, true)?;
    assert_eq!(r.stats.unique_records, 5);
    assert_eq!(r.stats.missing_way_nodes, 0);
    assert_eq!(r.stats.missing_relation_members, 0);
    let s = c.open("riyadh-test", None)?;
    let w = s.get("osm", "way", "107")?.unwrap();
    assert_eq!(
        w.references
            .iter()
            .map(|v| v.id.as_str())
            .collect::<Vec<_>>(),
        vec!["105", "106", "108", "105"]
    );
    assert_eq!(w.properties["building"], "yes");
    let rel = s.get("osm", "relation", "120")?.unwrap();
    assert_eq!(rel.references[0].role.as_deref(), Some("test_role"));
    assert_eq!(
        s.get("osm", "node", "105")?.unwrap().geometry.unwrap()["type"],
        "Point"
    );
    Ok(())
}
#[test]
fn dedup_idempotent_sync_pagination_rollback_and_conflict() -> Result<()> {
    let (d, c) = setup();
    fixture(
        d.path(),
        "a.geojson",
        &collection(vec![point("a", 46.7), point("a", 46.7), point("b", 46.8)]),
    )?;
    let i = input(
        d.path(),
        "a.geojson",
        "regional",
        Provider::Regional,
        Format::GeoJson,
    )?;
    let v1 = manifest(d.path(), "v1", vec![i.clone()], false)?;
    let r = c.sync(&v1, true)?;
    assert_eq!(
        (
            r.stats.input_records,
            r.stats.unique_records,
            r.stats.duplicate_records
        ),
        (3, 2, 1)
    );
    assert_eq!(c.sync(&v1, true)?.manifest_sha256, r.manifest_sha256);
    let s = c.open("riyadh-test", None)?;
    let first = s.scan(None, 1)?;
    assert!(first.has_more);
    let second = s.scan(first.next_after.as_deref(), 1)?;
    assert_eq!(second.records[0].id, "b");
    assert!(!second.has_more);
    let mut count = 0;
    s.for_each(|_| {
        count += 1;
        Ok(())
    })?;
    assert_eq!(count, 2);
    fixture(d.path(), "b.geojson", &collection(vec![point("a", 46.9)]))?;
    let v2 = manifest(
        d.path(),
        "v2",
        vec![input(
            d.path(),
            "b.geojson",
            "regional",
            Provider::Regional,
            Format::GeoJson,
        )?],
        false,
    )?;
    c.sync(&v2, false)?;
    assert_eq!(c.active_release("riyadh-test")?, "v1");
    c.activate("riyadh-test", "v2")?;
    assert_eq!(c.active_release("riyadh-test")?, "v2");
    // Pinned old view remains stable across activation.
    assert_eq!(
        s.get("regional", "feature", "a")?
            .unwrap()
            .geometry
            .unwrap()["coordinates"][0],
        46.7
    );
    c.activate("riyadh-test", "v1")?;
    fixture(
        d.path(),
        "conflict.geojson",
        &collection(vec![point("a", 46.7), point("a", 46.0)]),
    )?;
    let bad = manifest(
        d.path(),
        "bad",
        vec![input(
            d.path(),
            "conflict.geojson",
            "regional",
            Provider::Regional,
            Format::GeoJson,
        )?],
        false,
    )?;
    assert!(c.sync(&bad, true).is_err());
    assert_eq!(c.active_release("riyadh-test")?, "v1");
    assert_eq!(c.list("riyadh-test")?.len(), 2);
    // Different manifest under the immutable published version is rejected.
    let changed = manifest(
        d.path(),
        "v1",
        vec![input(
            d.path(),
            "b.geojson",
            "regional",
            Provider::Regional,
            Format::GeoJson,
        )?],
        false,
    )?;
    assert!(c.sync(&changed, true).is_err());
    Ok(())
}
#[test]
fn rejects_hash_invalid_coordinates_and_license() -> Result<()> {
    let (d, c) = setup();
    fixture(d.path(), "a.geojson", &collection(vec![point("a", 46.7)]))?;
    let mut i = input(
        d.path(),
        "a.geojson",
        "regional",
        Provider::Regional,
        Format::GeoJson,
    )?;
    i.sha256 = "0".repeat(64);
    let bad = manifest(d.path(), "hash", vec![i], false)?;
    assert!(c.sync(&bad, true).is_err());
    assert!(c.active_release("riyadh-test").is_err());
    fixture(
        d.path(),
        "bad.geojson",
        &collection(vec![point("bad", 190.0)]),
    )?;
    let bad = manifest(
        d.path(),
        "coord",
        vec![input(
            d.path(),
            "bad.geojson",
            "regional",
            Provider::Regional,
            Format::GeoJson,
        )?],
        false,
    )?;
    assert!(c.sync(&bad, true).is_err());
    let mut wrong = input(
        d.path(),
        "a.geojson",
        "osm",
        Provider::OpenStreetMap,
        Format::OsmPbf,
    )?;
    wrong.license = "CC0-1.0".into();
    let bad = manifest(d.path(), "license", vec![wrong], false)?;
    assert!(Manifest::load(&bad).is_err());
    assert!(c.list("riyadh-test")?.is_empty());
    Ok(())
}
#[test]
fn overture_geojsonl_connector_validation_and_isolated_namespaces() -> Result<()> {
    let (d, c) = setup();
    let line = json!({"type":"Feature","id":"s1","geometry":{"type":"LineString","coordinates":[[46.7,24.7],[46.8,24.7]]},"properties":{"theme":"transportation","type":"segment","connectors":[{"connector_id":"c1","at":0.0}],"road_flags":[{"values":["is_link"]}]}});
    fixture(d.path(), "segment.jsonl", format!("{line}\n").as_bytes())?;
    let source = input(
        d.path(),
        "segment.jsonl",
        "overture",
        Provider::Overture,
        Format::GeoJsonl,
    )?;
    let m = manifest(d.path(), "strict", vec![source.clone()], true)?;
    assert!(c.sync(&m, true).is_err());
    let m = manifest(d.path(), "warn", vec![source.clone()], false)?;
    let r = c.sync(&m, true)?;
    assert_eq!(r.stats.missing_overture_connectors, 1);
    let connector = json!({"type":"Feature","id":"c1","geometry":{"type":"Point","coordinates":[46.7,24.7]},"properties":{"theme":"transportation","type":"connector"}});
    fixture(
        d.path(),
        "connector.jsonl",
        format!("{connector}\n").as_bytes(),
    )?;
    fixture(
        d.path(),
        "regional.geojson",
        &collection(vec![point("c1", 46.7)]),
    )?;
    let m = manifest(
        d.path(),
        "complete",
        vec![
            source,
            input(
                d.path(),
                "connector.jsonl",
                "overture",
                Provider::Overture,
                Format::GeoJsonl,
            )?,
            input(
                d.path(),
                "regional.geojson",
                "local",
                Provider::Regional,
                Format::GeoJson,
            )?,
        ],
        true,
    )?;
    let r = c.sync(&m, true)?;
    assert_eq!(r.stats.unique_records, 3);
    let s = c.open("riyadh-test", None)?;
    assert!(s.get("overture", "connector", "c1")?.is_some());
    assert!(s.get("local", "feature", "c1")?.is_some());
    let mut ids = Vec::new();
    s.for_each_dataset("overture", |r| {
        assert_eq!(r.dataset, "overture");
        ids.push(r.id);
        Ok(())
    })?;
    assert_eq!(ids.len(), 2);
    s.for_each_dataset("local", |r| {
        assert_eq!(r.dataset, "local");
        Ok(())
    })?;
    let mut count = 0;
    s.for_each_dataset("missing", |_| {
        count += 1;
        Ok(())
    })?;
    assert_eq!(count, 0);
    assert!(s.for_each_dataset("bad:dataset", |_| Ok(())).is_err());
    Ok(())
}
fn write_parquet(path: &Path, crs: Option<serde_json::Value>) -> Result<()> {
    let schema=Arc::new(parse_message_type("message map { REQUIRED BINARY id (UTF8); REQUIRED BINARY theme (UTF8); REQUIRED BINARY type (UTF8); REQUIRED BINARY geometry; }")?);
    let mut column = json!({"encoding":"WKB","geometry_types":["Point"]});
    if let Some(crs) = crs {
        column["crs"] = crs;
    }
    let geo = json!({"version":"1.1.0","primary_column":"geometry","columns":{"geometry":column}});
    let props = Arc::new(
        WriterProperties::builder()
            .set_key_value_metadata(Some(vec![KeyValue::new(
                "geo".to_owned(),
                Some(geo.to_string()),
            )]))
            .set_compression(parquet::basic::Compression::SNAPPY)
            .build(),
    );
    let mut w = SerializedFileWriter::new(fs::File::create(path)?, schema, props)?;
    let mut rg = w.next_row_group()?;
    // Standard 2D little-endian WKB point, synthetic coordinates.
    let mut bytes = vec![1, 1, 0, 0, 0];
    bytes.write_all(&46.7f64.to_le_bytes())?;
    bytes.write_all(&24.7f64.to_le_bytes())?;
    let columns = [
        ByteArray::from("c1"),
        ByteArray::from("transportation"),
        ByteArray::from("connector"),
        ByteArray::from(bytes),
    ];
    for value in columns {
        let mut col = rg.next_column()?.unwrap();
        col.typed::<ByteArrayType>()
            .write_batch(&[value], None, None)?;
        col.close()?;
    }
    rg.close()?;
    w.close()?;
    Ok(())
}
#[test]
fn geoparquet_wkb_and_crs() -> Result<()> {
    let (d, c) = setup();
    write_parquet(&d.path().join("a.parquet"), None)?;
    let m = manifest(
        d.path(),
        "v1",
        vec![input(
            d.path(),
            "a.parquet",
            "overture",
            Provider::Overture,
            Format::GeoParquet,
        )?],
        true,
    )?;
    let release = c.sync(&m, true)?;
    assert_eq!(release.stats.unique_records, 1);
    let r = c
        .open("riyadh-test", None)?
        .get("overture", "connector", "c1")?
        .unwrap();
    assert_eq!(r.geometry.unwrap()["coordinates"], json!([46.7, 24.7]));
    write_parquet(
        &d.path().join("bad.parquet"),
        Some(json!({"id":{"authority":"EPSG","code":3857}})),
    )?;
    let m = manifest(
        d.path(),
        "bad",
        vec![input(
            d.path(),
            "bad.parquet",
            "overture",
            Provider::Overture,
            Format::GeoParquet,
        )?],
        true,
    )?;
    assert!(c.sync(&m, true).is_err());
    assert_eq!(c.active_release("riyadh-test")?, "v1");
    Ok(())
}

#[test]
fn regional_audit_deterministic_and_explicit_outside_geometry() -> Result<()> {
    use spector_map_data::regional::{audit, Bounds};
    let (d, c) = setup();
    fixture(
        d.path(),
        "a.geojson",
        &collection(vec![point("inside", 46.7), point("outside", 48.0)]),
    )?;
    fixture(
        d.path(),
        "b.geojson",
        &collection(vec![point("outside", 48.0), point("inside", 46.7)]),
    )?;
    for (release, filename) in [("v1", "a.geojson"), ("v2", "b.geojson")] {
        let m = manifest(
            d.path(),
            release,
            vec![input(
                d.path(),
                filename,
                "regional",
                Provider::Regional,
                Format::GeoJson,
            )?],
            true,
        )?;
        c.sync(&m, false)?;
    }
    let b: Bounds = "46.45,24.45,47.05,25.05".parse()?;
    let a1 = audit(&c.open("riyadh-test", Some("v1"))?, b)?;
    let a2 = audit(&c.open("riyadh-test", Some("v2"))?, b)?;
    assert_eq!(a1.total_records, 2);
    assert_eq!(a1.datasets["regional"].geometry_bbox_intersects_region, 1);
    assert_eq!(a1.datasets["regional"].geometry_bbox_outside_region, 1);
    assert_eq!(a1.normalized_records_sha256, a2.normalized_records_sha256);
    assert_ne!(a1.manifest_sha256, a2.manifest_sha256);
    assert!(c.active_release("riyadh-test").is_err());
    Ok(())
}

#[test]
fn overture_cdla_places_reject_mixed_license() -> Result<()> {
    let (d, c) = setup();
    let make = |license: &str| {
        json!({
            "type":"Feature","id":"p1","geometry":{"type":"Point","coordinates":[46.7,24.7]},
            "properties":{"theme":"places","type":"place","sources":[{"license":license}]}
        })
    };
    for (version, license, success) in [
        ("valid", "CDLA-Permissive-2.0", true),
        ("mixed", "Apache-2.0", false),
    ] {
        let filename = format!("{version}.geojson");
        fixture(d.path(), &filename, &collection(vec![make(license)]))?;
        let mut source = input(
            d.path(),
            &filename,
            "overture-places",
            Provider::Overture,
            Format::GeoJson,
        )?;
        source.theme = Some("places".into());
        source.license = "CDLA-Permissive-2.0".into();
        source.attribution = "Overture Maps".into();
        let m = manifest(d.path(), version, vec![source], true)?;
        assert_eq!(c.sync(&m, false).is_ok(), success);
    }
    Ok(())
}

#[test]
fn sparse_region_selection_keeps_original_way_references_and_caps_ids() -> Result<()> {
    use spector_map_data::{regional::Bounds, selection::select};
    let d = tempfile::tempdir()?;
    let pbf = fixture(
        d.path(),
        "fixture.pbf",
        include_bytes!("fixtures/osmpbf-test.osm.pbf"),
    )?;
    // Only node 105 is inside the tiny box; the connected way still needs 106 and 108.
    let bounds: Bounds = "11.628,52.122,11.629,52.123".parse()?;
    let ids = d.path().join("selection.ids");
    let s = select(&pbf, bounds, &ids, 100)?;
    assert_eq!(s.nodes_inside, 1);
    assert_eq!(s.requested_nodes, 3);
    assert_eq!(s.requested_ways, 1);
    let content = fs::read_to_string(&ids)?;
    assert!(content.contains("n105\n"));
    assert!(content.contains("n106\n"));
    assert!(content.contains("n108\n"));
    assert!(content.contains("w107\n"));
    assert!(select(&pbf, bounds, &d.path().join("failed.ids"), 1).is_err());
    assert!(!d.path().join("failed.ids").exists());
    Ok(())
}

#[test]
fn fusion_snapshot_pinning_reproducible_no_overwrite() -> Result<()> {
    let (d, c) = setup();
    fixture(
        d.path(),
        "fixture.pbf",
        include_bytes!("fixtures/osmpbf-test.osm.pbf"),
    )?;
    let feature = json!({
        "type":"Feature","id":"p1","geometry":{"type":"Point","coordinates":[46.7,24.7]},
        "properties":{"theme":"places","type":"place","names":{"primary":"Test Pharmacy"},
        "taxonomy":{"primary":"pharmacy"},"confidence":0.88,
        "sources":[{"license":"CDLA-Permissive-2.0"}]}
    });
    fixture(d.path(), "places.geojson", &collection(vec![feature]))?;
    let mut ov = input(
        d.path(),
        "places.geojson",
        "overture-places",
        Provider::Overture,
        Format::GeoJson,
    )?;
    ov.theme = Some("places".into());
    ov.license = "CDLA-Permissive-2.0".into();
    let osm = input(
        d.path(),
        "fixture.pbf",
        "osm",
        Provider::OpenStreetMap,
        Format::OsmPbf,
    )?;
    let m = manifest(d.path(), "fusion-source", vec![osm, ov], false)?;
    let release = c.sync(&m, false)?;
    let s = c.open("riyadh-test", Some("fusion-source"))?;
    let a = d.path().join("a.json");
    let b = d.path().join("b.json");
    let first = spector_map_data::fusion::fuse(&s, &a)?;
    let second = spector_map_data::fusion::fuse(&s, &b)?;
    assert_eq!(first.artifact_sha256, second.artifact_sha256);
    assert_eq!(fs::read(&a)?, fs::read(&b)?);
    assert_eq!(first.report.manifest_sha256, release.manifest_sha256);
    assert_eq!(first.report.input_records, release.stats.unique_records);
    assert_eq!(first.report.stats.overture_points, 1);
    assert_eq!(first.report.stats.overture_unlinked, 1);
    assert_eq!(first.report.stats.auto_linked_pairs, 0);
    let audit = spector_map_data::regional::audit(&s, "46.45,24.45,47.05,25.05".parse()?)?;
    assert_eq!(
        audit.normalized_records_sha256,
        first.report.normalized_records_sha256
    );
    assert!(spector_map_data::fusion::fuse(&s, &a).is_err());
    assert_eq!(fs::read(&a)?, fs::read(&b)?);
    assert!(first.report.fusion_policy_sha256.is_none());
    let policy = d.path().join("policy.json");
    let mut projected = json!({"schema_version":1, "region_id":"riyadh-test","country_iso":"UZ","revision":"synthetic", "locales":["uz-Latn","ru"]});
    let target = d.path().join("regional.json");
    for (k, v) in [
        ("region_id", json!("wrong")),
        ("schema_version", json!(2)),
        ("locales", json!(["ru", "ru"])),
        ("locales", json!(["uz-latn"])),
        ("country_iso", json!("uz")),
        ("revision", json!("")),
    ] {
        let mut invalid = projected.clone();
        invalid[k] = v;
        fs::write(&policy, serde_json::to_vec(&invalid)?)?;
        assert!(spector_map_data::fusion::fuse_with_policy(&s, &target, &policy).is_err());
        assert!(!target.exists());
    }
    fs::write(&policy, serde_json::to_vec(&projected)?)?;
    let profiled = spector_map_data::fusion::fuse_with_policy(&s, &target, &policy)?;
    assert!(profiled.report.fusion_policy_sha256.is_some());
    assert_ne!(
        profiled.report.fusion_version_id,
        first.report.fusion_version_id
    );
    projected["locales"] = json!(["ru", "uz-Latn"]);
    fs::write(&policy, serde_json::to_vec(&projected)?)?;
    let reordered =
        spector_map_data::fusion::fuse_with_policy(&s, &d.path().join("reordered.json"), &policy)?;
    assert_ne!(
        reordered.report.fusion_version_id,
        profiled.report.fusion_version_id
    );
    assert!(c.active_release("riyadh-test").is_err());
    Ok(())
}
