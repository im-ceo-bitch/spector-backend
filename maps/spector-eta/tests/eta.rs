use anyhow::Result;
use spector_core::TenantId;
use spector_eta::*;
use spector_map_data::Catalog;
use spector_road_graph::{build, model::BuildLimits, RoadGraph};
use spector_routing::model::DirectedPoint;
use spector_telemetry::{classify, Coordinate, Disposition, Fix, Location, Record, FRESH_MS};
use spector_traffic::{SnapshotSlice, SnapshotStatus, TrafficGraph, TTL_MS};
use std::{path::PathBuf, sync::Arc};
use uuid::Uuid;
const NOW: i64 = 1_800_000_000_000;
fn c(lon: f64, lat: f64) -> Coordinate {
    Coordinate { lon, lat }
}
fn prepared() -> Result<(Arc<TrafficGraph>, EtaEngine)> {
    let temp = tempfile::tempdir()?;
    let catalog = Catalog::new(temp.path());
    catalog.sync(
        &PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../maps/examples/road-graph/manifest.json"),
        true,
    )?;
    let g = Arc::new(TrafficGraph::new(RoadGraph::new(build(
        &catalog.open("saudi-synthetic", Some("v1"))?,
        "osm",
        BuildLimits::default(),
    )?)?)?);
    let engine = EtaEngine::new(g.clone())?;
    Ok((g, engine))
}
fn record(id: Uuid, t: i64, lon: f64) -> Record {
    classify(
        id,
        Fix {
            sample_id: Uuid::new_v4(),
            recorded_at_ms: t,
            coordinate: c(lon, 24.7),
            accuracy_m: 3.,
            speed_mps: None,
            heading_deg: None,
        },
        t + 100,
        None,
    )
}
fn snapshot(g: &TrafficGraph) -> Result<SnapshotSlice> {
    let mut rows = vec![];
    for _ in 0..3 {
        let id = Uuid::new_v4();
        rows.push(record(id, NOW - 21_000, 46.6702));
        rows.push(record(id, NOW - 1_000, 46.6708));
    }
    let s = g.build(TenantId::new(Uuid::new_v4())?, NOW, rows)?;
    assert_eq!(s.meta().observed_edges, 1);
    Ok(SnapshotSlice {
        meta: s.meta().clone(),
        observations: s.observations().clone(),
    })
}
fn request(engine: &EtaEngine, a: f64, b: f64) -> RouteEtaRequest {
    RouteEtaRequest {
        graph_sha256: engine.graph_sha().into(),
        origin: c(a, 24.7),
        destination: c(b, 24.7),
        avoid_tolls: false,
    }
}
fn ride_request(engine: &EtaEngine, id: Uuid) -> RideEtaRequest {
    RideEtaRequest {
        graph_sha256: engine.graph_sha().into(),
        vehicle_id: id,
        pickup: c(46.6705, 24.7),
        destination: c(46.6718, 24.7),
        pickup_wait_seconds: 30,
        avoid_tolls: false,
    }
}
fn eastbound(g: &TrafficGraph, way: i64, lon: f64) -> DirectedPoint {
    let edge = g
        .graph()
        .artifact()
        .edges
        .iter()
        .position(|e| {
            e.osm_way == way && e.direction == spector_road_graph::model::Direction::Forward
        })
        .expect("eastbound edge in road-graph fixture");
    DirectedPoint {
        coordinate: c(lon, 24.7),
        edge_id: edge as u32,
    }
}
fn stops(g: &TrafficGraph) -> DirectedStops<'_> {
    DirectedStops {
        graph_sha256: g.sha(),
        pickup: eastbound(g, 100, 46.6705),
        dropoff: eastbound(g, 101, 46.6718),
        priority: Default::default(),
        permitted_reversals: &[],
    }
}
fn driver<'a>(g: &'a TrafficGraph, loc: &Location) -> MatchedDriver<'a> {
    MatchedDriver {
        graph_sha256: g.sha(),
        vehicle_id: loc.record.vehicle_id,
        sample_id: loc.record.fix.sample_id,
        recorded_at_ms: loc.record.fix.recorded_at_ms,
        point: eastbound(g, 100, 46.6702),
        preceding_edges: &[],
    }
}

#[test]
fn directed_preview_and_assignment_keep_intent_and_one_traffic_generation() -> Result<()> {
    let (g, e) = prepared()?;
    let traffic = snapshot(&g)?;
    let stops = stops(&g);
    let mut req = request(&e, 46.6705, 46.6718);
    req.origin.lat -= 0.0001;
    req.destination.lat -= 0.0002;
    let preview = e.directed_route(req.clone(), stops, Some(traffic.clone()), NOW)?;
    let route = &preview.leg.route;
    assert_eq!(route.requested_origin, req.origin);
    assert_eq!(route.requested_destination, req.destination);
    assert_eq!(route.origin_snap.edge_id, stops.pickup.edge_id);
    assert_eq!(route.destination_snap.edge_id, stops.dropoff.edge_id);
    assert!(route.origin_snap.distance_m > 10. && route.destination_snap.distance_m > 20.);
    assert_eq!(route.geometry.first(), Some(&route.origin_snap.coordinate));
    assert_eq!(
        route.geometry.last(),
        Some(&route.destination_snap.coordinate)
    );
    assert_eq!(preview.leg.coverage.basis, EstimateBasis::Mixed);
    let v = Uuid::new_v4();
    let mut ride = ride_request(&e, v);
    ride.pickup = req.origin;
    ride.destination = req.destination;
    let loc = Location::at(record(v, NOW - 1000, 46.67021), NOW);
    let gps = loc.record.fix.coordinate;
    let result = e.directed_ride(ride, stops, driver(&g, &loc), Some(loc), Some(traffic), NOW)?;
    assert_eq!(result.context.snapshot_status, SnapshotStatus::Fresh);
    assert_eq!(result.pickup.coverage.basis, EstimateBasis::FleetProbes);
    assert_eq!(result.passenger.coverage.basis, EstimateBasis::Mixed);
    assert_eq!(result.pickup.route.requested_origin, gps);
    assert!(result.pickup.route.origin_snap.distance_m > 0.5);
    assert_eq!(result.pickup.route.requested_destination, req.origin);
    assert_eq!(
        result.pickup.route.geometry.last(),
        result.passenger.route.geometry.first()
    );
    assert_eq!(result.passenger.route.geometry, route.geometry);
    assert_eq!(
        result.passenger.driving_seconds,
        preview.leg.driving_seconds
    );
    assert_eq!(
        result.passenger.estimated_departure_at_ms,
        result.pickup.estimated_arrival_at_ms + 30_000
    );
    Ok(())
}

#[test]
fn directed_ride_requires_matching_graph_and_exact_fresh_vehicle_sample() -> Result<()> {
    let (g, e) = prepared()?;
    let v = Uuid::new_v4();
    let location = Location::at(record(v, NOW - 1000, 46.6702), NOW);
    let matched = driver(&g, &location);
    let plan = |d, loc| e.directed_ride(ride_request(&e, v), stops(&g), d, Some(loc), None, NOW);
    for mismatch in [
        MatchedDriver {
            vehicle_id: Uuid::new_v4(),
            ..matched
        },
        MatchedDriver {
            sample_id: Uuid::new_v4(),
            ..matched
        },
        MatchedDriver {
            recorded_at_ms: matched.recorded_at_ms + 1,
            ..matched
        },
    ] {
        assert!(matches!(
            plan(mismatch, location.clone()),
            Err(RouteEtaError::Estimate(EtaError::VehicleUnavailable))
        ));
    }
    let stale = Location::at(record(v, NOW - FRESH_MS - 1, 46.6702), NOW);
    assert!(matches!(
        plan(driver(&g, &stale), stale),
        Err(RouteEtaError::Estimate(EtaError::VehicleUnavailable))
    ));
    assert!(plan(
        MatchedDriver {
            graph_sha256: "foreign",
            ..matched
        },
        location.clone()
    )
    .is_err());
    let mut impossible = location.clone();
    impossible.record.received_at_ms = NOW - 30_000;
    assert!(matches!(
        plan(matched, impossible),
        Err(RouteEtaError::Estimate(EtaError::VehicleUnavailable))
    ));
    let far = Location::at(record(v, NOW - 1000, 46.67045), NOW);
    assert!(plan(driver(&g, &far), far).is_err());
    let invalid_history = [u32::MAX];
    assert!(plan(
        MatchedDriver {
            preceding_edges: &invalid_history,
            ..matched
        },
        location
    )
    .is_err());
    Ok(())
}

#[test]
fn directed_preview_never_falls_back_to_a_coordinate_only_route() -> Result<()> {
    let (g, e) = prepared()?;
    let req = request(&e, 46.6705, 46.6718);
    let s = stops(&g);
    let invalid = DirectedPoint {
        edge_id: u32::MAX,
        ..s.dropoff
    };
    for wrong in [
        DirectedStops {
            graph_sha256: "foreign",
            ..s
        },
        DirectedStops {
            dropoff: invalid,
            ..s
        },
        DirectedStops {
            dropoff: s.pickup,
            ..s
        },
    ] {
        assert!(e.directed_route(req.clone(), wrong, None, NOW).is_err());
    }
    let mut foreign = snapshot(&g)?;
    foreign.meta.graph_sha256 = "foreign".into();
    assert!(matches!(
        e.directed_route(req.clone(), s, Some(foreign), NOW),
        Err(RouteEtaError::Estimate(EtaError::Internal))
    ));
    let far = RouteEtaRequest {
        origin: c(46.68, 24.7),
        ..req
    };
    assert!(e.directed_route(far, s, None, NOW).is_err());
    Ok(())
}
#[test]
fn partial_edge_eta_and_snapshot_statuses() -> Result<()> {
    let (g, e) = prepared()?;
    let s = snapshot(&g)?;
    let r = e.route(request(&e, 46.6702, 46.6708), Some(s.clone()), NOW)?;
    assert_eq!(r.context.snapshot_status, SnapshotStatus::Fresh);
    assert_eq!(r.leg.coverage.basis, EstimateBasis::FleetProbes);
    assert_eq!(r.leg.coverage.observed_distance_ratio, Some(1.));
    assert!(r.leg.driving_seconds >= 20 && r.leg.driving_seconds <= 21);
    assert!(r.leg.baseline_driving_seconds < r.leg.driving_seconds);
    assert_eq!(
        r.leg.estimated_arrival_at_ms,
        NOW + 1000 * r.leg.driving_seconds as i64
    );
    for (now, status) in [
        (NOW - 1, SnapshotStatus::NotYetValid),
        (NOW + TTL_MS, SnapshotStatus::Expired),
    ] {
        let r = e.route(request(&e, 46.6702, 46.6708), Some(s.clone()), now)?;
        assert_eq!(r.context.snapshot_status, status);
        assert_eq!(r.leg.coverage.basis, EstimateBasis::StaticBaseline);
        assert_eq!(r.leg.driving_seconds, r.leg.baseline_driving_seconds);
    }
    let r = e.route(request(&e, 46.6702, 46.6708), None, NOW)?;
    assert_eq!(r.context.snapshot_status, SnapshotStatus::Missing);
    assert_eq!(r.leg.coverage.observed_distance_ratio, Some(0.));
    Ok(())
}
#[test]
fn ride_pins_pickup_and_uses_one_generation_with_correct_time_chain() -> Result<()> {
    let (g, e) = prepared()?;
    let s = snapshot(&g)?;
    let v = Uuid::new_v4();
    let loc = Location::at(record(v, NOW - 1000, 46.6702), NOW);
    let r = e.ride(ride_request(&e, v), Some(loc), Some(s), NOW)?;
    assert_eq!(r.vehicle_id, v);
    assert_eq!(r.vehicle_fix_age_ms, 1000);
    assert_eq!(r.pickup.coverage.basis, EstimateBasis::FleetProbes);
    assert_eq!(r.passenger.coverage.basis, EstimateBasis::Mixed);
    assert!(r.passenger.coverage.observed_distance_ratio.unwrap() > 0.);
    assert!(r.passenger.coverage.observed_distance_ratio.unwrap() < 1.);
    assert_eq!(r.pickup.route.graph_sha256, r.passenger.route.graph_sha256);
    assert_eq!(
        r.pickup.route.destination_snap.coordinate,
        r.passenger.route.origin_snap.coordinate
    );
    assert_eq!(
        r.pickup.route.destination_snap.edge_id,
        r.passenger.route.origin_snap.edge_id
    );
    assert_eq!(
        r.pickup.route.destination_snap.fraction,
        r.passenger.route.origin_snap.fraction
    );
    assert_eq!(
        r.passenger.estimated_departure_at_ms,
        r.pickup.estimated_arrival_at_ms + 30_000
    );
    assert_eq!(
        r.passenger.estimated_arrival_at_ms,
        NOW + r.total_elapsed_seconds as i64 * 1000
    );
    assert_eq!(
        r.total_elapsed_seconds,
        r.pickup.driving_seconds + 30 + r.passenger.driving_seconds
    );
    Ok(())
}
#[test]
fn refuses_missing_stale_future_low_quality_and_wrong_vehicle() -> Result<()> {
    let (_, e) = prepared()?;
    let id = Uuid::new_v4();
    assert!(matches!(
        e.ride(ride_request(&e, id), None, None, NOW),
        Err(EtaError::VehicleUnavailable)
    ));
    let stale = record(id, NOW - FRESH_MS - 1, 46.6702);
    let future = record(id, NOW + 100, 46.6702);
    let wrong = record(Uuid::new_v4(), NOW - 1000, 46.6702);
    let mut bad = record(id, NOW - 1000, 46.6702);
    bad.fix.accuracy_m = 26.;
    let mut rejected = record(id, NOW - 1000, 46.6702);
    rejected.disposition = Disposition::LowAccuracy;
    for r in [stale, future, wrong, bad, rejected] {
        assert!(matches!(
            e.ride(ride_request(&e, id), Some(Location::at(r, NOW)), None, NOW),
            Err(EtaError::VehicleUnavailable)
        ));
    }
    let mut invalid = ride_request(&e, id);
    invalid.pickup_wait_seconds = 601;
    assert!(matches!(
        e.validate_ride(&invalid),
        Err(EtaError::Invalid(_))
    ));
    Ok(())
}
#[test]
fn malformed_and_incomplete_generation_not_silently_used() -> Result<()> {
    let (g, e) = prepared()?;
    let s = snapshot(&g)?;
    let mut wrong = s.clone();
    wrong.meta.graph_sha256 = "0".repeat(64);
    assert!(matches!(
        e.route(request(&e, 46.6702, 46.6708), Some(wrong), NOW),
        Err(EtaError::Internal)
    ));
    let mut incomplete = s.clone();
    incomplete.observations.clear();
    assert!(matches!(
        e.route(request(&e, 46.6702, 46.6708), Some(incomplete), NOW),
        Err(EtaError::Internal)
    ));
    let mut bogus = s.clone();
    bogus
        .observations
        .values_mut()
        .next()
        .unwrap()
        .distinct_vehicles = 2;
    assert!(matches!(
        e.route(request(&e, 46.6702, 46.6708), Some(bogus), NOW),
        Err(EtaError::Internal)
    ));
    let mut unknown = s;
    let (_, observation) = unknown.observations.pop_first().unwrap();
    unknown.observations.insert(u32::MAX, observation);
    assert!(matches!(
        e.route(request(&e, 46.6702, 46.6708), Some(unknown), NOW),
        Err(EtaError::Internal)
    ));
    Ok(())
}
#[test]
fn zero_road_time_is_explicit_and_unroutable_is_not_zero() -> Result<()> {
    let (_, e) = prepared()?;
    let r = e.route(request(&e, 46.6705, 46.6705), None, NOW)?;
    assert_eq!(r.leg.driving_seconds, 0);
    assert_eq!(r.leg.coverage.basis, EstimateBasis::NoRoadTravel);
    assert_eq!(r.leg.coverage.observed_distance_ratio, None);
    let mut invalid = request(&e, 46.6702, 46.6708);
    invalid.graph_sha256 = "wrong".into();
    assert!(matches!(
        e.route(invalid, None, NOW),
        Err(EtaError::Invalid(_))
    ));
    let mut no = request(&e, 46.6702, 46.6708);
    no.destination = c(47., 25.);
    assert!(matches!(e.route(no, None, NOW), Err(EtaError::NoRoute)));
    Ok(())
}

#[test]
fn pickup_batch_shares_route_pair_and_excludes_unsnappable_origin() -> Result<()> {
    let (g, engine) = prepared()?;
    let s = snapshot(&g)?;
    let id = Uuid::new_v4();
    let ride = engine.ride(
        ride_request(&engine, id),
        Some(Location::at(record(id, NOW - 1000, 46.6702), NOW)),
        Some(s.clone()),
        NOW,
    )?;
    let batch = engine.pickup_batch(
        PickupBatchRequest {
            graph_sha256: engine.graph_sha().into(),
            origins: vec![c(46.6702, 24.7), c(46.8, 24.8)],
            pickup: c(46.6705, 24.7),
            destination: c(46.6718, 24.7),
            avoid_tolls: false,
        },
        Some(s),
        NOW,
    )?;
    let q = batch.quotes[0].as_ref().unwrap();
    assert_eq!(q.pickup_seconds, ride.pickup.driving_seconds);
    assert_eq!(q.passenger_seconds, ride.passenger.driving_seconds);
    assert_eq!(q.pickup_basis, ride.pickup.coverage.basis);
    assert!(batch.quotes[1].is_none());
    assert_eq!(batch.context.snapshot_status, SnapshotStatus::Fresh);
    Ok(())
}

#[test]
fn trusted_snap_guard_rejects_selected_road_points_without_changing_route_search() -> Result<()> {
    let (_, engine) = prepared()?;
    let request = || PickupBatchRequest {
        graph_sha256: engine.graph_sha().into(),
        origins: vec![c(46.6702, 24.7)],
        pickup: c(46.6705, 24.7),
        destination: c(46.6718, 24.7),
        avoid_tolls: false,
    };
    let baseline = engine.pickup_batch(request(), None, NOW)?;
    assert!(baseline.quotes[0].is_some());
    let observed = std::cell::Cell::new(false);
    let guarded = engine.pickup_batch_with_snap_guard(
        request(),
        None,
        NOW,
        |origin, arrival, departure| {
            observed.set(true);
            assert!(
                origin.validate().is_ok()
                    && arrival.validate().is_ok()
                    && departure.validate().is_ok()
            );
            false // operator's road endpoint policy rejects the selected pair
        },
    )?;
    assert!(observed.get());
    assert_eq!(guarded.quotes, vec![None]);
    let guarded = engine.pickup_batch_with_snap_guard(request(), None, NOW, |_, _, _| true)?;
    assert_eq!(guarded.quotes, baseline.quotes);
    Ok(())
}

#[test]
fn no_snap_survives_v2_and_only_collapses_at_the_v1_boundary() -> Result<()> {
    use spector_routing::RouteError;
    let (_, engine) = prepared()?;
    for (a, b) in [(46.80, 46.6702), (46.6702, 46.80)] {
        let req = request(&engine, a, b);
        assert!(matches!(
            engine.route_detailed(req.clone(), None, NOW),
            Err(RouteEtaError::NoSnap(_))
        ));
        assert!(matches!(
            engine.route(req, None, NOW),
            Err(EtaError::NoRoute)
        ));
    }
    assert!(matches!(
        RouteEtaError::from(RouteError::NoRoute),
        RouteEtaError::Estimate(EtaError::NoRoute)
    ));
    assert!(matches!(
        RouteEtaError::from(RouteError::SearchBudget),
        RouteEtaError::Estimate(EtaError::Budget)
    ));
    let req = request(&engine, 46.6702, 46.6708);
    let new = engine.route_detailed(req.clone(), None, NOW)?;
    let old = engine.route(req, None, NOW)?;
    assert_eq!(new.leg.driving_seconds, old.leg.driving_seconds);
    assert_eq!(
        new.leg.estimated_arrival_at_ms,
        old.leg.estimated_arrival_at_ms
    );
    assert_eq!(new.leg.route.score.total, old.leg.route.score.total);
    Ok(())
}

#[path = "eta/fleet.rs"]
mod fleet_cases;

#[path = "eta/live.rs"]
mod live_cases;
#[path = "eta/motion.rs"]
mod motion;
#[path = "eta/replay.rs"]
mod replay;
#[path = "eta/service.rs"]
mod service_cases;
#[path = "eta/tracking.rs"]
mod tracking_cases;
