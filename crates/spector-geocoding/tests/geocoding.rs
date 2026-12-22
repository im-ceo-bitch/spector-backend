use anyhow::Result;
use spector_geocoding::{build, model::*, storage, Engine};
use spector_map_data::Catalog;
use spector_road_graph::{
    build as build_graph,
    model::{BuildLimits, Coordinate},
    RoadGraph,
};
use std::path::PathBuf;

fn c(lon: f64, lat: f64) -> Coordinate {
    Coordinate::new(lon, lat).unwrap()
}
fn fixture() -> Result<(RoadGraph, Artifact)> {
    let dir = tempfile::tempdir()?;
    let catalog = Catalog::new(dir.path());
    let manifest =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/geocoding/manifest.json");
    catalog.sync(&manifest, true)?;
    let snapshot = catalog.open("saudi-geocoding-synthetic", Some("v1"))?;
    let graph = RoadGraph::new(build_graph(&snapshot, "osm", BuildLimits::default())?)?;
    let artifact = build(&snapshot, "osm", &graph)?;
    Ok((graph, artifact))
}
fn query(s: &str) -> SearchRequest {
    SearchRequest {
        query: s.into(),
        language: Language::En,
        near: None,
        radius_m: None,
        category: None,
        limit: 10,
        fuzzy: true,
    }
}
fn pickup(coordinate: Coordinate) -> PickupRequest {
    PickupRequest {
        coordinate,
        radius_m: 200.,
        limit: 12,
        driver_origin: None,
    }
}

#[test]
fn arabic_diacritics_digits_english_prefix_and_typo() -> Result<()> {
    let (g, a) = fixture()?;
    let engine = Engine::new(a, &g)?;
    let mut q = query("فُنْدُق أَجْيَاد ۱۲۳۴");
    q.language = Language::Ar;
    let result = engine.search(q)?;
    assert_eq!(result.hits[0].place.id, "node:10");
    assert_eq!(result.hits[0].label, "فندق أجياد التجريبي");
    assert_eq!(
        result.hits[0].place.address.building_number.as_deref(),
        Some("١٢٣٤")
    );
    let result = engine.search(query("Synthetic Ajyad Hot"))?;
    assert!(result.hits.iter().any(|h| h.place.id == "node:10"));
    let result = engine.search(query("Ajyda Hotel"))?;
    assert!(result.hits.iter().any(|h| h.place.id == "node:10"));
    let mut q = query("Ajyda Hotel");
    q.fuzzy = false;
    assert!(engine.search(q)?.hits.is_empty());
    assert!(engine.search(query("فندق اجياد 1235"))?.hits.is_empty()); // digits never fuzzy
    Ok(())
}
#[test]
fn category_and_hard_radius_apply_before_text_shortlist() -> Result<()> {
    let (g, a) = fixture()?;
    let engine = Engine::new(a, &g)?;
    let mut q = query("Synthetic Ajyad Hotel");
    q.near = Some(c(46.671, 24.7));
    q.radius_m = Some(100.);
    q.category = Some(Category::Hotel);
    let result = engine.search(q.clone())?;
    assert_eq!(result.hits.len(), 1);
    assert_eq!(result.hits[0].place.id, "node:10");
    assert!(result.hits[0].distance_m.unwrap() < 100.);
    q.near = Some(c(47., 25.));
    assert!(engine.search(q)?.hits.is_empty());
    let mut q = query("Airport");
    q.category = Some(Category::Airport);
    assert!(engine
        .search(q)?
        .hits
        .iter()
        .all(|h| h.place.category == Category::Airport));
    let mut q = query("Airport");
    q.category = Some(Category::Hotel);
    assert!(engine.search(q)?.hits.is_empty());
    Ok(())
}
#[test]
fn fragmented_multipolygon_respects_hole_and_missing_geometry() -> Result<()> {
    let (g, a) = fixture()?;
    let p = a.places.iter().find(|p| p.id == "relation:300").unwrap();
    assert_eq!(p.geometry_kind, GeometryKind::AreaInteriorPoint);
    assert!(
        p.coordinate.lon > 46.6700
            && p.coordinate.lon < 46.6704
            && p.coordinate.lat > 24.70035
            && p.coordinate.lat < 24.7007
    );
    assert!(
        !(p.coordinate.lon >= 46.67012
            && p.coordinate.lon <= 46.67026
            && p.coordinate.lat >= 24.70045
            && p.coordinate.lat <= 24.7006)
    );
    assert_eq!(
        a.places
            .iter()
            .find(|p| p.id == "relation:301")
            .unwrap()
            .geometry_kind,
        GeometryKind::RelationLabel
    );
    assert!(!a.places.iter().any(|p| p.id == "way:203"));
    assert!(a.stats.missing_or_invalid_geometry >= 1);
    assert!(a
        .places
        .iter()
        .any(|p| p.id == "way:100" && p.geometry_kind == GeometryKind::RoadRepresentative));
    let engine = Engine::new(a, &g)?;
    assert_eq!(
        engine.search(query("Synthetic Palm Mall"))?.hits[0]
            .place
            .id,
        "relation:300"
    );
    Ok(())
}
#[test]
fn reverse_preserves_distance_and_no_false_address() -> Result<()> {
    let (g, a) = fixture()?;
    let engine = Engine::new(a, &g)?;
    let response = engine.reverse(ReverseRequest {
        coordinate: c(46.671, 24.70005),
        radius_m: 100.,
        limit: 10,
        language: Language::Ar,
    })?;
    assert_eq!(response.places[0].place.id, "node:10");
    assert_eq!(response.places[0].distance_m, 0.);
    assert!(response
        .places
        .windows(2)
        .all(|w| w[0].distance_m <= w[1].distance_m));
    assert!(response.nearby_road.is_some());
    assert!(!response.address_verified);
    let response = engine.reverse(ReverseRequest {
        coordinate: c(47., 25.),
        radius_m: 10.,
        limit: 10,
        language: Language::En,
    })?;
    assert!(response.places.is_empty() && response.nearby_road.is_none());
    Ok(())
}
#[test]
fn pickup_ranks_evidence_excludes_dangerous_and_private_roads() -> Result<()> {
    let (g, a) = fixture()?;
    assert!(a.excluded_pickup_ways.contains(&102));
    assert!(!g.artifact().edges.iter().any(|e| e.osm_way == 103)); // Block 03 excludes driveways
    assert!(g.artifact().edges.iter().any(|e| e.osm_way == 105)); // taxi-drivable but private
    assert!(a.excluded_pickup_ways.contains(&105));
    assert!(
        !a.places
            .iter()
            .find(|p| p.id == "node:13")
            .unwrap()
            .pickup_evidence
    );
    assert!(
        !a.places
            .iter()
            .find(|p| p.id == "node:16")
            .unwrap()
            .pickup_evidence
    );
    let engine = Engine::new(a, &g)?;
    let r = engine.pickup(pickup(c(46.671, 24.70005)))?;
    assert_eq!(r.candidates[0].evidence, Evidence::MappedTaxiStand);
    assert_eq!(r.candidates[0].source_place_id.as_deref(), Some("node:11"));
    assert!(r
        .candidates
        .iter()
        .all(|c| c.road.osm_way == 100 && c.requires_local_confirmation));
    assert!(
        !r.stopping_permission_verified && !r.pedestrian_access_verified && !r.curb_side_verified
    );
    assert!(r.candidates.iter().all(|c| c.passenger_offset_m <= 200.));
    assert!(r.candidates.iter().all(|c| !matches!(
        c.source_place_id.as_deref(),
        Some("node:13" | "node:14" | "node:16")
    )));
    let mut request = pickup(c(46.6715, 24.70101));
    request.radius_m = 25.;
    assert!(engine.pickup(request)?.candidates.is_empty());
    Ok(())
}
#[test]
fn pickup_driver_approach_checks_actual_target_segment() -> Result<()> {
    let (g, a) = fixture()?;
    let engine = Engine::new(a, &g)?;
    let mut q = pickup(c(46.671, 24.70005));
    q.driver_origin = Some(c(46.670, 24.700));
    let r = engine.pickup(q.clone())?;
    assert!(r.candidates.iter().any(|c|matches!(c.approach,Approach::MatchedRoad{distance_m,baseline_duration_s} if distance_m>0. && baseline_duration_s>0.)));
    q.driver_origin = Some(c(47., 25.));
    let r = engine.pickup(q)?;
    assert!(!r.candidates.is_empty());
    assert!(r
        .candidates
        .iter()
        .all(|c| matches!(c.approach, Approach::NoOriginSnap)));
    Ok(())
}
#[test]
fn artifact_roundtrip_tampering_and_mismatched_graph_rejected() -> Result<()> {
    let (g, a) = fixture()?;
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("geo.json");
    let sha = storage::save(&a, &path)?;
    let loaded = storage::load(&path)?;
    assert_eq!(sha, storage::fingerprint(&loaded)?);
    assert!(storage::save(&a, &path).is_err());
    Engine::new(loaded, &g)?;
    let mut bad = a.clone();
    bad.graph_sha256 = "0".repeat(64);
    assert!(Engine::new(bad, &g).is_err());
    let mut data: serde_json::Value = serde_json::from_slice(&std::fs::read(&path)?)?;
    data["gazetteer"]["places"][0]["name"] = serde_json::json!("tampered");
    std::fs::write(&path, serde_json::to_vec(&data)?)?;
    assert!(storage::load(&path).is_err());
    Ok(())
}
#[test]
fn request_validation_and_empty_data_are_explicit() -> Result<()> {
    let (g, a) = fixture()?;
    let engine = Engine::new(a, &g)?;
    assert!(engine.search(query("!!!")).is_err());
    assert!(engine.search(query(&"a ".repeat(9))).is_err());
    let mut q = query("Hotel");
    q.radius_m = Some(1.);
    assert!(engine.search(q).is_err());
    let mut q = query("Hotel");
    q.limit = 0;
    assert!(engine.search(q).is_err());
    assert!(engine.pickup(pickup(c(0., 0.))).is_err());
    let mut q = pickup(c(46.671, 24.7));
    q.radius_m = 1000.;
    assert!(engine.pickup(q).is_err());
    let mut q = pickup(c(46.671, 24.7));
    q.limit = 13;
    assert!(engine.pickup(q).is_err());
    assert!(engine.pickup(pickup(c(47., 25.)))?.candidates.is_empty());
    Ok(())
}

#[test]
fn search_hard_radius_not_lost_in_broad_text_results() -> Result<()> {
    let (g, mut a) = fixture()?;
    let template = a.places.iter().find(|p| p.id == "node:10").unwrap().clone();
    for n in 1000..1300 {
        let mut p = template.clone();
        p.id = format!("node:{n}");
        p.coordinate = c(47., 25.);
        a.places.push(p);
    }
    a.places.sort_by(|a, b| a.id.cmp(&b.id));
    a.stats.indexed_places = a.places.len();
    let engine = Engine::new(a, &g)?;
    let r = engine.search(query("Synthetic Ajyad Hotel"))?;
    assert!(r.shortlist_truncated);
    let mut q = query("Synthetic Ajyad Hotel");
    q.near = Some(c(46.671, 24.7));
    q.radius_m = Some(100.);
    let r = engine.search(q)?;
    assert_eq!(r.hits.len(), 1);
    assert_eq!(r.hits[0].place.id, "node:10");
    assert!(!r.shortlist_truncated);
    Ok(())
}
#[test]
fn generic_road_only_never_claims_a_mapped_stand() -> Result<()> {
    let (g, a) = fixture()?;
    let engine = Engine::new(a, &g)?;
    let mut q = pickup(c(46.6704, 24.7));
    q.radius_m = 5.;
    let r = engine.pickup(q)?;
    assert!(!r.candidates.is_empty());
    assert!(r
        .candidates
        .iter()
        .all(|c| c.evidence == Evidence::ApproximateRoad
            && c.source_place_id.is_none()
            && c.requires_local_confirmation));
    Ok(())
}
