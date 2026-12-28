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
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../maps/examples/geocoding/manifest.json");
    catalog.sync(&manifest, true)?;
    let snapshot = catalog.open("saudi-geocoding-synthetic", Some("v1"))?;
    let graph = RoadGraph::new(build_graph(&snapshot, "osm", BuildLimits::default())?)?;
    let artifact = build(&snapshot, "osm", &graph)?;
    Ok((graph, artifact))
}
fn query(s: &str) -> SearchRequest {
    SearchRequest {
        query: s.into(),
        structured_address: None,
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
        site_id: None,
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
        selected_place_id: None,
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
        selected_place_id: None,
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
    assert!(r.candidates.iter().any(|c|matches!(c.approach,Approach::MatchedRoad{distance_m,baseline_duration_s,..} if distance_m>0. && baseline_duration_s>0.)));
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
    // Bounding the service, without a near/radius query, must filter before TopDocs.
    let bounded = engine.with_service_bounds([46.6709, 24.6999, 46.6711, 24.7001])?;
    let r = bounded.search(query("Synthetic Ajyad Hotel"))?;
    assert!(!r.shortlist_truncated);
    assert_eq!(r.hits.len(), 1);
    assert_eq!(r.hits[0].place.id, "node:10");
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

#[test]
fn maps05_structured_address_and_short_code_are_not_official_certification() -> Result<()> {
    let (g, a) = fixture()?;
    let engine = Engine::new(a, &g)?;
    let mut q = query("");
    q.structured_address = Some(AddressFilter {
        building_number: Some("۱۲۳۴".into()),
        ..Default::default()
    });
    let r = engine.search(q.clone())?;
    assert_eq!(r.hits[0].place.id, "node:10");
    assert_eq!(r.hits[0].match_kind, MatchKind::MappedAddress);
    assert!(!r.hits[0].address_verified);
    q.structured_address.as_mut().unwrap().building_number = Some("1235".into());
    assert!(engine.search(q.clone())?.hits.is_empty());
    q.structured_address.as_mut().unwrap().building_number = Some("12A".into());
    assert!(engine.search(q.clone()).is_err());
    q.structured_address = Some(AddressFilter::default());
    assert!(engine.search(q).is_err());
    let r = engine.search(query("ABCD ۱۲۳۴"))?;
    assert_eq!(r.status, SearchStatus::OfficialShortAddressUnavailable);
    assert!(r.hits.is_empty());
    Ok(())
}
#[test]
fn maps05_exact_alias_cross_script_and_category_nearby() -> Result<()> {
    let (g, a) = fixture()?;
    let engine = Engine::new(a, &g)?;
    let r = engine.search(query("Synthetic Ajyad Hotel"))?;
    assert!(matches!(
        r.hits[0].match_kind,
        MatchKind::ExactName | MatchKind::ExactAlias
    ));
    assert!(!r.hits[0].address_verified);
    let r = engine.search(query("funduq ajyad"))?;
    assert!(r.hits.iter().any(|h| h.place.id == "node:10"));
    assert!(r.ambiguous);
    let mut q = query("");
    q.near = Some(c(46.671, 24.7));
    q.radius_m = Some(100.);
    q.category = Some(Category::Hotel);
    let r = engine.search(q)?;
    assert_eq!(r.hits[0].place.id, "node:10");
    assert_eq!(r.hits[0].match_kind, MatchKind::NearbyCategory);
    assert!(r.hits.iter().all(|h| h.distance_m.unwrap() <= 100.));
    Ok(())
}
#[test]
fn maps05_overlay_is_pinned_and_never_pickup_evidence() -> Result<()> {
    use spector_geocoding::{
        fusion::FusionProvenance,
        overlay::{self, Entry, Overlay},
    };
    let (g, a) = fixture()?;
    let p = Place {
        id: "overture:fake-fixture".into(),
        category: Category::Hotel,
        coordinate: c(46.671, 24.7),
        geometry_kind: GeometryKind::MappedPoint,
        name: Some("Unique Overlay Hotel".into()),
        name_ar: None,
        name_en: None,
        names_by_locale: Default::default(),
        aliases: vec![],
        address: Address::default(),
        pickup_evidence: false,
    };
    let mut o = Overlay {
        profile: overlay::PROFILE.into(),
        gazetteer_sha256: storage::fingerprint(&a)?,
        graph_sha256: a.graph_sha256.clone(),
        manifest_sha256: a.source.manifest_sha256.clone(),
        region: a.source.region.clone(),
        release: a.source.map_release.clone(),
        bounds: [46.6, 24.6, 46.8, 24.8],
        fusion: FusionProvenance {
            sha256: "a".repeat(64),
            version: format!("fusion-v1:{}", "b".repeat(64)),
            dataset: "fixture-cdla".into(),
            attribution: "Synthetic fixture".into(),
            license: "CDLA-Permissive-2.0".into(),
        },
        entries: vec![Entry {
            place: p,
            provider_attribution: "Synthetic fixture".into(),
        }],
    };
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("layer.json");
    let sha = overlay::save(&o, &a, &path)?;
    assert!(overlay::load(&path, &"c".repeat(64), &a).is_err());
    let pinned = overlay::load(&path, &sha, &a)?;
    let before = Engine::new(a.clone(), &g)?.pickup(pickup(c(46.671, 24.7)))?;
    let engine = Engine::new_with_overlay(a.clone(), &g, pinned)?;
    let r = engine.search(query("Unique Overlay Hotel"))?;
    assert_eq!(r.overlay_sha256.as_deref(), Some(sha.as_str()));
    assert_eq!(r.hits[0].place.id, "overture:fake-fixture");
    assert_eq!(r.hits[0].source.license, "CDLA-Permissive-2.0");
    assert!(!r.hits[0].address_verified);
    let after = engine.pickup(pickup(c(46.671, 24.7)))?;
    assert_eq!(serde_json::to_value(before)?, serde_json::to_value(after)?);
    let bounded = engine.with_service_bounds([46.6709, 24.70001, 46.6711, 24.7001])?;
    assert!(bounded
        .search(query("Unique Overlay Hotel"))?
        .hits
        .is_empty());
    let reverse = bounded.reverse(ReverseRequest {
        selected_place_id: None,
        coordinate: c(46.671, 24.70005),
        radius_m: 100.,
        limit: 20,
        language: Language::En,
    })?;
    assert!(reverse
        .places
        .iter()
        .all(|p| p.place.id != "overture:fake-fixture"));
    o.entries[0].place.pickup_evidence = true;
    assert!(o.validate(&a).is_err());
    o.entries[0].place.pickup_evidence = false;
    o.entries[0].place.address.building_number = Some("1234".into());
    assert!(o.validate(&a).is_err());
    Ok(())
}

fn access_fixture() -> Result<(
    RoadGraph,
    Artifact,
    spector_geocoding::access::AccessArtifact,
)> {
    let dir = tempfile::tempdir()?;
    let catalog = Catalog::new(dir.path());
    let manifest =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../maps/examples/access/manifest.json");
    catalog.sync(&manifest, true)?;
    let snapshot = catalog.open("saudi-access-synthetic", Some("v1"))?;
    let graph = RoadGraph::new(build_graph(&snapshot, "osm", BuildLimits::default())?)?;
    let a = build(&snapshot, "osm", &graph)?;
    let access =
        spector_geocoding::access::build(&snapshot, &a, &graph, [46.66, 24.69, 46.68, 24.71])?;
    Ok((graph, a, access))
}
#[test]
fn maps06_ground_paths_direction_barriers_and_site_membership() -> Result<()> {
    let (g, a, access) = access_fixture()?;
    assert!(access.edges.iter().any(|e| e.way == 500));
    assert!(access
        .edges
        .iter()
        .all(|e| !matches!(e.way, 501 | 502 | 505)));
    assert!(access
        .edges
        .iter()
        .filter(|e| e.way == 500)
        .all(|e| access.nodes[e.from as usize].osm_id != 2));
    assert!(access
        .edges
        .iter()
        .filter(|e| e.way == 504)
        .all(|e| access.nodes[e.from as usize].osm_id != 51));
    assert!(access.blocked.iter().any(|n| n.osm_id == 45));
    assert!(access.entries.iter().all(|e| e.osm_id != 13));
    let site = access
        .sites
        .iter()
        .find(|s| s.place_id == "way:600")
        .expect("exact building-member entrance");
    assert_eq!(site.entrances, vec![41]);
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("access.json");
    let sha = spector_geocoding::access::save(&access, &a, &g, &path)?;
    assert!(spector_geocoding::access::load(&path, &"0".repeat(64), &a, &g).is_err());
    let idx = spector_geocoding::access::load(&path, &sha, &a, &g)?;
    let eng = Engine::new(a, &g)?.with_access(idx)?;
    let mut q = pickup(c(46.671, 24.70014));
    q.site_id = Some("way:600".into());
    q.radius_m = 100.;
    let r = eng.pickup(q)?;
    assert_eq!(r.site_status, SiteStatus::LinkedEntrances);
    assert_eq!(r.access_sha256.as_deref(), Some(sha.as_str()));
    let first = r.candidates.first().expect("linked candidate");
    assert!(first.linked_site_ids.contains(&"way:600".into()));
    assert_eq!(
        first.entry_kind,
        Some(spector_geocoding::access::EntryKind::MainEntrance)
    );
    assert!(
        matches!(first.walking,WalkingEvidence::MappedPath{distance_m,passenger_gap_m,road_gap_m,..} if distance_m>10. && passenger_gap_m<1. && road_gap_m<1.)
    );
    assert_eq!(first.confidence, PickupConfidence::MappedEvidenceWithPath);
    if let WalkingEvidence::MappedPath {
        geometry,
        distance_m,
        from,
        to,
        ..
    } = &first.walking
    {
        assert_eq!(geometry.first(), Some(from));
        assert_eq!(geometry.last(), Some(to));
        let length: f64 = geometry.windows(2).map(|w| w[0].distance_m(w[1])).sum();
        assert!((length - distance_m).abs() < 0.1);
    }

    assert!(!r.fallback_required);
    assert!(
        !r.stopping_permission_verified && !r.pedestrian_access_verified && !r.curb_side_verified
    );
    // Near a geometrically intersecting path WITHOUT shared OSM-node identity.
    let mut q = pickup(c(46.6716, 24.70004));
    q.radius_m = 35.;
    let r = eng.pickup(q)?;
    assert!(r
        .candidates
        .iter()
        .all(|c| !matches!(c.walking, WalkingEvidence::MappedPath { .. })));
    assert!(r.fallback_required);
    // The reversed foot-only edge cannot be traversed from its downstream end back to road node 1.
    let mut q = pickup(c(46.67, 24.7001));
    q.radius_m = 50.;
    let r = eng.pickup(q)?;
    assert!(r
        .candidates
        .iter()
        .all(|c| !matches!(c.walking, WalkingEvidence::MappedPath { .. })));
    assert!(r.fallback_required);
    // Requesting a made-up place never manufactures an entrance.
    let mut q = pickup(c(46.671, 24.70014));
    q.site_id = Some("way:999999".into());
    let r = eng.pickup(q)?;
    assert_eq!(r.site_status, SiteStatus::NoMappedEntrances);
    assert!(r.fallback_required);
    Ok(())
}
#[test]
fn maps06_rejects_tamper_wrong_release_and_access_outside_coverage() -> Result<()> {
    let (g, a, mut layer) = access_fixture()?;
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("access.json");
    let sha = spector_geocoding::access::save(&layer, &a, &g, &path)?;
    let engine = Engine::new(a.clone(), &g)?
        .with_access(spector_geocoding::access::load(&path, &sha, &a, &g)?)?;
    let mut q = pickup(c(46.685, 24.7));
    q.site_id = Some("way:600".into());
    let r = engine.pickup(q)?;
    assert_eq!(r.site_status, SiteStatus::OutsideAccessCoverage);
    assert!(r.candidates.is_empty() && r.fallback_required);
    layer.gazetteer_sha256 = "f".repeat(64);
    assert!(layer.validate(&a, &g).is_err());
    std::fs::write(path, b"{}")?;
    assert!(
        spector_geocoding::access::load(&dir.path().join("access.json"), &sha, &a, &g).is_err()
    );
    Ok(())
}

// All geometry in these tests comes from an invented, test-only fixture.
// None is installed by the regional pack loader or used as field evidence.
fn test_policy(region_id: &str, bounds: [f64; 4]) -> spector_road_graph::region::RegionPolicy {
    use spector_road_graph::region::{DrivingSide, RegionPolicy};
    let [w, s, e, n] = bounds;
    RegionPolicy {
        schema_version: 1,
        region_id: region_id.into(),
        country_iso: "UZ".into(),
        revision: "synthetic-test-v1".into(),
        timezone: "Asia/Tashkent".into(),
        locales: ["uz-Latn", "uz-Cyrl", "ru", "en", "fr"]
            .map(str::to_owned)
            .to_vec(),
        driving_side: DrivingSide::Right,
        access_model: "osm-taxi-conservative-v1".into(),
        graph_bounds: bounds,
        coverage: vec![vec![vec![c(w, s), c(e, s), c(e, n), c(w, n), c(w, s)]]],
        speed_priors_kmh: [90, 70, 55, 45, 35, 30, 25, 10, 15, 30],
        policy_sources: vec!["synthetic tests only".into()],
    }
}

#[test]
fn translated_regional_search_reverse_pickup_and_language_isolation() -> Result<()> {
    use spector_road_graph::region::{INTERNATIONAL_PROFILE, INTERNATIONAL_SCHEMA};
    let (legacy, mut gaz) = fixture()?;
    let bytes = serde_json::to_string(&gaz)?;
    assert!(!bytes.contains("region_policy") && !bytes.contains("names_by_locale"));
    assert_eq!(
        storage::fingerprint(&gaz)?,
        storage::fingerprint(&serde_json::from_str(&bytes)?)?
    );
    let mut a = legacy.artifact().clone();
    a.source.region = "uz-synthetic-test-only".into();
    a.schema_version = INTERNATIONAL_SCHEMA;
    a.profile = INTERNATIONAL_PROFILE.into();
    a.region_policy = Some(test_policy(&a.source.region, [69., 41., 70., 42.]));
    let shift = |point: Coordinate| c(point.lon + 22.58, point.lat + 16.6);
    for n in &mut a.nodes {
        n.coordinate = shift(n.coordinate);
    }
    for e in &mut a.edges {
        e.length_m = a.nodes[e.from as usize]
            .coordinate
            .distance_m(a.nodes[e.to as usize].coordinate);
    }
    gaz.schema_version = 2;
    gaz.profile = REGIONAL_PROFILE.into();
    gaz.source = a.source.clone();
    gaz.region_policy = a.region_policy.clone();
    gaz.graph_sha256 = spector_road_graph::storage::fingerprint(&a)?;
    for p in &mut gaz.places {
        p.coordinate = shift(p.coordinate);
    }
    let point = {
        let hotel = gaz.places.iter_mut().find(|p| p.id == "node:10").unwrap();
        let tags = serde_json::json!({
            "name:uz":"Koʻcha Mehmonxonasi",
            "name:uz-Cyrl":"Кўча меҳмонхонаси",
            "name:ru":"Гостиница Тестовая",
            "name:fr":"Hôtel de test",
            "name:zz":"Out of scope"
        });
        hotel.address.building_number = Some("12A".into());
        hotel.address.postcode = Some("010123".into());
        hotel.names_by_locale = spector_geocoding::localized_labels(
            tags.as_object().unwrap(),
            &gaz.region_policy.as_ref().unwrap().locales,
        );
        assert!(!hotel.names_by_locale.contains_key("zz"));
        hotel.coordinate
    };
    let graph = RoadGraph::new(a)?;
    assert!(Engine::new(gaz.clone(), &legacy).is_err());
    let mut tampered = gaz.clone();
    tampered.region_policy.as_mut().unwrap().revision = "unrelated".into();
    assert!(Engine::new(tampered, &graph).is_err());
    let mut invalid = gaz.clone();
    invalid.places[0]
        .names_by_locale
        .insert("zz".into(), "Unsupported".into());
    assert!(storage::validate(&invalid).is_err());
    let mut invalid = gaz.clone();
    invalid.places[0].coordinate = c(46.671, 24.7);
    assert!(storage::validate(&invalid).is_err());
    let mut invalid = gaz.clone();
    invalid.region_policy = None;
    assert!(storage::validate(&invalid).is_err());
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("regional.json");
    let sha = storage::save(&gaz, &file)?;
    let gaz = storage::load(&file)?;
    assert_eq!(sha, storage::fingerprint(&gaz)?);
    let engine = Engine::new(gaz, &graph)?;
    let mut exact = query("");
    exact.structured_address = Some(AddressFilter {
        building_number: Some("12a".into()),
        postcode: Some("010123".into()),
        ..Default::default()
    });
    assert_eq!(engine.search(exact.clone())?.hits[0].place.id, "node:10");
    for bad in ["12-", "12AA", "A12", "/12a"] {
        exact.structured_address.as_mut().unwrap().building_number = Some(bad.into());
        assert!(engine.search(exact.clone()).is_err());
    }
    exact.structured_address.as_mut().unwrap().building_number = Some("12A".into());
    exact.structured_address.as_mut().unwrap().postcode = Some("10123".into());
    assert!(engine.search(exact).is_err());
    for (lang, term, label) in [
        ("ru", "гостиница тестовая", "Гостиница Тестовая"),
        ("uz-Latn", "Ko'cha Mehmonxonasi", "Koʻcha Mehmonxonasi"),
        ("uz-Cyrl", "Кўча меҳмонхонаси", "Кўча меҳмонхонаси"),
        ("fr", "hotel de test", "Hôtel de test"),
    ] {
        let mut q = query(term);
        q.language = serde_json::from_value(serde_json::json!(lang))?;
        q.near = Some(point);
        q.radius_m = Some(50.);
        let reverse = engine.reverse(ReverseRequest {
            selected_place_id: None,
            coordinate: point,
            radius_m: 50.,
            limit: 10,
            language: q.language.clone(),
        })?;
        assert!(reverse
            .places
            .iter()
            .any(|hit| hit.label == label && hit.place.id == "node:10"));
        let result = engine.search(q)?;
        assert_eq!(result.search_version, "regional-search-v2");
        assert_eq!(result.hits[0].place.id, "node:10");
        assert_eq!(result.hits[0].label, label);
    }
    let auto: SearchRequest =
        serde_json::from_value(serde_json::json!({"query":"Гостиница Тестовая"}))?;
    assert_eq!(engine.search(auto)?.hits[0].label, "Koʻcha Mehmonxonasi");
    let mut q = query("ABCD1234");
    assert_eq!(engine.search(q.clone())?.status, SearchStatus::Ok);
    q.language = Language::Regional("zz".into());
    assert!(engine.search(q).is_err());
    let pickup_result = engine.pickup(pickup(point))?;
    assert_eq!(pickup_result.pickup_version, "regional-pickup-v2");
    assert!(!pickup_result.stopping_permission_verified);
    let foreign = c(46.671, 24.7);
    assert!(engine.pickup(pickup(foreign)).is_err());
    let mut outside = query("Test");
    outside.near = Some(foreign);
    assert!(engine.search(outside).is_err());
    assert!(engine
        .reverse(ReverseRequest {
            selected_place_id: None,
            coordinate: foreign,
            radius_m: 50.,
            limit: 10,
            language: Language::Ru
        })
        .is_err());
    Ok(())
}

#[test]
fn regional_access_and_service_polygon_exclusions() -> Result<()> {
    use spector_geocoding::access;
    let dir = tempfile::tempdir()?;
    let catalog = Catalog::new(dir.path());
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../maps/examples/geocoding/manifest.json");
    catalog.sync(&manifest, true)?;
    let snapshot = catalog.open("saudi-geocoding-synthetic", Some("v1"))?;
    let bounds = [46.65, 24.68, 46.69, 24.72];
    let mut motorcar = test_policy(&snapshot.meta.manifest.region, bounds);
    motorcar.access_model = "osm-motorcar-conservative-v1".into();
    let private_graph = RoadGraph::new(spector_road_graph::build_regional(
        &snapshot,
        "osm",
        BuildLimits::default(),
        motorcar,
    )?)?;
    let private_gaz = build(&snapshot, "osm", &private_graph)?;
    assert_eq!(private_gaz.stats.mapped_pickup_evidence, 0);
    assert!(access::build(&snapshot, &private_gaz, &private_graph, bounds).is_err());
    let private_engine = Engine::new(private_gaz, &private_graph)?;
    assert!(private_engine.pickup(pickup(c(46.671, 24.7))).is_err());
    assert!(!private_engine
        .search(query("Synthetic Ajyad Hotel"))?
        .hits
        .is_empty());
    let mut policy = test_policy(&snapshot.meta.manifest.region, bounds);
    policy.coverage[0].push(vec![
        c(46.6709, 24.6999),
        c(46.6711, 24.6999),
        c(46.6711, 24.7001),
        c(46.6709, 24.7001),
        c(46.6709, 24.6999),
    ]);
    let graph = RoadGraph::new(spector_road_graph::build_regional(
        &snapshot,
        "osm",
        BuildLimits::default(),
        policy,
    )?)?;
    let gaz = build(&snapshot, "osm", &graph)?;
    assert_eq!(gaz.schema_version, 2);
    assert!(gaz.stats.outside_envelope > 0);
    assert!(!gaz.places.iter().any(|p| p.id == "node:10"));
    let data = access::build(&snapshot, &gaz, &graph, bounds)?;
    assert_eq!(data.profile, "regional-pickup-access-v2");
    assert!(data.nodes.iter().all(|n| graph.contains(n.coordinate)));
    assert!(access::build(&snapshot, &gaz, &graph, [69., 41., 70., 42.]).is_err());
    let path = dir.path().join("regional-access.json");
    let sha = access::save(&data, &gaz, &graph, &path)?;
    let index = access::load(&path, &sha, &gaz, &graph)?;
    let engine = Engine::new(gaz, &graph)?.with_access(index)?;
    assert!(engine.pickup(pickup(c(46.671, 24.7))).is_err());
    Ok(())
}

#[test]
fn service_bounds_filter_roads_evidence_and_request_origins() -> Result<()> {
    let (graph, gaz) = fixture()?;
    let coords = c(46.671, 24.70005);
    let edge = c(46.671, 24.7);
    let sha = storage::fingerprint(&gaz)?;
    let graph = std::sync::Arc::new(graph);
    for bad in [
        [46., 24., 46., 25.],
        [f64::NAN, 24., 47., 25.],
        [69., 41., 70., 42.],
    ] {
        assert!(Engine::from_shared(gaz.clone(), graph.clone())?
            .with_service_bounds(bad)
            .is_err());
    }
    let engine = Engine::from_shared(gaz, graph)?;
    let reverse = |coordinate| ReverseRequest {
        selected_place_id: None,
        coordinate,
        radius_m: 100.,
        limit: 20,
        language: Language::En,
    };
    assert!(engine.reverse(reverse(coords))?.nearby_road.is_some());
    assert!(!engine.pickup(pickup(coords))?.candidates.is_empty());
    let engine = engine.with_service_bounds([46.6709, 24.70001, 46.6711, 24.7001])?;
    assert_eq!(sha, storage::fingerprint(engine.artifact())?);
    assert!(engine.reverse(reverse(edge)).is_err());
    assert!(engine.pickup(pickup(edge)).is_err());
    let mut driver = pickup(coords);
    driver.driver_origin = Some(edge);
    assert!(engine.pickup(driver).is_err());
    let mut q = query("Palm Taxi Stand");
    q.near = Some(edge);
    assert!(engine.search(q).is_err());
    let r = engine.reverse(reverse(coords))?;
    assert!(r.nearby_road.is_none());
    assert_eq!(r.places.len(), 1);
    assert_eq!(r.places[0].place.id, "node:10");
    assert!(engine.pickup(pickup(coords))?.candidates.is_empty());
    let engine = engine.with_service_bounds([46.6709, 24.6999, 46.6711, 24.7001])?;
    let picks = engine.pickup(pickup(coords))?;
    assert!(!picks.candidates.is_empty());
    assert!(picks
        .candidates
        .iter()
        .all(|p| p.mapped_point.is_none() && p.road.coordinate.lon <= 46.6711));
    Ok(())
}

fn pin_at(coordinate: Coordinate) -> spector_geocoding::endpoint::EndpointRequest {
    use spector_geocoding::endpoint::{EndpointRequest, EndpointRole};
    EndpointRequest {
        role: EndpointRole::Pickup,
        coordinate,
        site_id: None,
        radius_m: 12.,
        limit: 1,
        horizontal_accuracy_m: None,
        approach_origin: None,
    }
}

#[test]
fn compare_first_projection_on_both_sides_of_a_two_way_street() -> Result<()> {
    use spector_geocoding::endpoint::EndpointRole;
    let (g, a) = fixture()?;
    let e = Engine::new(a, &g)?;
    // Synthetic Palm Street is east-west and traffic keeps right.
    // Use the actual direction of the chosen road edge as the oracle.
    let east = |id| {
        let edge = g.edge(id).unwrap();
        g.artifact().nodes[edge.from as usize].coordinate.lon
            < g.artifact().nodes[edge.to as usize].coordinate.lon
    };
    let (mut baseline, mut directed, mut count) = (0, 0, 0);
    for sign in [-1., 1.] {
        let mut stable = None;
        for i in 0..21 {
            for lateral in [0.00005, 0.00006, 0.00007, 0.00008, 0.00009] {
                let point = c(46.67025 + f64::from(i) * 0.00002, 24.7 + sign * lateral);
                let mut old = pickup(point);
                old.limit = 1;
                old.radius_m = 12.;
                let old = e.pickup(old)?;
                let expected = sign < 0.;
                baseline += usize::from(east(old.candidates[0].road.edge_id) == expected);
                for role in [EndpointRole::Pickup, EndpointRole::Dropoff] {
                    let mut q = pin_at(point);
                    q.role = role;
                    let r = e.resolve_endpoint(q)?;
                    let first = &r.candidates()[0].candidate;
                    assert_eq!(first.road.osm_way, 100);
                    assert_eq!(first.geometric_side, GeometricSide::Right);
                    assert!(r.fallback_required()); // no mapped entrance or walking evidence here
                    assert_eq!(
                        first.road.edge_id,
                        *stable.get_or_insert(first.road.edge_id)
                    );
                    assert_eq!(east(first.road.edge_id), expected);
                    if role == EndpointRole::Pickup {
                        directed += usize::from(east(first.road.edge_id) == expected);
                        count += 1;
                    }
                }
            }
        }
    }
    eprintln!("synthetic two-way street, expected first-edge orientation: legacy={baseline}/{count}, directed={directed}/{count}");
    assert_eq!(count, 210);
    assert_eq!(directed, count);
    Ok(())
}

#[test]
fn a_far_stand_across_the_street_does_not_replace_a_precise_pin() -> Result<()> {
    let (g, a) = fixture()?;
    let e = Engine::new(a, &g)?;
    let pin = c(46.67195, 24.69993);
    let mut q = pin_at(pin);
    q.radius_m = 100.;
    q.limit = 12;
    let r = e.resolve_endpoint(q)?;
    let first = &r.candidates()[0].candidate;
    assert_eq!(first.geometric_side, GeometricSide::Right);
    assert!(first.passenger_offset_m < 8.);
    assert!(first.source_place_id.is_none());
    assert!(r
        .candidates()
        .iter()
        .filter(|i| i.candidate.source_place_id.as_deref() == Some("node:11"))
        .all(|i| i.candidate.geometric_side == GeometricSide::Undetermined));
    Ok(())
}

#[test]
fn a_mapped_walk_to_a_node_beats_an_unconnected_rank_but_requires_confirmation() -> Result<()> {
    let (g, a, d) = access_fixture()?;
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("access.json");
    let sha = spector_geocoding::access::save(&d, &a, &g, &path)?;
    let index = spector_geocoding::access::load(&path, &sha, &a, &g)?;
    let e = Engine::new(a, &g)?.with_access(index)?;
    let mut q = pin_at(c(46.671, 24.70014));
    q.radius_m = 50.;
    let r = e.resolve_endpoint(q)?;
    let best = &r.candidates()[0].candidate;
    assert_eq!(best.source_place_id.as_deref(), Some("node:41"));
    assert_eq!(best.confidence, PickupConfidence::MappedEvidenceWithPath);
    assert_eq!(best.geometric_side, GeometricSide::Undetermined);
    assert!(r.fallback_required());
    Ok(())
}

#[test]
fn approach_never_confuses_feasible_arrival_with_the_preferred_side() -> Result<()> {
    use spector_geocoding::endpoint::FallbackReason;
    let (g, a) = fixture()?;
    let e = Engine::new(a, &g)?;
    for (driver, lat, opposite) in [
        (46.6701, 24.69993, false),
        (46.6709, 24.70007, false),
        (46.6701, 24.70007, true),
    ] {
        let mut q = pin_at(c(46.6705, lat));
        q.approach_origin = Some(c(driver, 24.7));
        let r = e.resolve_endpoint(q)?;
        let best = &r.candidates()[0].candidate;
        assert!(!r.approach_origin_ambiguous);
        assert!(
            matches!(best.approach,Approach::MatchedRoad{arrival_edge_id,..} if arrival_edge_id==best.road.edge_id)
        );
        assert_eq!(best.geometric_side == GeometricSide::Left, opposite);
        assert_eq!(
            r.fallback_reasons().contains(&FallbackReason::OppositeSide),
            opposite
        );
    }
    Ok(())
}

#[test]
fn card_is_opt_in_exact_localized_and_scoped_to_region() -> Result<()> {
    use spector_geocoding::card::Selection;
    let dir = tempfile::tempdir()?;
    let catalog = Catalog::new(dir.path());
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../maps/examples/geocoding/manifest.json");
    catalog.sync(&manifest, true)?;
    let snapshot = catalog.open("saudi-geocoding-synthetic", Some("v1"))?;
    let bounds = [46.65, 24.68, 46.69, 24.72];
    let graph = RoadGraph::new(spector_road_graph::build_regional(
        &snapshot,
        "osm",
        BuildLimits::default(),
        test_policy(&snapshot.meta.manifest.region, bounds),
    )?)?;
    let mut gaz = build(&snapshot, "osm", &graph)?;
    let hotel = gaz.places.iter_mut().find(|p| p.id == "node:10").unwrap();
    hotel
        .names_by_locale
        .insert("ru".into(), "Тестовая гостиница".into());
    let point = hotel.coordinate;
    let engine = Engine::new(gaz, &graph)?;
    let mut req: ReverseRequest = serde_json::from_value(serde_json::json!({
        "coordinate":point,"radius_m":100,"limit":1,"language":"ru"
    }))?;
    let old = serde_json::to_value(engine.reverse(req.clone())?)?;
    assert!(old.get("selection").is_none());
    req.selected_place_id = Some("node:10".into());
    let answer = engine.reverse(req.clone())?;
    let Some(Selection::Found(found)) = answer.selection else {
        panic!("selected hotel missing")
    };
    assert_eq!(found.label, "Тестовая гостиница");
    assert_eq!(found.id, "node:10");
    assert_eq!(found.source.dataset, "osm");
    assert!(found.anchor_distance_m < 0.001);
    assert!(!found.stopping_permission_verified && !found.pedestrian_access_verified);
    assert!(!found.address_verified && found.address.unit.is_none());
    assert!(found.mapped_entrances.is_empty());
    for missing in ["way:9999999", "overture:absent"] {
        req.selected_place_id = Some(missing.into());
        let response = engine.reverse(req.clone())?;
        assert!(matches!(response.selection, Some(Selection::NotFound)));
        assert_eq!(response.places[0].place.id, "node:10");
    }
    req.selected_place_id = Some("node:10\n".into());
    assert!(engine.reverse(req.clone()).is_err());
    req.selected_place_id = Some("node:10".into());
    req.coordinate = c(point.lon + 0.0005, point.lat);
    req.radius_m = 2.;
    assert!(matches!(
        engine.reverse(req.clone())?.selection,
        Some(Selection::NotFound)
    ));
    req.radius_m = 100.;
    let restricted = engine.with_service_bounds([point.lon + 0.0001, 24.69, 46.68, 24.71])?;
    assert!(matches!(
        restricted.reverse(req.clone())?.selection,
        Some(Selection::NotFound)
    ));
    let (legacy_graph, legacy_gaz) = fixture()?;
    req.language = Language::En;
    assert!(Engine::new(legacy_gaz, &legacy_graph)?
        .reverse(req)
        .is_err());
    Ok(())
}
