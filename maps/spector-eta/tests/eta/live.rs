use super::*;
use spector_eta::live::{Decision, Estimate, Leg, LiveError, Scope, Session, Update};
use spector_routing::model::JourneyPriority;
use spector_traffic::WINDOW_MS;

pub(super) fn scope() -> Scope {
    Scope {
        tenant_id: Uuid::new_v4(),
        trip_id: Uuid::new_v4(),
        assignment_id: Uuid::new_v4(),
        vehicle_id: Uuid::new_v4(),
        trip_revision: 2,
        route_revision: 1,
        started_at_ms: NOW - 100_000,
        leg: Leg::Pickup,
    }
}
pub(super) fn loc(s: Scope, t: i64, lon: f64) -> Location {
    Location::at(record(s.vehicle_id, t, lon), t + 100)
}
fn sample<'a>(g: &'a TrafficGraph, s: Scope, l: &'a Location) -> Update<'a> {
    Update {
        scope: s,
        now_ms: l.record.received_at_ms,
        location: l,
        driver: MatchedDriver {
            point: eastbound(g, 100, l.record.fix.coordinate.lon),
            ..driver(g, l)
        },
        generation: None,
    }
}

const X: f64 = 46.6702;
const PIN: f64 = 46.6715;
pub(super) fn session(g: &TrafficGraph, e: &EtaEngine, s: Scope) -> Result<Session> {
    let stops = DirectedStops {
        pickup: eastbound(g, 101, PIN),
        priority: JourneyPriority::PickupFirst,
        ..stops(g)
    };
    Ok(e.live_session(s, request(e, PIN, 46.6718), stops)?)
}

// Controlled two-edge speeds to hit known whole-second boundaries. See
// replay.rs for the independent end-to-end test using aggregated GPS probes.
pub(super) fn traffic(g: &TrafficGraph, as_of: i64, seconds: u64) -> Result<SnapshotSlice> {
    let mut snap = snapshot(g)?;
    snap.meta.window_start_ms = as_of - WINDOW_MS;
    snap.meta.as_of_ms = as_of;
    snap.meta.expires_at_ms = as_of + TTL_MS;
    snap.meta.input_records = 12;
    snap.meta.eligible_pairs = 6;
    snap.meta.observed_edges = 2;
    let mut obs = snap.observations.values().next().unwrap().clone();
    obs.speed_kmh = c(X, 24.7).distance_m(c(PIN, 24.7)) * 3.6 / (seconds as f64 - 0.5);
    snap.observations
        .insert(eastbound(g, 100, X).edge_id, obs.clone());
    snap.observations
        .insert(eastbound(g, 101, PIN).edge_id, obs);
    Ok(snap)
}
fn estimate(
    g: &TrafficGraph,
    e: &EtaEngine,
    run: &mut Session,
    s: Scope,
    t: i64,
    seconds: u64,
) -> Result<Estimate> {
    let l = loc(s, t, X);
    let mut data = sample(g, s, &l);
    data.generation = Some(traffic(g, t, seconds)?);
    Ok(run.update(e, data, |path, next| {
        assert_eq!(path.origin_snap.edge_id, eastbound(g, 100, X).edge_id);
        assert_eq!(
            path.destination_snap.edge_id,
            eastbound(g, 101, PIN).edge_id
        );
        assert_eq!(
            path.destination_snap.coordinate,
            next.unwrap().origin_snap.coordinate
        );
        true
    })?)
}

#[test]
fn seven_to_one_requires_a_second_fix_and_does_not_mask_a_real_change() -> Result<()> {
    let (g, e) = prepared()?;
    let s = scope();
    let mut run = session(&g, &e, s)?;
    let a = estimate(&g, &e, &mut run, s, NOW, 420)?;
    assert_eq!(a.passenger_arrival_at_ms, Some(NOW + 420_000));
    let l = loc(s, NOW + 4_000, X);
    let mut b = sample(&g, s, &l);
    b.generation = Some(traffic(&g, NOW + 4000, 60)?);
    let spike = run.update(&e, b, |_, _| true)?;
    assert_eq!(spike.raw.driving_seconds, 60);
    assert_eq!(spike.decision, Decision::AwaitingConfirmation);
    assert_eq!(spike.passenger_arrival_at_ms, None);
    let mut repeat = sample(&g, s, &l);
    repeat.now_ms = NOW + 7_000;
    repeat.generation = Some(traffic(&g, NOW + 6_000, 60)?);
    let repeated = run.update(&e, repeat, |_, _| true)?;
    assert_eq!(repeated.passenger_arrival_at_ms, None);
    assert_eq!(
        repeated.raw.estimated_arrival_at_ms,
        spike.raw.estimated_arrival_at_ms
    );
    let c = estimate(&g, &e, &mut run, s, NOW + 8_000, 56)?;
    assert_eq!(c.decision, Decision::ConfirmedChange);
    assert_eq!(c.passenger_arrival_at_ms, Some(NOW + 64_000));
    println!(
        "Synthetic 7→1: {}s → {}s → {}s. {:?} → {:?} → {:?}. Repeated fix: {:?}.",
        a.raw.driving_seconds,
        spike.raw.driving_seconds,
        c.raw.driving_seconds,
        a.decision,
        spike.decision,
        c.decision,
        repeated.decision
    );
    Ok(())
}

#[test]
fn absolute_time_smoothing_bounds_lag_and_prevents_poll_drift() -> Result<()> {
    let (g, e) = prepared()?;
    let s = scope();
    let mut run = session(&g, &e, s)?;
    let first = estimate(&g, &e, &mut run, s, NOW, 240)?;
    let unchanged = estimate(&g, &e, &mut run, s, NOW + 5_000, 235)?;
    assert_eq!(
        unchanged.passenger_arrival_at_ms,
        first.passenger_arrival_at_ms
    );
    let l = loc(s, NOW + 6_000, X);
    let mut observed = sample(&g, s, &l);
    observed.generation = Some(traffic(&g, NOW + 6000, 260)?);
    let changed = run.update(&e, observed, |_, _| true)?;
    assert_eq!(changed.decision, Decision::Smoothed);
    assert_eq!(changed.passenger_arrival_at_ms, Some(NOW + 258_000));
    for tick in [7_000, 8_000, 11_000, 13_000] {
        let mut repeated = sample(&g, s, &l);
        repeated.now_ms = NOW + tick;
        repeated.generation = Some(traffic(&g, NOW + 6000, 260)?);
        let next = run.update(&e, repeated, |_, _| true)?;
        assert_eq!(
            next.passenger_arrival_at_ms,
            changed.passenger_arrival_at_ms
        );
        assert_eq!(next.valid_until_ms, changed.valid_until_ms);
    }
    Ok(())
}

#[test]
fn decay_tapers_excess_time_and_keeps_pricing_model_unchanged() -> Result<()> {
    let (g, e) = prepared()?;
    let s = scope();
    let read = |age: i64| -> Result<Estimate> {
        let l = loc(s, NOW - 100, X);
        let mut u = sample(&g, s, &l);
        u.generation = Some(traffic(&g, NOW - age, 240)?);
        Ok(session(&g, &e, s)?.update(&e, u, |_, _| true)?)
    };
    let full = read(0)?;
    let half = read(90_000)?;
    let last = read(TTL_MS - 1)?;
    let expired = read(TTL_MS)?;
    let future = read(-900)?;
    let total = full.raw.route.estimated_duration_s;
    let base = expired.raw.route.estimated_duration_s;
    assert_eq!(full.context.policy, live::POLICY);
    assert_eq!(full.delay_weight, 1.);
    assert_eq!(read(60_000)?.delay_weight, 1.);
    assert_eq!(half.delay_weight, 0.5);
    assert!((half.raw.route.estimated_duration_s - (base + total) / 2.).abs() < 0.001);
    assert!(last.raw.route.estimated_duration_s - base < 0.005);
    assert_eq!(last.valid_until_ms, NOW + 1);
    assert_eq!(last.passenger_at(s, last.sample_id, NOW + 1), None);
    assert_eq!(expired.context.snapshot_status, SnapshotStatus::Expired);
    assert_eq!(expired.raw.coverage.basis, EstimateBasis::StaticBaseline);
    assert_eq!(future.context.snapshot_status, SnapshotStatus::NotYetValid);
    assert_eq!(future.refresh_at_ms, NOW + 900);
    assert_eq!(future.raw.driving_seconds, expired.raw.driving_seconds);
    let old = e.route(
        request(&e, X, PIN),
        Some(traffic(&g, NOW - 90_000, 240)?),
        NOW,
    )?;
    assert_eq!(old.leg.driving_seconds, full.raw.driving_seconds);
    assert_eq!(old.context.policy, spector_eta::POLICY);
    println!(
        "Synthetic snapshot ages 0s, 90s, 119.999s, 120s: {:.3}, {:.3}, {:.3}, {:.3} seconds",
        total, half.raw.route.estimated_duration_s, last.raw.route.estimated_duration_s, base
    );
    Ok(())
}
#[test]
fn assignment_fix_deadlines_and_leg_are_exclusive() -> Result<()> {
    let (g, e) = prepared()?;
    let s = scope();
    let mut run = session(&g, &e, s)?;
    let a = estimate(&g, &e, &mut run, s, NOW, 200)?;
    for wrong in [
        Scope {
            tenant_id: Uuid::new_v4(),
            ..s
        },
        Scope {
            assignment_id: Uuid::new_v4(),
            ..s
        },
        Scope {
            trip_id: Uuid::new_v4(),
            ..s
        },
        Scope {
            vehicle_id: Uuid::new_v4(),
            ..s
        },
        Scope {
            route_revision: 2,
            ..s
        },
        Scope {
            trip_revision: 3,
            ..s
        },
        Scope {
            leg: Leg::Dropoff,
            ..s
        },
    ] {
        assert!(a.passenger_at(wrong, a.sample_id, NOW + 100).is_none());
        let l = loc(wrong, NOW + 1_000, X);
        assert!(matches!(
            run.update(&e, sample(&g, wrong, &l), |_, _| true),
            Err(LiveError::Scope)
        ));
    }
    assert!(a.passenger_at(s, a.sample_id, NOW + 99).is_none());
    assert!(a.passenger_at(s, Uuid::new_v4(), NOW + 100).is_none());
    assert!(a
        .passenger_at(s, a.sample_id, a.refresh_at_ms - 1)
        .is_some());
    assert!(a.passenger_at(s, a.sample_id, a.refresh_at_ms).is_none());
    let b = loc(s, NOW + 1_000, X);
    let mut u = sample(&g, s, &b);
    u.now_ms = b.record.fix.recorded_at_ms + FRESH_MS;
    assert!(matches!(
        run.update(&e, u, |_, _| true),
        Err(LiveError::Observation(fleet::Status::StaleFix))
    ));
    let recent = Scope {
        started_at_ms: NOW + 2000,
        ..s
    };
    assert!(matches!(
        session(&g, &e, recent)?.update(&e, sample(&g, recent, &b), |_, _| true),
        Err(LiveError::Scope)
    ));
    let mut skewed = loc(recent, NOW + 3000, X);
    skewed.record.received_at_ms = NOW + 500;
    let mut u = sample(&g, recent, &skewed);
    u.now_ms = NOW + 4_000;
    assert!(matches!(
        session(&g, &e, recent)?.update(&e, u, |_, _| true),
        Err(LiveError::Scope)
    ));
    Ok(())
}

#[test]
fn time_reversal_mismatches_bad_traffic_and_denials_cannot_advance_state() -> Result<()> {
    let (g, e) = prepared()?;
    let s = scope();
    let mut run = session(&g, &e, s)?;
    let l = loc(s, NOW, X);
    let mut update = sample(&g, s, &l);
    update.generation = Some(traffic(&g, NOW, 180)?);
    run.update(&e, update, |_, _| true)?;
    let mut changed = l.clone();
    changed.record.fix.accuracy_m = 4.;
    let mut u = sample(&g, s, &changed);
    u.now_ms = NOW + 300;
    assert!(matches!(
        run.update(&e, u, |_, _| true),
        Err(LiveError::OutOfOrder)
    ));
    let mut changed_match = sample(&g, s, &l);
    changed_match.driver.point.coordinate.lon += 0.00001;
    assert!(matches!(
        run.update(&e, changed_match, |_, _| true),
        Err(LiveError::OutOfOrder)
    ));
    for t in [NOW - 1, NOW] {
        let prev = loc(s, t, X);
        let mut u = sample(&g, s, &prev);
        u.now_ms = NOW + 1_000;
        assert!(matches!(
            run.update(&e, u, |_, _| true),
            Err(LiveError::OutOfOrder)
        ));
    }
    let newer = loc(s, NOW + 3000, X);
    let mut u = sample(&g, s, &newer);
    u.driver.sample_id = Uuid::new_v4();
    assert!(matches!(
        run.update(&e, u, |_, _| true),
        Err(LiveError::Observation(fleet::Status::SampleMismatch))
    ));
    let mut u = sample(&g, s, &newer);
    u.generation = Some(traffic(&g, NOW - 100, 180)?);
    assert!(matches!(
        run.update(&e, u, |_, _| true),
        Err(LiveError::OutOfOrder)
    ));
    for fault in 0..3 {
        let mut bad = traffic(&g, NOW + 3000, 180)?;
        match fault {
            0 => bad.observations.clear(),
            1 => bad.meta.graph_sha256 = "a".repeat(64),
            _ => bad.observations.values_mut().next().unwrap().speed_kmh = f64::NAN,
        }
        let mut u = sample(&g, s, &newer);
        u.generation = Some(bad);
        assert!(matches!(
            run.update(&e, u, |_, _| true),
            Err(LiveError::Routing(RouteEtaError::Estimate(
                EtaError::Internal
            )))
        ));
    }
    let mut u = sample(&g, s, &newer);
    u.generation = Some(traffic(&g, NOW + 3000, 80)?);
    assert!(matches!(
        run.update(&e, u, |_, _| false),
        Err(LiveError::Rejected)
    ));
    let ok = estimate(&g, &e, &mut run, s, NOW + 2000, 178)?;
    assert_eq!(ok.passenger_arrival_at_ms, Some(NOW + 180_000));
    Ok(())
}

#[test]
fn past_projection_or_zero_road_time_never_announces_arrival() -> Result<()> {
    let (g, e) = prepared()?;
    let s = scope();
    for (lon, age) in [(46.6705, 100), (X, 14_000)] {
        let l = loc(s, NOW, lon);
        let mut input = sample(&g, s, &l);
        input.now_ms = NOW + age;
        let mut run = e.live_session(s, request(&e, 46.6705, 46.6718), stops(&g))?;
        let r = run.update(&e, input, |_, _| true)?;
        assert_eq!(r.decision, Decision::NoCountdown);
        assert_eq!(r.passenger_arrival_at_ms, None);
    }
    Ok(())
}

#[test]
fn dropoff_requires_driver_offset_and_starts_at_measured_position() -> Result<()> {
    let (g, e) = prepared()?;
    let s = Scope {
        leg: Leg::Dropoff,
        ..scope()
    };
    let mut run = e.live_session(s, request(&e, 46.6705, 46.6718), stops(&g))?;
    let l = loc(s, NOW, 46.6711);
    let mut data = sample(&g, s, &l);
    data.driver.point = eastbound(&g, 101, 46.6715);
    assert!(matches!(
        run.update(&e, data, |_, _| true),
        Err(LiveError::Observation(fleet::Status::DriverOffsetExceeded))
    ));
    let mut data = sample(&g, s, &l);
    data.driver.point = eastbound(&g, 101, 46.6711);
    let r = run.update(&e, data, |p, next| {
        assert!(next.is_none());
        assert!(p.segments.iter().all(|seg| seg.osm_way == 101));
        true
    })?;
    assert_eq!(r.raw.route.requested_origin, l.record.fix.coordinate);
    assert!((70.0..72.0).contains(&r.raw.route.distance_m));
    assert_eq!(r.decision, Decision::NearTarget);
    Ok(())
}

#[test]
fn after_boarding_a_through_turn_restriction_survives_on_approach_to_b() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let cat = Catalog::new(tmp.path());
    cat.sync(
        &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../examples/journey/manifest.json"),
        true,
    )?;
    let graph = RoadGraph::new(build(
        &cat.open("saudi-journey-synthetic", Some("v1"))?,
        "osm",
        BuildLimits::default(),
    )?)?;
    let g = Arc::new(TrafficGraph::new(graph)?);
    let e = EtaEngine::new(g.clone())?;
    let s = Scope {
        leg: Leg::Dropoff,
        ..scope()
    };
    let mut run = e.live_session(
        s,
        request(&e, 46.6714, 46.6738),
        DirectedStops {
            pickup: eastbound(&g, 101, 46.6714),
            dropoff: eastbound(&g, 103, 46.6738),
            ..stops(&g)
        },
    )?;
    let l = loc(s, NOW, 46.6725);
    let mut u = sample(&g, s, &l);
    let history = [eastbound(&g, 101, 46.6715).edge_id];
    u.driver.point = eastbound(&g, 102, 46.6725);
    u.driver.preceding_edges = &history;
    assert!(matches!(
        run.update(&e, u, |_, _| true),
        Err(LiveError::Routing(RouteEtaError::Estimate(
            EtaError::NoRoute
        )))
    ));
    let mut without = sample(&g, s, &l);
    without.driver.point = eastbound(&g, 102, 46.6725);
    assert!(run.update(&e, without, |_, _| true).is_ok());
    Ok(())
}
