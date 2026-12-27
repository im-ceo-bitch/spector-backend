use super::live_cases::{loc, scope, session, traffic};
use super::*;
use spector_eta::live::{Decision, LiveError, Scope};
use spector_eta::tracking::{Duty, Sample, Status, TrackingError};

fn sample(s: Scope, index: u64, l: &Location) -> Sample<'_> {
    Sample {
        scope: s,
        sequence: index,
        location: l,
        now_ms: l.record.received_at_ms,
    }
}

fn oriented(s: Scope, time: i64, x: f64, angle: f64, speed: f64) -> Location {
    let mut l = loc(s, time, x);
    l.record.fix.heading_deg = Some(angle);
    l.record.fix.speed_mps = Some(speed);
    l
}

#[test]
fn ambiguous_two_way_direction_needs_displacement_or_a_reliable_course() -> Result<()> {
    let (_, engine) = prepared()?;
    let s = scope();
    for (start, end, direction) in [(46.67125, 46.67165, 90.), (46.67165, 46.67125, 270.)] {
        let mut tracker = engine.tracker(s, &[])?;
        let first = oriented(s, NOW, start, (direction + 180.) % 360., 0.);
        let a = tracker.observe(&engine, sample(s, 1, &first))?;
        assert_eq!(a.status(), Status::Ambiguous);
        assert!(a.matched_driver().is_none());
        let b = tracker.observe(&engine, sample(s, 2, &loc(s, NOW + 3000, end)))?;
        assert_eq!(b.status(), Status::Matched);
        assert!((b.road_bearing_deg().unwrap() - direction).abs() < 0.1);
        assert!(b.motion().is_some());
        let mut tracker = engine.tracker(s, &[])?;
        let measured = oriented(s, NOW, start, direction, 10.);
        let observed = tracker.observe(&engine, sample(s, 1, &measured))?;
        assert_eq!(observed.status(), Status::Acquired);
        assert_eq!(
            observed.matched_driver().unwrap().point.edge_id,
            b.matched_driver().unwrap().point.edge_id
        );
        assert!(observed.motion().is_none());
    }
    let mut t = engine.tracker(s, &[])?;
    let wrong = oriented(s, NOW, 46.67025, 270., 10.);
    assert_eq!(
        t.observe(&engine, sample(s, 1, &wrong))?.status(),
        Status::HeadingConflict
    );
    Ok(())
}

#[test]
fn allowed_reversal_preserves_the_turn_and_stationary_probes_do_not_suggest_a_loop() -> Result<()> {
    let (g, e) = prepared()?;
    let s = scope();
    let east = eastbound(&g, 101, 46.6717).edge_id;
    let west = g
        .graph()
        .artifact()
        .edges
        .iter()
        .position(|edge| {
            edge.osm_way == 101 && edge.direction == spector_road_graph::model::Direction::Reverse
        })
        .unwrap() as u32;
    // Relation 903 prohibits the turn at the east end only. An explicit
    // permission cannot override it. The west end has no corresponding ban.
    assert!(!g.graph().turn_allowed(east, west));
    assert!(g.graph().turn_allowed(west, east));
    let mut blocked = e.tracker(s, &[(east, west)])?;
    blocked.observe(&e, sample(s, 1, &oriented(s, NOW, 46.67172, 90., 10.)))?;
    let banned = blocked.observe(
        &e,
        sample(s, 2, &oriented(s, NOW + 4000, 46.67183, 270., 10.)),
    )?;
    assert_eq!(banned.status(), Status::NoTransition);
    assert!(banned.motion().is_none());
    for (permitted, speed, expected) in [
        (true, 10., Status::Matched),
        (false, 10., Status::NoTransition),
        (true, 3., Status::InconsistentMotion),
    ] {
        let perms = if permitted {
            vec![(west, east)]
        } else {
            vec![]
        };
        let mut t = e.tracker(s, &perms)?;
        let start = oriented(s, NOW, 46.67128, 270., speed);
        let end = oriented(s, NOW + 4_000, 46.67117, 90., speed);
        let a = t.observe(&e, sample(s, 1, &start))?;
        let b = t.observe(&e, sample(s, 2, &end))?;
        assert_eq!(b.status(), expected);
        if expected == Status::Matched {
            let m = b.motion().unwrap();
            assert_eq!(m.edges, [west, east]);
            assert!(m.geometry[1].distance_m(c(46.671, 24.7)) < 0.01);
            assert_eq!(b.matched_driver().unwrap().preceding_edges, &[west]);
            let chord = m.measured_from.distance_m(m.measured_to);
            println!(
                "Synthetic allowed reversal: {:.2}m road, {:.2}m chord",
                m.distance_m, chord
            );
            assert!(m.distance_m > chord * 3.);
            assert!(t
                .playback_after(a.cursor(), b.cursor(), NOW + 4_100)
                .is_some());
        } else {
            assert!(b.motion().is_none() && b.matched_driver().is_none());
        }
    }
    let mut t = e.tracker(s, &[])?;
    t.observe(&e, sample(s, 1, &oriented(s, NOW, 46.6702, 90., 0.)))?;
    let stopped = t.observe(&e, sample(s, 2, &oriented(s, NOW + 2000, 46.6707, 90., 0.)))?;
    assert_eq!(stopped.status(), Status::InconsistentMotion);
    Ok(())
}

#[test]
fn motion_is_a_bounded_historical_chain_and_coordinates_remain_untouched() -> Result<()> {
    let (_, e) = prepared()?;
    let s = scope();
    let mut t = e.tracker(s, &[])?;
    let mut seen = vec![];
    for step in 0..10 {
        let mut l = loc(s, NOW + step * 900, 46.6701 + step as f64 * 0.00008);
        l.record.fix.coordinate.lat += 0.00002;
        let o = t.observe(&e, sample(s, step as u64 + 1, &l))?;
        assert_eq!(o.location().record, l.record);
        if step > 0 {
            let m = o.motion().unwrap();
            assert_eq!(m.measured_to, l.record.fix.coordinate);
            assert!(m.measured_to.distance_m(*m.geometry.last().unwrap()) > 2.);
            assert!(o.offset_m().is_some_and(|d| (2.0..2.5).contains(&d)));
        }
        seen.push(o.cursor().clone());
    }
    let now = NOW + 8200;
    let end = &seen[9];
    assert!(t.playback_after(&seen[0], end, now).is_none());
    let chain = t.playback_after(&seen[1], end, now).unwrap();
    assert_eq!(chain.intervals.len(), tracking::MAX_INTERVALS);
    for pair in chain.intervals.windows(2) {
        assert_eq!(pair[0].to, pair[1].from);
        assert_eq!(pair[0].geometry.last(), pair[1].geometry.first());
    }
    assert!(t
        .playback_after(&seen[1], end, chain.valid_until_ms)
        .is_none());
    assert!(t.playback_after(&seen[1], end, now - 1).is_none());
    assert!(t.playback_after(&seen[1], &seen[8], now).is_none());
    let mut forged = seen[1].clone();
    forged.sample_id = Uuid::new_v4();
    assert!(t.playback_after(&forged, end, now).is_none());
    let mut another = e.tracker(
        Scope {
            assignment_id: Uuid::new_v4(),
            ..s
        },
        &[],
    )?;
    let other = Scope {
        assignment_id: Uuid::new_v4(),
        ..s
    };
    assert!(another
        .observe(&e, sample(other, 1, &loc(s, NOW, 46.6701)))
        .is_err());
    assert!(another.playback_after(&seen[1], end, now).is_none());
    Ok(())
}

#[test]
fn repeated_samples_gaps_and_impossible_observations_never_bridge() -> Result<()> {
    let (_, e) = prepared()?;
    let s = scope();
    let mut t = e.tracker(s, &[])?;
    let a = loc(s, NOW, 46.67010);
    let b = loc(s, NOW + 3000, 46.67030);
    let first = t.observe(&e, sample(s, 1, &a))?;
    let second = t.observe(&e, sample(s, 2, &b))?;
    let mut retry = sample(s, 2, &b);
    retry.now_ms += 100;
    let again = t.observe(&e, retry)?;
    assert_eq!(again.cursor(), second.cursor());
    assert_eq!(
        t.playback_after(first.cursor(), again.cursor(), retry.now_ms)
            .unwrap()
            .intervals
            .len(),
        1
    );
    let mut bad = b.clone();
    bad.record.fix.coordinate.lon += 0.00005;
    assert!(matches!(
        t.observe(
            &e,
            Sample {
                location: &bad,
                ..retry
            }
        ),
        Err(TrackingError::Sequence)
    ));
    assert!(matches!(
        t.observe(
            &e,
            Sample {
                sequence: 3,
                ..retry
            }
        ),
        Err(TrackingError::Sequence)
    ));
    assert!(matches!(
        t.observe(
            &e,
            Sample {
                location: &a,
                ..retry
            }
        ),
        Err(TrackingError::Sequence)
    ));
    let dropped = t.observe(&e, sample(s, 4, &loc(s, NOW + 5000, 46.6705)))?;
    assert_eq!(dropped.status(), Status::Gap);
    assert!(dropped.motion().is_none() && dropped.matched_driver().is_none());
    let next = t.observe(&e, sample(s, 5, &loc(s, NOW + 7000, 46.6707)))?;
    assert!(next.motion().is_some());
    assert!(t
        .playback_after(second.cursor(), next.cursor(), NOW + 7200)
        .is_none());
    let gap = t.observe(&e, sample(s, 6, &loc(s, NOW + 17_001, 46.6708)))?;
    assert_eq!(gap.status(), Status::Gap);
    let impossible = t.observe(&e, sample(s, 7, &loc(s, NOW + 17_601, 46.6701)))?;
    assert_eq!(impossible.status(), Status::NoTransition);
    assert!(impossible.motion().is_none() && impossible.matched_driver().is_none());
    Ok(())
}

#[test]
fn publication_never_accepts_stale_inaccurate_or_foreign_telemetry() -> Result<()> {
    let (_, e) = prepared()?;
    let s = scope();
    let mut t = e.tracker(s, &[])?;
    let l = loc(s, NOW, 46.6701);
    for changed in [
        Scope {
            tenant_id: Uuid::new_v4(),
            ..s
        },
        Scope {
            vehicle_id: Uuid::new_v4(),
            ..s
        },
        Scope {
            trip_revision: 3,
            ..s
        },
        Scope {
            route_revision: 4,
            ..s
        },
        Scope {
            leg: live::Leg::Dropoff,
            ..s
        },
    ] {
        assert!(matches!(
            t.observe(&e, sample(changed, 1, &l)),
            Err(TrackingError::Scope)
        ));
    }
    let mut early = l.clone();
    early.record.received_at_ms = NOW - 200;
    let recent = Scope {
        started_at_ms: NOW - 100,
        ..s
    };
    assert!(matches!(
        e.tracker(recent, &[])?.observe(
            &e,
            Sample {
                now_ms: NOW + 100,
                ..sample(recent, 1, &early)
            }
        ),
        Err(TrackingError::Scope)
    ));
    let mut stale = sample(s, 1, &l);
    stale.now_ms = NOW + FRESH_MS;
    assert!(matches!(
        t.observe(&e, stale),
        Err(TrackingError::Observation(fleet::Status::StaleFix))
    ));
    let mut invalid = l.clone();
    invalid.record.fix.accuracy_m = 26.;
    assert!(matches!(
        t.observe(&e, sample(s, 1, &invalid)),
        Err(TrackingError::Observation(fleet::Status::LowAccuracy))
    ));
    invalid.record.fix.accuracy_m = 18.;
    let limited = t.observe(&e, sample(s, 1, &invalid))?;
    assert!(limited.matched_driver().is_none() && limited.motion().is_none());
    assert_eq!(limited.status(), Status::LowAccuracy);
    let node = t.observe(&e, sample(s, 2, &loc(s, NOW + 3_000, 46.671)))?;
    assert_eq!(node.status(), Status::Junction);
    assert!(node.matched_driver().is_none());
    Ok(())
}

#[test]
fn latest_measurement_only_and_no_eta_confirmation_across_a_gap() -> Result<()> {
    let (g, e) = prepared()?;
    let s = scope();
    let mut t = e.tracker(s, &[])?;
    let mut eta = session(&g, &e, s)?;
    let x = 46.6702;
    let a = t.observe(&e, sample(s, 1, &loc(s, NOW, x)))?;
    let initial = t.update_eta(
        &e,
        a.cursor(),
        &mut eta,
        Some(traffic(&g, NOW, 420)?),
        NOW + 100,
        |_, _| true,
    )?;
    assert_eq!(initial.passenger_arrival_at_ms, Some(NOW + 420_000));
    let b = t.observe(&e, sample(s, 2, &loc(s, NOW + 3000, x)))?;
    assert_eq!(b.status(), Status::BelowResolution);
    let pending = t.update_eta(
        &e,
        b.cursor(),
        &mut eta,
        Some(traffic(&g, NOW + 3000, 60)?),
        NOW + 3100,
        |_, _| true,
    )?;
    assert_eq!(pending.decision, Decision::AwaitingConfirmation);
    let gap = t.observe(&e, sample(s, 4, &loc(s, NOW + 6000, x)))?;
    assert!(matches!(
        t.update_eta(&e, b.cursor(), &mut eta, None, NOW + 6100, |_, _| true),
        Err(LiveError::OutOfOrder)
    ));
    assert!(matches!(
        t.update_eta(&e, gap.cursor(), &mut eta, None, NOW + 6100, |_, _| true),
        Err(LiveError::Observation(fleet::Status::MissingMatch))
    ));
    let fresh = t.observe(&e, sample(s, 5, &loc(s, NOW + 9000, x)))?;
    let reset = t.update_eta(
        &e,
        fresh.cursor(),
        &mut eta,
        Some(traffic(&g, NOW + 9000, 54)?),
        NOW + 9100,
        |_, _| true,
    )?;
    assert_eq!(reset.decision, Decision::Initial);
    assert_eq!(reset.sample_id, fresh.cursor().sample_id);
    let mut changed = session(
        &g,
        &e,
        Scope {
            assignment_id: Uuid::new_v4(),
            ..s
        },
    )?;
    assert!(matches!(
        t.update_eta(
            &e,
            fresh.cursor(),
            &mut changed,
            None,
            NOW + 9100,
            |_, _| true
        ),
        Err(LiveError::Scope)
    ));
    Ok(())
}

#[test]
fn duty_match_feeds_existing_candidate_matrix_without_a_trip_or_motion_access() -> Result<()> {
    let (g, e) = prepared()?;
    let s = scope();
    let duty = Duty {
        tenant_id: s.tenant_id,
        session_id: Uuid::new_v4(),
        session_revision: 1,
        vehicle_id: s.vehicle_id,
        started_at_ms: NOW - 1000,
    };
    let mut t = e.duty_tracker(duty, &[])?;
    let a = loc(s, NOW, 46.6701);
    let b = loc(s, NOW + 2000, 46.6703);
    for (i, l) in [(1, &a), (2, &b)] {
        t.observe(
            &e,
            Sample {
                scope: duty,
                sequence: i,
                location: l,
                now_ms: l.record.received_at_ms,
            },
        )?;
    }
    let now = NOW + 2200;
    let id = b.record.fix.sample_id;
    assert!(t.candidate(duty, a.record.fix.sample_id, now).is_err());
    assert!(t
        .candidate(
            Duty {
                session_revision: 2,
                ..duty
            },
            id,
            now
        )
        .is_err());
    assert!(t.candidate(duty, id, NOW + 2000 + FRESH_MS).is_err());
    let req = request(&e, 46.6705, 46.6718);
    let selected = DirectedStops {
        priority: spector_routing::model::JourneyPriority::PickupFirst,
        ..stops(&g)
    };
    let candidates = [t.candidate(duty, id, now)?];
    let order = fleet::Order {
        order_id: s.trip_id,
        request: &req,
        stops: selected,
        candidates: &candidates,
    };
    let result = e.directed_fleet(&[order], None, now, |_| true)?;
    let slot = &result.rows[0].slots[0];
    assert_eq!(slot.sample_id, Some(id));
    assert_eq!(slot.status, fleet::Status::Quoted);
    let meters = result.rows[0].batch.quotes[0]
        .as_ref()
        .unwrap()
        .pickup_distance_m;
    assert!((20.0..20.5).contains(&meters));
    let mut passenger = e.tracker(s, &[])?;
    let after = passenger.observe(&e, sample(s, 1, &b))?;
    assert!(after.motion().is_none());
    Ok(())
}

#[test]
fn no_animated_backwards_jitter_and_no_overlong_playback() -> Result<()> {
    let (_, e) = prepared()?;
    let s = scope();
    let mut tracker = e.tracker(s, &[])?;
    let a = loc(s, NOW, 46.6704);
    let b = loc(s, NOW + 1500, 46.67038);
    let d = loc(s, NOW + 3500, 46.67080);
    tracker.observe(&e, sample(s, 1, &a))?;
    let wobble = tracker.observe(&e, sample(s, 2, &b))?;
    assert_eq!(wobble.status(), Status::BelowResolution);
    assert!(wobble.motion().is_none());
    let recovered = tracker.observe(&e, sample(s, 3, &d))?;
    let m = recovered.motion().unwrap();
    assert!(
        m.geometry
            .first()
            .unwrap()
            .distance_m(b.record.fix.coordinate)
            < 0.01
    );
    let mut tracker = e.tracker(s, &[])?;
    let first = tracker.observe(&e, sample(s, 1, &oriented(s, NOW, 46.6701, 90., 20.)))?;
    let final_point = tracker.observe(
        &e,
        sample(s, 2, &oriented(s, NOW + 9000, 46.6718, 90., 20.)),
    )?;
    assert!(final_point.motion().unwrap().distance_m > 150.);
    assert!(tracker
        .playback_after(first.cursor(), final_point.cursor(), NOW + 9100)
        .is_none());
    assert!(final_point.matched_driver().is_some());
    Ok(())
}

#[test]
fn overlapping_levels_and_dense_roads_withhold_projection_even_with_heading() -> Result<()> {
    let (g, base) = prepared()?;
    let s = scope();
    for (extra, expected) in [(1, Status::Ambiguous), (8, Status::OverBudget)] {
        let mut a = g.graph().artifact().clone();
        // Independent synthetic decks, exact same plan view, no shared nodes.
        let road = a.edges[eastbound(&g, 100, 46.6703).edge_id as usize].clone();
        for i in 0..extra {
            let mut elevated = road.clone();
            elevated.osm_way = 8000 + i;
            elevated.bridge = true;
            elevated.from = a.nodes.len() as u32;
            elevated.to = elevated.from + 1;
            for (j, index) in [road.from, road.to].iter().enumerate() {
                let mut node = a.nodes[*index as usize].clone();
                node.osm_id = 8000 + 2 * i + j as i64;
                a.nodes.push(node);
            }
            a.edges.push(elevated);
            a.stats.nodes += 2;
            a.stats.directed_edges += 1;
            a.stats.weak_components += 1;
        }
        let e = EtaEngine::new(Arc::new(TrafficGraph::new(RoadGraph::new(a)?)?))?;
        let mut t = e.tracker(s, &[])?;
        for (n, x) in [(1, 46.6702), (2, 46.6706)] {
            let l = oriented(s, NOW + 4000 * n, x, 90., 10.);
            let o = t.observe(&e, sample(s, n as u64, &l))?;
            assert_eq!(o.status(), expected);
            assert!(o.matched_driver().is_none() && o.motion().is_none());
            assert!(matches!(
                t.observe(&base, sample(s, n as u64, &l)),
                Err(TrackingError::Scope)
            ));
        }
    }
    Ok(())
}
