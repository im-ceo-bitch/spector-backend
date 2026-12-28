//! Exercise the complete regional search engine on the existing synthetic
//! fixture under a multilingual test policy. No field observations or data pack.
use anyhow::Result;
use spector_geocoding::{build, model::*, Engine};
use spector_map_data::Catalog;
use spector_road_graph::{
    build_regional,
    model::{BuildLimits, Coordinate},
    region::{DrivingSide, RegionPolicy},
    RoadGraph,
};
use std::path::PathBuf;

fn query(text: &str) -> SearchRequest {
    serde_json::from_value(serde_json::json!({"query":text, "language":"uz-Latn"})).unwrap()
}

fn fixture() -> Result<(RoadGraph, Artifact)> {
    let dir = tempfile::tempdir()?;
    let catalog = Catalog::new(dir.path());
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../maps/examples/geocoding/manifest.json");
    catalog.sync(&manifest, true)?;
    let snapshot = catalog.open("saudi-geocoding-synthetic", Some("v1"))?;
    let [w, s, e, n] = [46.65, 24.68, 46.69, 24.72];
    let c = |x, y| Coordinate::new(x, y).unwrap();
    let policy = RegionPolicy {
        schema_version: 1,
        region_id: snapshot.meta.manifest.region.clone(),
        country_iso: "UZ".into(),
        revision: "synthetic-test-v1".into(),
        timezone: "Asia/Tashkent".into(),
        locales: ["uz-Latn", "uz-Cyrl", "ru", "en"]
            .map(str::to_owned)
            .to_vec(),
        driving_side: DrivingSide::Right,
        access_model: "osm-taxi-conservative-v1".into(),
        graph_bounds: [w, s, e, n],
        coverage: vec![vec![vec![c(w, s), c(e, s), c(e, n), c(w, n), c(w, s)]]],
        speed_priors_kmh: [90, 70, 55, 45, 35, 30, 25, 10, 15, 30],
        policy_sources: vec!["synthetic tests only".into()],
    };
    let graph = RoadGraph::new(build_regional(
        &snapshot,
        "osm",
        BuildLimits::default(),
        policy,
    )?)?;
    let gaz = build(&snapshot, "osm", &graph)?;
    Ok((graph, gaz))
}

#[test]
fn recovered_labels_are_uncertain_and_respect_filters_and_numbers() -> Result<()> {
    let (graph, mut gaz) = fixture()?;
    let c = |x, y| Coordinate::new(x, y).unwrap();
    let hotel = gaz.places.iter_mut().find(|p| p.id == "node:10").unwrap();
    hotel
        .names_by_locale
        .insert("uz-Latn".into(), "Gʻalaba mehmonxonasi".into());
    hotel.aliases.push("Yangi Shahar".into());
    hotel.address.street = Some("Qoʻrgʻon koʻchasi".into());
    hotel.address.building_number = Some("12".into());
    let engine = Engine::new(gaz, &graph)?;
    for text in [
        "Ғалаба меҳмонхонаси",
        "Гостиница Ғалаба",
        "Янги Шаҳар",
        "Қўрғон кўчаси 12",
    ] {
        let result = engine.search(query(text))?;
        assert!(result.ambiguous, "{text}");
        assert_eq!(result.hits.len(), 1, "{text}");
        let hit = &result.hits[0];
        assert_eq!(hit.place.id, "node:10");
        assert_eq!(hit.label, "Gʻalaba mehmonxonasi");
        assert_eq!(hit.match_kind, MatchKind::Approximate);
        assert!(!hit.address_verified);
    }
    let direct = engine.search(query("Gʻalaba mehmonxonasi"))?;
    assert_eq!(direct.hits[0].match_kind, MatchKind::ExactName);
    for term in [
        "Қўрғон кўчаси 13",
        "Қўрғон кўчаси 12/2",
        "Янги Шаҳар Unknown",
    ] {
        assert!(engine.search(query(term))?.hits.is_empty(), "{term}");
    }
    let request = query("Ғалаба меҳмонхонаси");
    let mut strict = request.clone();
    strict.fuzzy = false;
    assert!(engine.search(strict)?.hits.is_empty());
    let mut structured = request.clone();
    structured.structured_address = Some(AddressFilter {
        building_number: Some("12".into()),
        ..Default::default()
    });
    assert!(engine.search(structured)?.hits.is_empty());
    let mut filtered = request.clone();
    filtered.category = Some(Category::Airport);
    assert!(engine.search(filtered)?.hits.is_empty());
    let mut radius = request.clone();
    radius.near = Some(c(46.672, 24.7));
    radius.radius_m = Some(5.);
    assert!(engine.search(radius)?.hits.is_empty());
    let restricted = engine.with_service_bounds([46.672, 24.69, 46.68, 24.71])?;
    assert!(restricted.search(request)?.hits.is_empty());
    Ok(())
}

#[test]
fn street_digits_never_replace_the_house_number() -> Result<()> {
    let (graph, mut gaz) = fixture()?;
    let hotel = gaz.places.iter_mut().find(|p| p.id == "node:10").unwrap();
    hotel.address.street = Some("8-Mart koʻchasi".into());
    hotel.address.building_number = Some("12A".into());
    let engine = Engine::new(gaz, &graph)?;
    let text = "8-Mart koʻchasi 12a";
    let mut exact = query(text);
    exact.fuzzy = false;
    let response = engine.search(exact)?;
    assert_eq!(response.hits.len(), 1);
    let hit = &response.hits[0];
    assert_eq!(hit.place.id, "node:10");
    assert_eq!(hit.match_kind, MatchKind::MappedAddress);
    assert!(!hit.address_verified);
    for invalid in [
        "8-Mart koʻchasi 12",
        "8-Mart koʻchasi 12B",
        "8-Mart koʻchasi 12/A",
        "8-Mart koʻchasi 12A/2",
        "9-Mart koʻchasi 12A",
        "8-Mart koʻchasi / 12A",
        "8-Mart koʻchasi 12A 3",
    ] {
        assert!(engine.search(query(invalid))?.hits.is_empty(), "{invalid}");
    }
    let mut category = query(text);
    category.category = Some(Category::Airport);
    assert!(engine.search(category)?.hits.is_empty());
    let mut radius = query(text);
    radius.near = Some(Coordinate::new(46.672, 24.7)?);
    radius.radius_m = Some(5.);
    assert!(engine.search(radius)?.hits.is_empty());
    let mut structured = query(text);
    structured.structured_address = Some(AddressFilter {
        building_number: Some("13".into()),
        ..Default::default()
    });
    assert!(engine.search(structured)?.hits.is_empty());
    let restricted = engine.with_service_bounds([46.672, 24.69, 46.68, 24.71])?;
    assert!(restricted.search(query(text))?.hits.is_empty());
    Ok(())
}
