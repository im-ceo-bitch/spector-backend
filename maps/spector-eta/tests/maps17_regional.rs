//! Test-only translated OSM fixture. Never included in a user map, GPS log or real data release.
use anyhow::Result;
use spector_core::TenantId;
use spector_eta::{
    EstimateBasis, EtaEngine, EtaError, PickupBatchRequest, RideEtaRequest, RouteEtaRequest,
};
use spector_map_data::Catalog;
use spector_road_graph::{
    build,
    model::{BuildLimits, Coordinate},
    region::{
        DrivingSide, RegionContext, RegionPolicy, INTERNATIONAL_PROFILE, INTERNATIONAL_SCHEMA,
    },
    storage, RoadGraph,
};
use spector_telemetry::{
    classify, rank_nearby_in, Batch, Fix, Location, NearbyQuery, Record, RoadLookup,
};
use spector_traffic::{SnapshotSlice, SnapshotStatus, TrafficGraph, TTL_MS};
use std::{path::PathBuf, sync::Arc};
use uuid::Uuid;

const NOW: i64 = 1_800_000_000_000;
fn c(lon: f64, lat: f64) -> Coordinate {
    Coordinate { lon, lat }
}
fn rect([w, s, e, n]: [f64; 4]) -> Vec<Coordinate> {
    vec![c(w, s), c(e, s), c(e, n), c(w, n), c(w, s)]
}
fn policy(bounds: [f64; 4]) -> RegionPolicy {
    RegionPolicy {
        schema_version: 1,
        region_id: "uz-telemetry-synthetic".into(),
        country_iso: "UZ".into(),
        revision: "test-v1".into(),
        timezone: "Asia/Tashkent".into(),
        locales: vec!["uz-Latn".into(), "uz-Cyrl".into(), "ru".into(), "en".into()],
        driving_side: DrivingSide::Right,
        access_model: "osm-taxi-conservative-v1".into(),
        graph_bounds: bounds,
        coverage: vec![vec![rect(bounds)]],
        speed_priors_kmh: [90, 70, 55, 45, 35, 30, 25, 10, 15, 30],
        policy_sources: vec!["synthetic fixture only".into()],
    }
}
fn graph() -> Result<Arc<RoadGraph>> {
    let dir = tempfile::tempdir()?;
    let catalog = Catalog::new(dir.path());
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../maps/examples/road-graph/manifest.json");
    catalog.sync(&fixture, true)?;
    let mut a = build(
        &catalog.open("saudi-synthetic", Some("v1"))?,
        "osm",
        BuildLimits::default(),
    )?;
    let mut p = policy([69., 41., 70., 42.]);
    p.coverage[0].push(rect([69.4, 41.4, 69.5, 41.5]));
    a.schema_version = INTERNATIONAL_SCHEMA;
    a.profile = INTERNATIONAL_PROFILE.into();
    a.source.region = p.region_id.clone();
    a.region_policy = Some(p);
    for node in &mut a.nodes {
        node.coordinate.lon += 22.58;
        node.coordinate.lat += 16.60;
    }
    for e in &mut a.edges {
        e.length_m = a.nodes[e.from as usize]
            .coordinate
            .distance_m(a.nodes[e.to as usize].coordinate);
    }
    Ok(Arc::new(RoadGraph::new(a)?))
}
fn record(vehicle_id: Uuid, time: i64, coordinate: Coordinate) -> Record {
    classify(
        vehicle_id,
        Fix {
            sample_id: Uuid::new_v4(),
            recorded_at_ms: time,
            coordinate,
            accuracy_m: 3.,
            speed_mps: None,
            heading_deg: None,
        },
        time + 100,
        None,
    )
}
fn query(point: Coordinate) -> NearbyQuery {
    NearbyQuery {
        lon: point.lon,
        lat: point.lat,
        radius_m: 1000.,
        max_age_seconds: 30,
        limit: 10,
    }
}
#[test]
fn regional_batch_lookup_and_nearby_exclude_foreign_fixes() -> Result<()> {
    let graph = graph()?;
    let region = graph.region();
    let vehicle = Uuid::new_v4();
    let point = c(69.2502, 41.30);
    let a = record(vehicle, NOW - 1000, point);
    let batch = Batch {
        vehicle_id: vehicle,
        fixes: vec![a.fix.clone()],
    };
    assert!(batch.validate().is_err());
    batch.validate_in(region)?;
    let candidates = RoadLookup::new(&graph)?.candidates(&a)?;
    assert!(!candidates.candidates.is_empty());
    assert_eq!(
        candidates.graph_sha256,
        storage::fingerprint(graph.artifact())?
    );
    let q = query(point);
    assert!(q.validate().is_err());
    q.validate_in(region)?;
    assert_eq!(
        rank_nearby_in(q, NOW, vec![a.clone()], region)?
            .locations
            .len(),
        1
    );
    for foreign in [c(46.6702, 24.7), c(69.45, 41.45), c(f64::NAN, 41.3)] {
        let b = record(vehicle, NOW - 500, foreign);
        let mixed = Batch {
            vehicle_id: vehicle,
            fixes: vec![a.fix.clone(), b.fix.clone()],
        };
        assert!(mixed.validate_in(region).is_err());
        assert!(query(foreign).bounds_in(region).is_err());
        assert!(RoadLookup::new(&graph)?.candidates(&b).is_err());
        assert!(rank_nearby_in(q, NOW, vec![a.clone(), b], region).is_err());
    }
    Ok(())
}

#[test]
fn longitude_bounds_cover_high_latitude_and_split_the_dateline() -> Result<()> {
    let region = RegionContext::new(Some(policy([170., 79., 180., 81.])))?;
    let q = query(c(179.99, 80.));
    let boxes = q.bounds_in(&region)?;
    assert_eq!(boxes.len(), 2);
    for p in [c(179.94, 80.), c(-179.96, 80.), c(179.99, 80.0089)] {
        assert!(q.coordinate().distance_m(p) < q.radius_m);
        assert!(boxes
            .iter()
            .any(|&b| spector_road_graph::region::in_bounds(p, b)));
    }
    let other = RegionContext::new(Some(policy([-180., -81., -170., -79.])))?;
    let boxes = query(c(-179.99, -80.)).bounds_in(&other)?;
    assert_eq!(boxes.len(), 2);
    assert!(boxes
        .iter()
        .any(|&b| spector_road_graph::region::in_bounds(c(179.96, -80.), b)));
    // Existing Saudi storage keeps its original single SQL rectangle.
    let q = query(c(46.67, 24.7));
    assert_eq!(q.bounds_in(&RegionContext::legacy())?, vec![q.bounds()]);
    Ok(())
}

#[test]
fn traffic_uses_shared_graph_and_rejects_foreign_generation() -> Result<()> {
    let graph = graph()?;
    let file = tempfile::tempdir()?;
    let path = file.path().join("synthetic.zst");
    storage::save(graph.artifact(), &path)?;
    assert!(TrafficGraph::load(&path).is_err());
    let g = Arc::new(TrafficGraph::from_shared(graph.clone())?);
    assert!(Arc::ptr_eq(&g.shared_graph(), &graph));
    let tenant = TenantId::new(Uuid::new_v4())?;
    let origin = c(69.2502, 41.3);
    let destination = c(69.2508, 41.3);
    let mut rows = Vec::new();
    for _ in 0..3 {
        let id = Uuid::new_v4();
        rows.push(record(id, NOW - 21_000, origin));
        rows.push(record(id, NOW - 1000, destination));
    }
    let snap = g.build(tenant, NOW, rows.clone())?;
    assert_eq!(snap.meta().observed_edges, 1);
    assert_eq!(snap.meta().schema_version, spector_traffic::REGIONAL_SCHEMA);
    assert_eq!(snap.meta().policy, spector_traffic::REGIONAL_POLICY);
    assert_eq!(snap.tenant(), tenant);
    let mut mixed = rows.clone();
    mixed.push(record(Uuid::new_v4(), NOW - 500, c(46.67, 24.7)));
    assert!(g.build(tenant, NOW, mixed).is_err());
    let generation = SnapshotSlice {
        meta: snap.meta().clone(),
        observations: snap.observations().clone(),
    };
    let id = *generation.observations.keys().next().unwrap();
    let report = g.report(&[id], NOW, Some(generation.clone()))?;
    assert_eq!(report.region, graph.artifact().source.region);
    assert_eq!(report.snapshot_status, SnapshotStatus::Fresh);
    let engine = EtaEngine::new(g.clone())?;
    let request = RouteEtaRequest {
        graph_sha256: g.sha().into(),
        origin,
        destination,
        avoid_tolls: false,
    };
    let eta = engine.route(request.clone(), Some(generation.clone()), NOW)?;
    assert_eq!(eta.context.schema_version, spector_eta::REGIONAL_SCHEMA);
    assert_eq!(eta.context.policy, spector_eta::REGIONAL_POLICY);
    assert_eq!(eta.leg.coverage.basis, EstimateBasis::FleetProbes);
    let expired = engine.route(request.clone(), Some(generation.clone()), NOW + TTL_MS)?;
    assert_eq!(expired.context.snapshot_status, SnapshotStatus::Expired);
    assert_eq!(expired.leg.coverage.basis, EstimateBasis::StaticBaseline);
    let mut legacy = generation.clone();
    legacy.meta.schema_version = spector_traffic::SCHEMA;
    legacy.meta.policy = spector_traffic::POLICY.into();
    // A new policy for identical edges invalidates observations from the
    // previous release, even when the same edge IDs still exist.
    let mut revised = graph.artifact().clone();
    revised.region_policy.as_mut().unwrap().revision = "test-v2".into();
    let updated = TrafficGraph::new(RoadGraph::new(revised)?)?;
    assert_ne!(updated.sha(), g.sha());
    assert!(updated.report(&[id], NOW, Some(generation)).is_err());
    let other = updated.build(tenant, NOW, rows)?;
    let foreign = SnapshotSlice {
        meta: other.meta().clone(),
        observations: other.observations().clone(),
    };
    for invalid in [legacy, foreign] {
        assert!(g.report(&[id], NOW, Some(invalid.clone())).is_err());
        assert!(matches!(
            engine.route(request.clone(), Some(invalid), NOW),
            Err(EtaError::Internal)
        ));
    }
    assert!(engine
        .validate_route(&RouteEtaRequest {
            destination: c(46.67, 24.7),
            ..request
        })
        .is_err());
    Ok(())
}
#[test]
fn regional_pickup_and_ride_validate_all_endpoints() -> Result<()> {
    let g = Arc::new(TrafficGraph::from_shared(graph()?)?);
    let engine = EtaEngine::new(g)?;
    let origin = c(69.2502, 41.3);
    let pickup = c(69.2505, 41.3);
    let destination = c(69.2518, 41.3);
    let foreign = c(46.6702, 24.7);
    let id = Uuid::new_v4();
    let request = RideEtaRequest {
        vehicle_id: id,
        pickup,
        destination,
        graph_sha256: engine.graph_sha().into(),
        pickup_wait_seconds: 0,
        avoid_tolls: false,
    };
    let from = |p| Some(Location::at(record(id, NOW - 1000, p), NOW));
    assert!(matches!(
        engine.ride(request.clone(), from(foreign), None, NOW),
        Err(EtaError::VehicleUnavailable)
    ));
    let result = engine.ride(request, from(origin), None, NOW)?;
    assert_eq!(result.context.policy, spector_eta::REGIONAL_POLICY);
    let batch = PickupBatchRequest {
        graph_sha256: engine.graph_sha().into(),
        origins: vec![origin],
        pickup,
        destination,
        avoid_tolls: false,
    };
    let good = engine.pickup_batch(batch.clone(), None, NOW)?;
    assert_eq!(
        good.quotes[0].as_ref().unwrap().pickup_seconds,
        result.pickup.driving_seconds
    );
    assert!(engine
        .pickup_batch(
            PickupBatchRequest {
                origins: vec![origin, foreign],
                ..batch
            },
            None,
            NOW
        )
        .is_err());
    Ok(())
}

#[test]
fn live_updates_bind_the_regional_graph_and_exact_fix() -> Result<()> {
    use spector_eta::{
        live::{FixQuality, Leg, LiveError, Scope, Update},
        DirectedStops, MatchedDriver,
    };
    use spector_routing::model::DirectedPoint;
    let g = Arc::new(TrafficGraph::from_shared(graph()?)?);
    let engine = EtaEngine::new(g.clone())?;
    let s = Scope {
        tenant_id: Uuid::new_v4(),
        trip_id: Uuid::new_v4(),
        vehicle_id: Uuid::new_v4(),
        assignment_id: Uuid::new_v4(),
        started_at_ms: NOW - 30_000,
        leg: Leg::Pickup,
        trip_revision: 3,
        route_revision: 1,
    };
    let edge = |way, lon| DirectedPoint {
        edge_id: g
            .graph()
            .artifact()
            .edges
            .iter()
            .position(|e| {
                e.osm_way == way && e.direction == spector_road_graph::model::Direction::Forward
            })
            .unwrap() as u32,
        coordinate: c(lon, 41.3),
    };
    let pickup = edge(100, 69.25065);
    let dropoff = edge(101, 69.2518);
    let stops = DirectedStops {
        graph_sha256: g.sha(),
        pickup,
        dropoff,
        priority: Default::default(),
        permitted_reversals: &[],
    };
    let req = RouteEtaRequest {
        graph_sha256: g.sha().into(),
        origin: pickup.coordinate,
        destination: dropoff.coordinate,
        avoid_tolls: false,
    };
    let mut session = engine.live_session(s, req, stops)?;
    let point = edge(100, 69.2502);
    let mut fix = record(s.vehicle_id, NOW - 100, point.coordinate);
    fix.fix.accuracy_m = 18.;
    let location = Location::at(fix, NOW);
    let matched = MatchedDriver {
        graph_sha256: g.sha(),
        point,
        vehicle_id: s.vehicle_id,
        recorded_at_ms: NOW - 100,
        sample_id: location.record.fix.sample_id,
        preceding_edges: &[],
    };
    let run = |driver| Update {
        scope: s,
        now_ms: NOW,
        location: &location,
        driver,
        generation: None,
    };
    let foreign = MatchedDriver {
        graph_sha256: "different",
        ..matched
    };
    assert!(matches!(
        session.update(&engine, run(foreign), |_, _| true),
        Err(LiveError::Routing(_))
    ));
    let result = session.update(&engine, run(matched), |_, _| true)?;
    assert_eq!(result.context.graph_sha256, g.sha());
    assert_eq!(result.context.snapshot_status, SnapshotStatus::Missing);
    assert_eq!(result.fix_quality, FixQuality::Limited);
    assert_eq!(result.raw.route.requested_origin, point.coordinate);
    Ok(())
}

#[test]
fn regional_tracking_preserves_uz_positions_and_rejects_foreign_fixes() -> Result<()> {
    use spector_eta::{
        live::{Leg, Scope},
        tracking::{Sample, Status, TrackingError},
    };
    let g = Arc::new(TrafficGraph::from_shared(graph()?)?);
    let e = EtaEngine::new(g.clone())?;
    let s = Scope {
        tenant_id: Uuid::new_v4(),
        trip_id: Uuid::new_v4(),
        vehicle_id: Uuid::new_v4(),
        assignment_id: Uuid::new_v4(),
        started_at_ms: NOW - 1000,
        leg: Leg::Pickup,
        trip_revision: 3,
        route_revision: 1,
    };
    let mut tracker = e.tracker(s, &[])?;
    let mut next = |sequence, at, coordinate| {
        let location = Location::at(record(s.vehicle_id, at, coordinate), at + 100);
        tracker.observe(
            &e,
            Sample {
                scope: s,
                sequence,
                location: &location,
                now_ms: at + 100,
            },
        )
    };
    let from = c(69.2502, 41.30);
    let to = c(69.2507, 41.30);
    next(1, NOW, from)?;
    let b = next(2, NOW + 4000, to)?;
    assert_eq!(b.status(), Status::Matched);
    let m = b.motion().unwrap();
    assert_eq!(m.measured_from, from);
    assert_eq!(m.measured_to, to);
    assert_eq!(m.to.graph_sha256, g.sha());
    assert!((m.distance_m - from.distance_m(to)).abs() < 0.01);
    assert!(matches!(
        next(3, NOW + 8000, c(46.6705, 24.7)),
        Err(TrackingError::Observation(_))
    ));
    Ok(())
}

#[path = "maps09/calibration.rs"]
mod calibration;
