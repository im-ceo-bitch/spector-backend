use anyhow::Result;
use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
};
use geo::{Area, Geometry, Validation};
use geozero::{
    mvt::{Message, Tile},
    ToGeo,
};
use pmtiles::TileCoord;
use spector_map_data::Catalog;
use spector_maps_delivery::{
    model::Options,
    pack::{self, Pack},
    service,
};
use spector_road_graph::{model::BuildLimits, RoadGraph};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
    path::PathBuf,
};
use tower::ServiceExt;

fn fixture() -> Result<(
    tempfile::TempDir,
    spector_map_data::Snapshot,
    RoadGraph,
    spector_geocoding::model::Artifact,
)> {
    let d = tempfile::tempdir()?;
    let catalog = Catalog::new(d.path().join("catalog"));
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../maps/examples/maps-delivery/manifest.json");
    catalog.sync(&manifest, true)?;
    let snapshot = catalog.open("saudi-maps-delivery-synthetic", Some("v1"))?;
    let graph = RoadGraph::new(spector_road_graph::build(
        &snapshot,
        "osm",
        BuildLimits::default(),
    )?)?;
    let gazetteer = spector_geocoding::build(&snapshot, "osm", &graph)?;
    Ok((d, snapshot, graph, gazetteer))
}
fn props<'a>(
    l: &'a geozero::mvt::tile::Layer,
    f: &geozero::mvt::tile::Feature,
) -> BTreeMap<&'a str, &'a geozero::mvt::tile::Value> {
    assert_eq!(f.tags.len() % 2, 0);
    f.tags
        .as_chunks::<2>()
        .0
        .iter()
        .map(|i| (l.keys[i[0] as usize].as_str(), &l.values[i[1] as usize]))
        .collect()
}
fn coord(lon: f64, lat: f64, z: u8) -> TileCoord {
    let t = tile_grid::tms()
        .lookup("WebMercatorQuad")
        .unwrap()
        .tile(lon, lat, z)
        .unwrap();
    TileCoord::new(z, t.x as u32, t.y as u32).unwrap()
}
#[test]
fn roundtrip_layers_labels_holes_and_deterministic_pack() -> Result<()> {
    let (d, s, g, a) = fixture()?;
    let path = d.path().join("map.pmtiles");
    let (m, sha) = pack::build(&s, &g, &a, &path, Options::default())?;
    assert!(m.stats.skipped_invalid_geometry >= 1);
    assert!(!m.has_house_numbers());
    assert!(!m.vector_layers().iter().any(|l| l["id"] == "addresses"));
    let p = Pack::open(&path, &sha)?;
    let (m2, sha2) = pack::build(
        &s,
        &g,
        &a,
        &d.path().join("other.pmtiles"),
        Options::default(),
    )?;
    assert_eq!(sha, sha2);
    assert_eq!(m.stats.written_tiles, m2.stats.written_tiles);
    assert!(pack::build(&s, &g, &a, &path, Options::default()).is_err());
    let [w, s, e, n] = m.bounds;
    let grid = tile_grid::tms().lookup("WebMercatorQuad")?;
    let left = grid.tile(w, n, 17)?;
    let right = grid.tile(e, s, 17)?;
    let mut seen = BTreeSet::new();
    let mut hotel = 0;
    let mut holes = 0;
    let mut footway = false;
    for x in left.x..=right.x {
        for y in left.y..=right.y {
            let c = TileCoord::new(17, x as u32, y as u32)?;
            let Some(raw) = p.tile(c, false)? else {
                continue;
            };
            let compressed = p.tile(c, true)?.unwrap();
            let mut decoded = Vec::new();
            flate2::read::GzDecoder::new(&compressed[..]).read_to_end(&mut decoded)?;
            assert_eq!(raw, decoded);
            let t = Tile::decode(&raw[..])?;
            for l in &t.layers {
                seen.insert(l.name.clone());
                assert_eq!(l.version, 2);
                assert_eq!(l.extent, Some(4096));
                for f in &l.features {
                    let p = props(l, f);
                    let id = p["osm_id"].string_value.as_deref().unwrap();
                    assert!(!p
                        .keys()
                        .any(|s| s.contains("address") || s.contains("addr")));
                    assert_ne!(id, "node:29");
                    if id == "node:10" {
                        hotel += 1;
                        assert_eq!(
                            p["name_ar"].string_value.as_deref(),
                            Some("فندق أجياد التجريبي")
                        );
                    }
                    if id == "way:213" {
                        footway = true;
                        assert_eq!(p["taxi_graph_member"].bool_value, Some(false));
                    }
                    if l.name == "buildings" && id == "relation:300" {
                        let geom = f.to_geo()?;
                        let polygons = match geom {
                            Geometry::Polygon(p) => vec![p],
                            Geometry::MultiPolygon(p) => p.0,
                            _ => panic!("expected polygon"),
                        };
                        for polygon in polygons {
                            assert!(polygon.is_valid());
                            assert!(polygon.signed_area() > 0.);
                            holes += polygon.interiors().len();
                        }
                    }
                }
            }
        }
    }
    assert_eq!(hotel, 1, "points must have one owner at each zoom");
    assert!(holes > 0, "multipolygon hole must survive tile encoding");
    assert!(footway);
    assert_eq!(
        seen,
        BTreeSet::from_iter(
            [
                "roads",
                "water",
                "waterways",
                "landuse",
                "buildings",
                "places"
            ]
            .map(str::to_owned)
        )
    );
    let low = Tile::decode(&p.tile(coord(46.671, 24.70005, 8), false)?.unwrap()[..])?;
    assert!(!low.layers.iter().any(|l| l.name == "buildings"));
    assert!(Pack::open(&path, &"0".repeat(64)).is_err());
    Ok(())
}
#[test]
fn rejects_mismatched_sources_and_limits() -> Result<()> {
    let (d, s, g, mut a) = fixture()?;
    assert!(pack::build(
        &s,
        &g,
        &a,
        &d.path().join("limited"),
        Options {
            max_tiles: 1,
            ..Options::default()
        }
    )
    .is_err());
    a.graph_sha256 = "0".repeat(64);
    assert!(pack::build(&s, &g, &a, &d.path().join("mismatch"), Options::default()).is_err());
    assert!(!d.path().join("mismatch").exists());
    Ok(())
}
#[tokio::test]
async fn http_cache_gzip_coordinates_style_and_version() -> Result<()> {
    let (d, s, g, a) = fixture()?;
    let path = d.path().join("map.pmtiles");
    let (_, sha) = pack::build(&s, &g, &a, &path, Options::default())?;
    let app = service::router(
        Pack::open(&path, &sha)?,
        "http://127.0.0.1:8081",
        Some("https://fonts.example.test/{fontstack}/{range}.pbf".into()),
        2,
    )?;
    let c = coord(46.671, 24.70005, 17);
    let url = format!("/maps/{sha}/tiles/{}/{}/{}.pbf", c.z(), c.x(), c.y());
    let get = |uri: &str| Request::builder().uri(uri);
    let r = app.clone().oneshot(get(&url).body(Body::empty())?).await?;
    assert_eq!(r.status(), 200);
    assert_eq!(
        r.headers()["content-type"],
        "application/vnd.mapbox-vector-tile"
    );
    assert!(r.headers().get_all("vary").iter().any(|v| v
        .to_str()
        .unwrap()
        .to_ascii_lowercase()
        .contains("accept-encoding")));
    assert!(r.headers()["cache-control"].to_str()?.contains("immutable"));
    let etag = r.headers()["etag"].clone();
    let raw = to_bytes(r.into_body(), 3 * 1024 * 1024).await?;
    let r = app
        .clone()
        .oneshot(
            get(&url)
                .header("Accept-Encoding", "gzip")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(r.headers()["content-encoding"], "gzip");
    assert_ne!(r.headers()["etag"], etag);
    let body = to_bytes(r.into_body(), 3 * 1024 * 1024).await?;
    let mut decoded = Vec::new();
    flate2::read::GzDecoder::new(&body[..]).read_to_end(&mut decoded)?;
    assert_eq!(decoded, raw);
    let r = app
        .clone()
        .oneshot(
            get(&url)
                .header("If-None-Match", format!("W/{}", etag.to_str()?))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(r.status(), StatusCode::NOT_MODIFIED);
    let r = app
        .clone()
        .oneshot(
            get(&url)
                .header("Accept-Encoding", "gzip;q=0,identity;q=0")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(r.status(), 406);
    for (uri, status) in [
        (format!("/maps/{sha}/tiles/17/999999/0.pbf"), 400),
        (format!("/maps/{sha}/tiles/7/0/0.pbf"), 404),
        (format!("/maps/{sha}/tiles/17/0/0.pbf"), 204),
        (url.replace(&sha, &"0".repeat(64)), 404),
    ] {
        let r = app.clone().oneshot(get(&uri).body(Body::empty())?).await?;
        assert_eq!(r.status().as_u16(), status, "{uri}");
    }
    for path in [
        "/maps/current.json".to_string(),
        format!("/maps/{sha}/tilejson.json"),
        format!("/maps/{sha}/style-ar.json"),
        format!("/maps/{sha}/style-en.json"),
    ] {
        let r = app.clone().oneshot(get(&path).body(Body::empty())?).await?;
        assert_eq!(r.status(), 200);
        let v: serde_json::Value =
            serde_json::from_slice(&to_bytes(r.into_body(), 1024 * 1024).await?)?;
        if path.ends_with("tilejson.json") {
            assert!(v["tiles"][0].as_str().unwrap().contains(&sha));
            assert!(v["attribution"].is_string());
        }
        if path.ends_with("style-ar.json") {
            assert_eq!(v["version"], 8);
            assert!(v["glyphs"].is_string());
            assert!(v.to_string().contains("name_ar"));
        }
    }
    let r = app
        .clone()
        .oneshot(
            Request::builder()
                .method("HEAD")
                .uri(url)
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(r.status(), 200);
    assert!(to_bytes(r.into_body(), 1024).await?.is_empty());
    assert!(service::router(Pack::open(&path, &sha)?, "http://example.test", None, 1).is_err());
    Ok(())
}

#[tokio::test]
async fn pinned_assets_and_four_styles() -> Result<()> {
    use sha2::{Digest, Sha256};
    let (d, s, g, a) = fixture()?;
    let path = d.path().join("map.pmtiles");
    let (_, sha) = pack::build(&s, &g, &a, &path, Options::default())?;
    let root = d.path().join("assets");
    std::fs::create_dir_all(root.join("glyphs"))?;
    let mut files = BTreeMap::new();
    for file in [
        "sprite.json",
        "sprite.png",
        "sprite@2x.json",
        "sprite@2x.png",
        "glyphs/0-255.pbf",
        "glyphs/1536-1791.pbf",
        "glyphs/65024-65279.pbf",
    ] {
        std::fs::write(root.join(file), b"fixture")?;
        files.insert(file, format!("{:x}", Sha256::digest(b"fixture")));
    }
    let meta = serde_json::to_vec(
        &serde_json::json!({"schema_version":1,"font_stack":spector_maps_delivery::style::FONT,"files":files}),
    )?;
    std::fs::write(root.join("assets.json"), &meta)?;
    let asset_sha = format!("{:x}", Sha256::digest(&meta));
    assert!(spector_maps_delivery::assets::Assets::open(&root, &"0".repeat(64)).is_err());
    let assets = spector_maps_delivery::assets::Assets::open(&root, &asset_sha)?;
    let app = service::content_router_with_assets(
        Pack::open(&path, &sha)?,
        "http://127.0.0.1:8081",
        None,
        2,
        Some(assets),
    )?;
    let mut names = BTreeSet::new();
    for lang in ["ar", "en"] {
        for suffix in ["", "-dark"] {
            let r = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(format!("/maps/{sha}/style-{lang}{suffix}.json"))
                        .body(Body::empty())?,
                )
                .await?;
            assert_eq!(r.status(), 200);
            let v: serde_json::Value =
                serde_json::from_slice(&to_bytes(r.into_body(), 1024 * 1024).await?)?;
            assert!(v["glyphs"].as_str().unwrap().contains(&asset_sha));
            assert!(v["sprite"].as_str().unwrap().contains(&asset_sha));
            assert!(names.insert(v["name"].as_str().unwrap().to_owned()));
            let layers = v["layers"].as_array().unwrap();
            assert!(layers.iter().any(|l| l["id"] == "building-measured-height"
                && l["filter"] == serde_json::json!(["has", "height_m"])));
        }
    }
    let url = format!("/maps/assets/{asset_sha}/Spector%20Sans%20Regular/0-255.pbf");
    let r = app
        .clone()
        .oneshot(Request::builder().uri(&url).body(Body::empty())?)
        .await?;
    assert_eq!(r.status(), 200);
    let etag = r.headers()["etag"].clone();
    let r = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(&url)
                .header("If-None-Match", etag)
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(r.status(), 304);
    let r = app
        .oneshot(
            Request::builder()
                .uri(url.replace(&asset_sha, &"0".repeat(64)))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(r.status(), 404);
    std::fs::write(root.join("sprite.png"), b"corrupt")?;
    assert!(spector_maps_delivery::assets::Assets::open(&root, &asset_sha).is_err());
    Ok(())
}

#[test]
fn explicit_coverage_is_pinned_separately_from_source_extent() -> Result<()> {
    let (d, s, g, a) = fixture()?;
    let (m, _) = pack::build(
        &s,
        &g,
        &a,
        &d.path().join("full.pmtiles"),
        Options::default(),
    )?;
    let [w, so, e, n] = m.bounds;
    let chosen = [
        w + (e - w) * 0.1,
        so + (n - so) * 0.1,
        e - (e - w) * 0.1,
        n - (n - so) * 0.1,
    ];
    let path = d.path().join("pilot.pmtiles");
    let (pilot, sha) =
        pack::build_with_coverage(&s, &g, &a, &path, Options::default(), None, Some(chosen))?;
    assert_eq!(pilot.bounds, chosen);
    assert_eq!(pilot.source_bounds, Some(m.bounds));
    assert_eq!(Pack::open(&path, &sha)?.manifest.bounds, chosen);
    assert!(pack::build_with_coverage(
        &s,
        &g,
        &a,
        &d.path().join("invalid.pmtiles"),
        Options::default(),
        None,
        Some([w - 1., so, e, n])
    )
    .is_err());
    Ok(())
}

fn regional_policy(region_id: String) -> spector_road_graph::region::RegionPolicy {
    use spector_road_graph::{
        model::Coordinate,
        region::{DrivingSide, RegionPolicy},
    };
    let c = |lon, lat| Coordinate { lon, lat };
    RegionPolicy {
        schema_version: 1,
        region_id,
        country_iso: "SA".into(),
        revision: "test-only-v1".into(),
        timezone: "Asia/Riyadh".into(),
        locales: ["en", "uz-Latn", "uz-Cyrl", "ru"]
            .map(str::to_owned)
            .to_vec(),
        driving_side: DrivingSide::Right,
        access_model: "osm-motorcar-conservative-v1".into(),
        graph_bounds: [46., 24., 47., 25.],
        coverage: vec![vec![vec![
            c(46., 24.),
            c(47., 24.),
            c(47., 25.),
            c(46., 25.),
            c(46., 24.),
        ]]],
        speed_priors_kmh: [90, 70, 55, 45, 35, 30, 25, 10, 15, 30],
        policy_sources: vec!["test-only multilingual synthetic fixture".into()],
    }
}

#[test]
fn building_numbers_keep_way_id_and_do_not_leak_to_buildings_or_low_zooms() -> Result<()> {
    let d = tempfile::tempdir()?;
    let catalog = Catalog::new(d.path().join("catalog"));
    let manifest =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../examples/endpoints/manifest.json");
    catalog.sync(&manifest, true)?;
    let s = catalog.open("saudi-endpoints-synthetic", Some("v1"))?;
    let graph = RoadGraph::new(spector_road_graph::build_regional(
        &s,
        "osm",
        BuildLimits::default(),
        regional_policy(s.meta.manifest.region.clone()),
    )?)?;
    let gaz = spector_geocoding::build(&s, "osm", &graph)?;
    for z in [15, 16] {
        let path = d.path().join(format!("buildings-{z}.pmtiles"));
        let options = Options {
            max_zoom: z,
            ..Options::default()
        };
        let (m, sha) = pack::build(&s, &graph, &gaz, &path, options)?;
        let pack = Pack::open(&path, &sha)?;
        let audit = spector_maps_delivery::audit::run(&pack)?;
        assert_eq!(m.has_house_numbers(), z == 16);
        assert_eq!(
            m.vector_layers().iter().any(|l| l["id"] == "addresses"),
            z == 16
        );
        assert_eq!(
            audit["distinct_source_ids_at_max_zoom"]["addresses"].as_u64(),
            (z == 16).then_some(2)
        );
        for (id, number, lon, lat) in [
            ("way:600", "١٢٣٤", 46.67108, 24.70014),
            ("way:601", "5678", 46.67093, 24.69975),
        ] {
            let raw = pack.tile(coord(lon, lat, z), false)?.unwrap();
            let decoded = Tile::decode(raw.as_slice())?;
            let buildings = decoded
                .layers
                .iter()
                .find(|l| l.name == "buildings")
                .unwrap();
            assert!(!buildings.keys.iter().any(|k| k == "number"));
            let addresses = decoded.layers.iter().find(|l| l.name == "addresses");
            assert_eq!(addresses.is_some(), z == 16);
            if let Some(layer) = addresses {
                assert!(layer.features.iter().any(|f| {
                    let values = props(layer, f);
                    values["osm_id"].string_value.as_deref() == Some(id)
                        && values["number"].string_value.as_deref() == Some(number)
                }));
            }
        }
    }
    Ok(())
}

#[tokio::test]
async fn regional_pack_localized_labels_motorcar_styles_and_policy_pins() -> Result<()> {
    let (d, s, legacy, legacy_gaz) = fixture()?;
    let policy = regional_policy(s.meta.manifest.region.clone());
    let graph = RoadGraph::new(spector_road_graph::build_regional(
        &s,
        "osm",
        BuildLimits::default(),
        policy.clone(),
    )?)?;
    let mut gaz = spector_geocoding::build(&s, "osm", &graph)?;
    let p = gaz.places.iter_mut().find(|p| p.id == "node:10").unwrap();
    p.names_by_locale
        .insert("ru".into(), "Гостиница Тестовая".into());
    p.names_by_locale
        .insert("uz-Latn".into(), "Sinov mehmonxonasi".into());
    let center = p.coordinate;
    let path = d.path().join("regional.pmtiles");
    assert!(pack::build(&s, &graph, &legacy_gaz, &path, Options::default()).is_err());
    assert!(pack::build(&s, &legacy, &gaz, &path, Options::default()).is_err());
    let (mut m, sha) = pack::build(&s, &graph, &gaz, &path, Options::default())?;
    assert_eq!(m.schema_version, 2);
    assert_eq!(m.region_policy.as_ref(), Some(&policy));
    m.region_policy.as_mut().unwrap().region_id = "wrong".into();
    assert!(m.validate().is_err());
    let pack = Pack::open(&path, &sha)?;
    assert_eq!(pack.manifest.region_policy.as_ref(), Some(&policy));
    let audit = spector_maps_delivery::audit::run(&pack)?;
    assert!(audit["name_tag_instances"]["name_ru"].as_u64().unwrap() > 0);
    assert!(pack.manifest.has_house_numbers());
    assert_eq!(audit["distinct_source_ids_at_max_zoom"]["addresses"], 2);
    let labels = spector_maps_delivery::audit::scan(&pack, true)?;
    for locale in &policy.locales {
        assert!(labels["display_label_codepoints"][locale]
            .as_array()
            .unwrap()
            .contains(&serde_json::json!('٧' as u32)));
    }
    for z in [15, 16, 17] {
        let bytes = pack.tile(coord(center.lon, center.lat, z), false)?.unwrap();
        let decoded = Tile::decode(bytes.as_slice())?;
        let layer = decoded.layers.iter().find(|l| l.name == "addresses");
        if z < 16 {
            assert!(layer.is_none());
            continue;
        }
        let layer = layer.unwrap();
        assert!(layer.features.iter().any(|f| {
            let values = props(layer, f);
            assert_eq!(values.len(), 3);
            assert!(matches!(f.to_geo().unwrap(), Geometry::Point(_)));
            values["osm_id"].string_value.as_deref() == Some("node:10")
                && values["number"].string_value.as_deref() == Some("١٢٣٤")
                && values["class"].string_value.as_deref() == Some("house_number")
        }));
    }
    let tile = pack
        .tile(coord(center.lon, center.lat, 17), false)?
        .unwrap();
    let decoded = Tile::decode(tile.as_slice())?;
    let places = decoded.layers.iter().find(|l| l.name == "places").unwrap();
    assert!(places.features.iter().any(|f| props(places, f)
        .get("name_ru")
        .and_then(|v| v.string_value.as_deref())
        == Some("Гостиница Тестовая")));
    let roads = decoded.layers.iter().find(|l| l.name == "roads").unwrap();
    assert!(roads.keys.iter().any(|k| k == "motorcar_graph_member"));
    assert!(!roads.keys.iter().any(|k| k == "taxi_graph_member"));
    let app = service::router(
        pack,
        "http://127.0.0.1:8081",
        Some("https://fonts.example.test/{fontstack}/{range}.pbf".into()),
        1,
    )?;
    let get = |uri: &str| Request::builder().uri(uri).body(Body::empty());
    let current = app.clone().oneshot(get("/maps/current.json")?).await?;
    let current: serde_json::Value =
        serde_json::from_slice(&to_bytes(current.into_body(), 1_000_000).await?)?;
    assert!(current["styles"]["uz-Latn"]["night"]
        .as_str()
        .unwrap()
        .ends_with("/style-uz-Latn-dark.json"));
    assert!(current["styles"]["ar"].is_null());
    let tilejson = app
        .clone()
        .oneshot(get(&format!("/maps/{sha}/tilejson.json"))?)
        .await?;
    let tilejson: serde_json::Value =
        serde_json::from_slice(&to_bytes(tilejson.into_body(), 1_000_000).await?)?;
    let number_layer = tilejson["vector_layers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["id"] == "addresses")
        .unwrap();
    assert_eq!(number_layer["minzoom"], 16);
    assert_eq!(
        number_layer["fields"],
        serde_json::json!({"osm_id":"String","class":"String","number":"String"})
    );
    let fields = &tilejson["vector_layers"][0]["fields"];
    assert_eq!(fields["name_uz-Latn"], "String");
    assert_eq!(fields["motorcar_graph_member"], "Boolean");
    assert!(fields["taxi_graph_member"].is_null());
    for lang in &policy.locales {
        for suffix in ["", "-dark"] {
            let r = app
                .clone()
                .oneshot(get(&format!("/maps/{sha}/style-{lang}{suffix}.json"))?)
                .await?;
            assert_eq!(r.status(), 200);
            let style = String::from_utf8(to_bytes(r.into_body(), 1_000_000).await?.to_vec())?;
            assert!(style.contains(&format!("name_{lang}")));
        }
    }
    for lang in ["ar", "xx", "ru-dark-dark"] {
        let r = app
            .clone()
            .oneshot(get(&format!("/maps/{sha}/style-{lang}.json"))?)
            .await?;
        assert_eq!(r.status(), 404);
    }
    Ok(())
}

#[tokio::test]
async fn style_rotation_requires_new_pin_but_preserves_legacy_url() -> Result<()> {
    use sha2::{Digest, Sha256};
    let (d, snapshot, graph, gazetteer) = fixture()?;
    let path = d.path().join("map.pmtiles");
    let (_, sha) = pack::build(&snapshot, &graph, &gazetteer, &path, Options::default())?;
    let origin = "http://127.0.0.1:8081";
    let alias = format!("/maps/{sha}/style-en.json");
    let mut pins: Vec<String> = Vec::new();
    let mut etags: Vec<axum::http::HeaderValue> = Vec::new();
    for labels in [false, true, false] {
        let pack = Pack::open(&path, &sha)?;
        let rendered = spector_maps_delivery::audit::scan(&pack, true)?;
        assert!(rendered["display_label_codepoints"]["ar"].is_array());
        assert!(rendered["road_structure"]["draw_level_instances"].is_object());
        let app = service::router(
            pack,
            origin,
            labels.then(|| "https://fonts.example.test/{fontstack}/{range}.pbf".to_owned()),
            1,
        )?;
        let get = |url: &str| Request::builder().uri(url);
        let current = app
            .clone()
            .oneshot(get("/maps/current.json").body(Body::empty())?)
            .await?;
        let meta: serde_json::Value =
            serde_json::from_slice(&to_bytes(current.into_body(), 1024 * 1024).await?)?;
        assert_eq!(meta["style_en"], format!("{origin}{alias}"));
        let mut request = get(&alias);
        if let Some(last) = etags.last() {
            request = request.header("if-none-match", last);
        }
        let r = app.clone().oneshot(request.body(Body::empty())?).await?;
        assert_eq!(r.status(), 200);
        assert_eq!(r.headers()["cache-control"], "no-store");
        let etag = r.headers()["etag"].clone();
        let body = to_bytes(r.into_body(), 1024 * 1024).await?;
        let hash = format!("{:x}", Sha256::digest(&body));
        let pin = format!("/maps/{sha}/styles/{hash}/style-en.json");
        assert_eq!(meta["pinned_styles"]["en"]["day"], format!("{origin}{pin}"));
        let r = app.clone().oneshot(get(&pin).body(Body::empty())?).await?;
        assert_eq!(r.status(), 200);
        assert!(r.headers()["cache-control"].to_str()?.contains("immutable"));
        assert_eq!(to_bytes(r.into_body(), 1024 * 1024).await?, body);
        let r = app
            .clone()
            .oneshot(
                get(&pin)
                    .header("if-none-match", &etag)
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(r.status(), 304);
        if let Some(old) = pins.last() {
            let r = app.oneshot(get(old).body(Body::empty())?).await?;
            assert_eq!(r.status(), 404);
            assert_eq!(r.headers()["cache-control"], "no-store");
        }
        pins.push(pin);
        etags.push(etag);
    }
    assert_ne!(pins[0], pins[1]);
    assert_eq!(pins[0], pins[2]);
    assert_eq!(etags[0], etags[2]);
    Ok(())
}
