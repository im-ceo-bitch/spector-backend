use super::*;
use spector_eta::fleet::{Candidate, Order, Status};
use spector_routing::model::JourneyPriority;

fn fresh() -> Location {
    Location::at(record(Uuid::new_v4(), NOW - 1000, 46.67021), NOW)
}

fn candidate<'a>(g: &'a TrafficGraph, location: &'a Location) -> Candidate<'a> {
    Candidate {
        vehicle_id: location.record.vehicle_id,
        location: Some(location),
        matched: Some(driver(g, location)),
    }
}

fn order<'a>(
    g: &'a TrafficGraph,
    request: &'a RouteEtaRequest,
    candidates: &'a [Candidate<'a>],
) -> Order<'a> {
    Order {
        order_id: Uuid::new_v4(),
        request,
        stops: DirectedStops {
            priority: JourneyPriority::PickupFirst,
            ..stops(g)
        },
        candidates,
    }
}

#[test]
fn mixed_window_preserves_order_and_matches_directed_ride_with_traffic() -> Result<()> {
    let (g, engine) = prepared()?;
    let traffic = snapshot(&g)?;
    let req = request(&engine, 46.6705, 46.6718);
    let loc = fresh();
    let c = candidate(&g, &loc);
    let missing = Candidate {
        vehicle_id: Uuid::new_v4(),
        location: None,
        matched: None,
    };
    let first = [missing, c];
    let second = [c, missing];
    let orders = [
        order(&g, &req, &first),
        order(&g, &req, &[]),
        order(&g, &req, &second),
    ];
    let ride = engine.directed_ride(
        ride_request(&engine, c.vehicle_id),
        orders[0].stops,
        driver(&g, &loc),
        Some(loc.clone()),
        Some(traffic.clone()),
        NOW,
    )?;
    let fleet = engine.directed_fleet(&orders, Some(traffic), NOW, |points| {
        assert_eq!(points.vehicle_id, c.vehicle_id);
        assert_eq!(
            points.origin.coordinate,
            ride.pickup.route.origin_snap.coordinate
        );
        assert_eq!(
            points.pickup.coordinate,
            ride.pickup.route.destination_snap.coordinate
        );
        assert_eq!(
            points.dropoff.coordinate,
            ride.passenger.route.destination_snap.coordinate
        );
        assert_eq!(
            points.dropoff.edge_id,
            ride.passenger.route.destination_snap.edge_id
        );
        points.order_id == orders[0].order_id
    })?;
    assert_eq!(fleet.rows.len(), orders.len());
    for (row, o) in fleet.rows.iter().zip(&orders) {
        assert_eq!(row.order_id, o.order_id);
        assert_eq!(row.slots.len(), o.candidates.len());
        assert_eq!(row.batch.quotes.len(), o.candidates.len());
        assert_eq!(row.batch.context.evaluated_at_ms, NOW);
        assert_eq!(row.batch.context.snapshot_status, SnapshotStatus::Fresh);
        for (slot, input) in row.slots.iter().zip(o.candidates) {
            assert_eq!(slot.vehicle_id, input.vehicle_id);
        }
    }
    let r = &fleet.rows[0];
    assert_eq!(r.slots[0].status, Status::MissingLocation);
    assert_eq!(r.slots[1].status, Status::Quoted);
    assert_eq!(r.slots[1].sample_id, Some(loc.record.fix.sample_id));
    assert!(r.batch.quotes[0].is_none());
    let q = r.batch.quotes[1].as_ref().unwrap();
    assert_eq!(q.pickup_seconds, ride.pickup.driving_seconds);
    assert_eq!(q.passenger_seconds, ride.passenger.driving_seconds);
    assert!((q.pickup_distance_m - ride.pickup.route.distance_m).abs() < 1e-8);
    assert!((q.passenger_distance_m - ride.passenger.route.distance_m).abs() < 1e-8);
    assert_eq!(q.pickup_basis, EstimateBasis::FleetProbes);
    assert_eq!(q.passenger_basis, EstimateBasis::Mixed);
    assert_eq!(fleet.rows[2].slots[0].status, Status::PolicyRejected);
    assert_eq!(fleet.rows[2].batch.quotes, [None, None]);
    Ok(())
}

#[test]
fn telemetry_failures_keep_slots_and_never_claim_valid_costs() -> Result<()> {
    let (g, engine) = prepared()?;
    let req = request(&engine, 46.6705, 46.6718);
    let mut loc = std::array::from_fn::<_, 11, _>(|_| fresh());
    // Cached age/freshness are deliberately not updated here.
    loc[0].record.fix.recorded_at_ms = NOW - FRESH_MS - 1;
    loc[1].record.fix.recorded_at_ms = NOW + 100;
    loc[2].record.fix.accuracy_m = 26.;
    loc[3].record.disposition = Disposition::Historical;
    loc[4].record.received_at_ms = NOW - 30_000;
    loc[5].record.fix.sample_id = Uuid::nil();
    loc[6].record.fix.coordinate = c(46.67045, 24.7);
    let mut entries = loc.each_ref().map(|l| candidate(&g, l));
    entries[7].matched = None;
    entries[8].matched.as_mut().unwrap().sample_id = Uuid::new_v4();
    entries[9].vehicle_id = Uuid::new_v4();
    let matrix = engine.directed_fleet(&[order(&g, &req, &entries)], None, NOW, |_| true)?;
    let row = &matrix.rows[0];
    assert_eq!(
        row.slots.iter().map(|s| s.status).collect::<Vec<_>>(),
        [
            Status::StaleFix,
            Status::FutureFix,
            Status::LowAccuracy,
            Status::NotPublished,
            Status::InvalidReceipt,
            Status::InvalidFix,
            Status::DriverOffsetExceeded,
            Status::MissingMatch,
            Status::SampleMismatch,
            Status::VehicleMismatch,
            Status::Quoted
        ]
    );
    assert!(row.batch.quotes[..10].iter().all(Option::is_none));
    assert_eq!(
        row.batch.quotes[10].as_ref().unwrap().pickup_basis,
        EstimateBasis::StaticBaseline
    );
    Ok(())
}

#[test]
fn mismatched_snapshots_bad_graph_and_unsafe_inputs_abort_the_whole_window() -> Result<()> {
    let (g, engine) = prepared()?;
    let req = request(&engine, 46.6705, 46.6718);
    let loc = fresh();
    let c = candidate(&g, &loc);
    let valid = [c];
    let o = order(&g, &req, &valid);
    let invalid = |orders: &[Order<'_>]| {
        assert!(matches!(
            engine.directed_fleet(orders, None, NOW, |_| true),
            Err(RouteEtaError::Estimate(EtaError::Invalid(_)))
        ));
    };
    invalid(&[]);
    invalid(&[o; 17]);
    invalid(&[o, o]);
    invalid(&[order(&g, &req, &[c, c])]);
    invalid(&[Order {
        order_id: Uuid::nil(),
        ..o
    }]);
    invalid(&[Order {
        stops: stops(&g),
        ..o
    }]);
    invalid(&[Order {
        candidates: &[Candidate {
            vehicle_id: Uuid::nil(),
            ..c
        }],
        ..o
    }]);
    invalid(&[Order {
        stops: DirectedStops {
            graph_sha256: "foreign",
            ..o.stops
        },
        ..o
    }]);
    let mut changed = loc.clone();
    changed.record.fix.coordinate.lon += 0.00001;
    invalid(&[o, order(&g, &req, &[candidate(&g, &changed)])]);
    let mut changed = c;
    changed.matched.as_mut().unwrap().preceding_edges = &[0];
    invalid(&[o, order(&g, &req, &[changed])]);
    let mut foreign = c;
    foreign.matched.as_mut().unwrap().graph_sha256 = "foreign";
    invalid(&[order(&g, &req, &[foreign])]);
    let bad_pin = request(&engine, 46.68, 46.6718);
    invalid(&[o, order(&g, &bad_pin, &[])]);
    let mut wrong = snapshot(&g)?;
    wrong.observations.clear();
    assert!(matches!(
        engine.directed_fleet(&[o], Some(wrong), NOW, |_| true),
        Err(RouteEtaError::Estimate(EtaError::Internal))
    ));
    Ok(())
}

#[test]
fn exact_pickup_and_expired_or_future_traffic_use_no_observed_cost() -> Result<()> {
    let (g, engine) = prepared()?;
    let req = request(&engine, 46.6705, 46.6718);
    let traffic = snapshot(&g)?;
    for (now, expected) in [
        (NOW - 1, SnapshotStatus::NotYetValid),
        (NOW + TTL_MS, SnapshotStatus::Expired),
    ] {
        let loc = Location::at(record(Uuid::new_v4(), now - 1000, 46.6705), now);
        let mut c = candidate(&g, &loc);
        c.matched.as_mut().unwrap().point = stops(&g).pickup;
        let matrix =
            engine.directed_fleet(&[order(&g, &req, &[c])], Some(traffic.clone()), now, |_| {
                true
            })?;
        let batch = &matrix.rows[0].batch;
        assert_eq!(batch.context.snapshot_status, expected);
        let q = batch.quotes[0].as_ref().unwrap();
        assert_eq!(q.pickup_seconds, 0);
        assert_eq!(q.pickup_basis, EstimateBasis::NoRoadTravel);
        assert!(q.passenger_seconds > 0);
        assert_eq!(q.passenger_basis, EstimateBasis::StaticBaseline);
    }
    Ok(())
}

#[test]
fn unsnappable_and_passed_one_way_pickup_are_distinct_misses() -> Result<()> {
    let (g, engine) = prepared()?;
    let req = request(&engine, 46.6705, 46.6718);
    let bad = fresh();
    let mut no_snap = candidate(&g, &bad);
    no_snap.matched.as_mut().unwrap().point.coordinate.lat += 0.00005;
    let passed = Location::at(record(Uuid::new_v4(), NOW - 1000, 46.6708), NOW);
    let mut past = candidate(&g, &passed);
    past.matched.as_mut().unwrap().point = eastbound(&g, 100, 46.6708);
    let fleet = engine.directed_fleet(&[order(&g, &req, &[no_snap, past])], None, NOW, |_| {
        panic!("unreachable slots must not reach the policy check")
    })?;
    let row = &fleet.rows[0];
    assert_eq!(row.slots[0].status, Status::NoDriverSnap);
    assert_eq!(row.slots[1].status, Status::Unreachable);
    assert_eq!(row.batch.quotes, [None, None]);
    assert_eq!(fleet.stats.no_driver_snap_cells, 1);
    assert_eq!(fleet.stats.unreachable_cells, 1);
    Ok(())
}

#[test]
fn full_dispatch_window_preserves_distinct_cars_at_identical_positions() -> Result<()> {
    let (g, engine) = prepared()?;
    let req = request(&engine, 46.6705, 46.6718);
    let observations: [_; 13] = std::array::from_fn(|_| fresh());
    let candidates = observations.each_ref().map(|l| candidate(&g, l));
    let orders: [_; 16] = std::array::from_fn(|_| order(&g, &req, &candidates[..12]));
    let result = engine.directed_fleet(&orders, None, NOW, |p| {
        p.vehicle_id != candidates[2].vehicle_id
    })?;
    assert_eq!(result.rows.len(), 16);
    for row in result.rows {
        assert_eq!(row.batch.quotes.len(), 12);
        assert_eq!(row.slots[2].status, Status::PolicyRejected);
        assert_eq!(row.batch.quotes.iter().flatten().count(), 11);
        for (slot, c) in row.slots.iter().zip(&candidates) {
            assert_eq!(slot.vehicle_id, c.vehicle_id);
        }
    }
    assert!(matches!(
        engine.directed_fleet(&[order(&g, &req, &candidates)], None, NOW, |_| true),
        Err(RouteEtaError::Estimate(EtaError::Invalid(_)))
    ));
    Ok(())
}
