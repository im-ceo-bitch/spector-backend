//! TEST ONLY. Translated synthetic OSM fixture exercises non-Saudi coordinates.
//! This must never be imported into a user map or distributed as a real regional data pack.
use anyhow::Result;
use sha2::{Digest, Sha256};
use spector_map_data::Catalog;
use spector_road_graph::{
    build, build_regional,
    model::{Artifact, BuildLimits, Coordinate, GRAPH_SCHEMA, PROFILE},
    region::{
        DrivingSide, RegionContext, RegionPolicy, INTERNATIONAL_PROFILE, INTERNATIONAL_SCHEMA,
    },
    storage, RoadGraph,
};
use spector_route_matrix::{
    region::{GraphEntry, Operation, Registry, ReleasePin, Request, V2_SCHEMA},
    MatrixEngine, MatrixRequest, TargetCell,
};
use spector_routing::{
    model::{RouteOptions, RouteRequest},
    Router,
};
use std::path::{Path, PathBuf};

fn c(lon: f64, lat: f64) -> Coordinate {
    Coordinate { lon, lat }
}
fn rect(w: f64, s: f64, e: f64, n: f64) -> Vec<Coordinate> {
    vec![c(w, s), c(e, s), c(e, n), c(w, n), c(w, s)]
}
fn policy(region: &str, b: [f64; 4]) -> RegionPolicy {
    RegionPolicy {
        schema_version: 1,
        region_id: region.into(),
        country_iso: "UZ".into(),
        revision: "test-only-v1".into(),
        timezone: "Asia/Tashkent".into(),
        locales: vec!["uz-Latn".into(), "uz-Cyrl".into(), "ru".into(), "en".into()],
        driving_side: DrivingSide::Right,
        access_model: "osm-taxi-conservative-v1".into(),
        graph_bounds: b,
        coverage: vec![vec![rect(b[0], b[1], b[2], b[3])]],
        speed_priors_kmh: [90, 70, 55, 45, 35, 30, 25, 10, 15, 30],
        policy_sources: vec!["synthetic fixture only; not an authority".into()],
    }
}
fn source() -> Result<(tempfile::TempDir, Catalog, Artifact)> {
    let dir = tempfile::tempdir()?;
    let cat = Catalog::new(dir.path().join("maps"));
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../maps/examples/road-graph/manifest.json");
    cat.sync(&manifest, true)?;
    let a = build(
        &cat.open("saudi-synthetic", Some("v1"))?,
        "osm",
        BuildLimits::default(),
    )?;
    Ok((dir, cat, a))
}
fn translated(mut a: Artifact) -> Artifact {
    a.schema_version = INTERNATIONAL_SCHEMA;
    a.profile = INTERNATIONAL_PROFILE.into();
    a.source.region = "uz-synthetic-test-only".into();
    a.source.map_release = "v2-test".into();
    a.region_policy = Some(policy(&a.source.region, [69., 41., 70., 42.]));
    for n in &mut a.nodes {
        n.coordinate.lon += 22.58;
        n.coordinate.lat += 16.60;
    }
    for e in &mut a.edges {
        e.length_m = a.nodes[e.from as usize]
            .coordinate
            .distance_m(a.nodes[e.to as usize].coordinate);
    }
    a
}
fn points(g: &RoadGraph) -> (Coordinate, Coordinate) {
    let a = g.artifact();
    let e = &a.edges[0];
    (
        a.nodes[e.from as usize].coordinate,
        a.nodes[e.to as usize].coordinate,
    )
}
#[test]
fn legacy_serialization_and_builder_preserved() -> Result<()> {
    let (_d, cat, legacy) = source()?;
    assert_eq!(legacy.schema_version, GRAPH_SCHEMA);
    assert_eq!(legacy.profile, PROFILE);
    let json = serde_json::to_string(&legacy)?;
    assert!(!json.contains("region_policy"));
    let old_decoded: Artifact = serde_json::from_str(&json)?;
    assert_eq!(
        storage::fingerprint(&legacy)?,
        storage::fingerprint(&old_decoded)?
    );
    let snapshot = cat.open("saudi-synthetic", Some("v1"))?;
    let p = policy("saudi-synthetic", [45., 24., 48., 26.]);
    let a = build_regional(&snapshot, "osm", BuildLimits::default(), p)?;
    assert_eq!(a.schema_version, INTERNATIONAL_SCHEMA);
    assert_eq!(a.nodes, legacy.nodes);
    assert_eq!(a.edges, legacy.edges);
    assert_eq!(a.forbidden_turns, legacy.forbidden_turns);
    assert_eq!(a.path_restrictions, legacy.path_restrictions);
    assert_ne!(storage::fingerprint(&legacy)?, storage::fingerprint(&a)?);
    assert!(build_regional(
        &snapshot,
        "osm",
        BuildLimits::default(),
        policy("wrong", [45., 24., 48., 26.])
    )
    .is_err());
    Ok(())
}
#[test]
fn dual_region_route_matrix_and_rejection() -> Result<()> {
    let (_d, _, a) = source()?;
    let legacy = RoadGraph::new(a.clone())?;
    let regional = RoadGraph::new(translated(a))?;
    let (sa, _) = points(&legacy);
    let (origin, destination) = points(&regional);
    assert!(!legacy.contains(origin));
    assert!(!regional.contains(sa));
    assert!(!regional.contains(c(f64::NAN, 41.3)));
    assert!(!regional.snap(origin, 20., 8)?.is_empty());
    assert!(regional.snap(sa, 20., 8).is_err());
    let req = RouteRequest {
        origin,
        destination,
        options: RouteOptions::default(),
    };
    let router = Router::new(&regional)?;
    let route = router.route(req)?;
    assert_eq!(route.cost_model, "regional-taxi-static-v2");
    let matrix = MatrixEngine::new(&regional)?.matrix(MatrixRequest {
        origins: vec![origin],
        destinations: vec![destination],
        options: RouteOptions::default(),
    })?;
    assert!(matches!(&matrix.rows[0][0], TargetCell::Reachable { .. }));
    assert_eq!(matrix.cost_model, route.cost_model);
    assert!(Router::new(&legacy)?.route(req).is_err());
    Ok(())
}
#[test]
fn coverage_holes_invalid_geometry_and_graph_policy() -> Result<()> {
    let mut p = policy("test-only", [69., 41., 70., 42.]);
    p.coverage[0].push(rect(69.2, 41.2, 69.4, 41.4));
    let ctx = RegionContext::new(Some(p.clone()))?;
    assert!(ctx.graph_contains(c(69.3, 41.3)));
    assert!(!ctx.contains(c(69.3, 41.3)));
    assert!(ctx.contains(c(69.1, 41.1)));
    assert!(!ctx.contains(c(181., 41.)));
    p.graph_bounds = [-179., 41., 179., 42.];
    assert!(RegionContext::new(Some(p)).is_err());
    let (_d, _, a) = source()?;
    let mut b = translated(a);
    b.source.region = "wrong".into();
    assert!(RoadGraph::new(b).is_err());
    Ok(())
}
fn entry(a: &Artifact, file: &str) -> Result<GraphEntry> {
    Ok(GraphEntry {
        pin: ReleasePin {
            schema_version: V2_SCHEMA,
            region_id: a.source.region.clone(),
            map_release: a.source.map_release.clone(),
            graph_sha256: storage::fingerprint(a)?,
            graph_profile: a.profile.clone(),
        },
        graph_file: PathBuf::from(file),
    })
}
#[test]
fn registry_pin_switch_reopen_and_tamper() -> Result<()> {
    let (dir, _, a) = source()?;
    let b = translated(a.clone());
    let root: &Path = dir.path();
    storage::save(&a, &root.join("sa.json.zst"))?;
    storage::save(&b, &root.join("uz.json.zst"))?;
    let x = entry(&a, "sa.json.zst")?;
    let y = entry(&b, "uz.json.zst")?;
    let registry = Registry {
        schema_version: V2_SCHEMA,
        entries: vec![x.clone(), y.clone()],
    };
    let data = serde_json::to_vec(&registry)?;
    let file = root.join("registry.json");
    std::fs::write(&file, &data)?;
    let hash = format!("{:x}", Sha256::digest(&data));
    let registry = Registry::open(&file, &hash)?;
    assert!(Registry::open(&file, &"0".repeat(64)).is_err());
    {
        let active = registry.load(root, &x.pin.region_id, &x.pin.map_release)?;
        assert_eq!(
            active.execute(Request {
                pin: x.pin.clone(),
                operation: Operation::Inspect
            })?["status"],
            "OK"
        );
        assert_eq!(
            active.execute(Request {
                pin: y.pin.clone(),
                operation: Operation::Inspect
            })?["status"],
            "REGION_INACTIVE"
        );
    }
    {
        let active = registry.load(root, &y.pin.region_id, &y.pin.map_release)?;
        let mut bad = y.pin.clone();
        bad.graph_sha256 = "0".repeat(64);
        assert_eq!(
            active.execute(Request {
                pin: bad,
                operation: Operation::Inspect
            })?["status"],
            "VERSION_MISMATCH"
        );
    }
    // Roll back by opening the previous immutable release after dropping the active handle.
    let restored = registry.load(root, &x.pin.region_id, &x.pin.map_release)?;
    assert_eq!(restored.pin(), &x.pin);
    drop(restored);
    let mut invalid = Registry {
        schema_version: V2_SCHEMA,
        entries: vec![x.clone()],
    };
    invalid.entries[0].graph_file = PathBuf::from("../escape");
    assert!(invalid.validate().is_err());
    invalid.entries[0].graph_file = y.graph_file;
    assert!(invalid
        .load(root, &x.pin.region_id, &x.pin.map_release)
        .is_err());
    Ok(())
}
#[test]
fn access_profiles_and_conditional_quarantine() -> Result<()> {
    let (_d, cat, taxi) = source()?;
    let snapshot = cat.open("saudi-synthetic", Some("v1"))?;
    let mut p = policy("saudi-synthetic", [45., 24., 48., 26.]);
    p.country_iso = "SA".into();
    p.timezone = "Asia/Riyadh".into();
    p.locales = vec!["ar".into(), "en".into()];
    p.access_model = "osm-motorcar-conservative-v1".into();
    let mut car = build_regional(&snapshot, "osm", BuildLimits::default(), p)?;
    assert!(taxi.edges.iter().any(|e| e.osm_way == 104));
    assert!(!car.edges.iter().any(|e| matches!(e.osm_way, 104 | 106)));
    assert!(car.forbidden_turns.len() > taxi.forbidden_turns.len());
    assert!(car.stats.excluded_conditional > 0 && car.stats.quarantined_restrictions > 0);
    let g = RoadGraph::new(car.clone())?;
    assert_eq!(
        Router::new(&g)?.static_cost_model(),
        "regional-motorcar-static-v2"
    );
    car.profile = INTERNATIONAL_PROFILE.into();
    assert!(RoadGraph::new(car).is_err());
    Ok(())
}
#[test]
fn clocks_locales_coverage_and_halo() -> Result<()> {
    let mut p = policy("uz-test", [69., 41., 70., 42.]);
    p.coverage = vec![vec![rect(69.1, 41.1, 69.8, 41.8)]];
    let ctx = RegionContext::new(Some(p.clone()))?;
    assert!(ctx.contains(c(69.1, 41.1)));
    assert!(ctx.graph_contains(c(69.05, 41.2)) && !ctx.contains(c(69.05, 41.2)));
    assert!(!ctx.contains(c(69., f64::INFINITY)));
    assert!(ctx.contains(c(69.24, 41.3)));
    for bad in ["UZ-Latn", "ru", "uz--Latn", "12", "_"] {
        let mut q = p.clone();
        q.locales.push(bad.into());
        assert!(RegionContext::new(Some(q)).is_err());
    }
    for bad in ["Asia/FakeCity", "..", "Asia/../Tashkent"] {
        let mut q = p.clone();
        q.timezone = bad.into();
        assert!(RegionContext::new(Some(q)).is_err());
    }
    p.graph_bounds[3] = 86.;
    assert!(RegionContext::new(Some(p)).is_err());
    Ok(())
}

#[test]
fn bounded_endpoint_cannot_snap_to_a_halo_road() -> Result<()> {
    let (_d, _, a) = source()?;
    let g = RoadGraph::new(a.clone())?;
    let point = c(46.669999, 24.7);
    assert!(!g.snap(point, 10., 8)?.is_empty());
    let scoped = RoadGraph::new(a)?.with_snap_bounds([46.65, 24.68, 46.6699995, 24.71])?;
    assert!(scoped.snap(point, 10., 8)?.is_empty());
    assert!(scoped.snap(c(46.67, 24.7), 10., 8).is_err());
    assert_eq!(scoped.fingerprint(), g.fingerprint());
    Ok(())
}

#[test]
fn directed_fleet_is_pinned_to_the_regional_graph() -> Result<()> {
    use spector_routing::{
        fleet::{FleetCell, FleetDriver, FleetOrder},
        model::DirectedPoint,
        RouteError,
    };
    let (_dir, _catalog, a) = source()?;
    let legacy = RoadGraph::new(a.clone())?;
    let regional = RoadGraph::new(translated(a))?;
    for (graph, other) in [(&legacy, &regional), (&regional, &legacy)] {
        let r = Router::new(graph)?;
        let (start, end) = points(graph);
        let on_road = |fraction: f64| DirectedPoint {
            edge_id: 0,
            coordinate: c(
                start.lon + (end.lon - start.lon) * fraction,
                start.lat + (end.lat - start.lat) * fraction,
            ),
        };
        let vehicles = [FleetDriver {
            point: on_road(0.1),
            preceding_edges: &[],
        }];
        let order = FleetOrder {
            pickup: on_road(0.3),
            dropoff: on_road(0.9),
            drivers: &vehicles,
            policy: Default::default(),
        };
        let run = |hash: &str| r.fleet_matrix(hash, &[order], Default::default(), None);
        let m = run(graph.fingerprint())?;
        assert!(
            matches!(m.rows[0].cells[0],FleetCell::Reachable{approach,trip,..} if trip.distance_m > approach.distance_m)
        );
        assert!(matches!(
            run(other.fingerprint()),
            Err(RouteError::InvalidRequest(_))
        ));
    }
    Ok(())
}
