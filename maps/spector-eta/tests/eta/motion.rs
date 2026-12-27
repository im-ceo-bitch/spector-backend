//! Synthetic, one-way GPS replays. Both branches join the same road, but
//! only the northern branch permits the subsequent turn from 102 to 103.
use super::*;
use spector_eta::{
    live::{Leg, Scope},
    tracking::{Sample, Status},
};

fn junction() -> Result<(Arc<TrafficGraph>, EtaEngine, Scope)> {
    let temp = tempfile::tempdir()?;
    let catalog = Catalog::new(temp.path());
    catalog.sync(
        &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../examples/journey/manifest.json"),
        true,
    )?;
    let graph = Arc::new(TrafficGraph::new(RoadGraph::new(build(
        &catalog.open("saudi-journey-synthetic", Some("v1"))?,
        "osm",
        BuildLimits::default(),
    )?)?)?);
    let engine = EtaEngine::new(graph.clone())?;
    let scope = Scope {
        tenant_id: Uuid::new_v4(),
        trip_id: Uuid::new_v4(),
        assignment_id: Uuid::new_v4(),
        vehicle_id: Uuid::new_v4(),
        trip_revision: 2,
        route_revision: 1,
        started_at_ms: NOW - 1000,
        leg: Leg::Pickup,
    };
    Ok((graph, engine, scope))
}

fn fixes(scope: Scope, samples: &[(i64, Coordinate)]) -> Vec<Location> {
    fixes_ms(
        scope,
        samples
            .iter()
            .map(|&(seconds, point)| (seconds * 1000, point)),
    )
}

fn fixes_ms(scope: Scope, samples: impl IntoIterator<Item = (i64, Coordinate)>) -> Vec<Location> {
    let mut locations: Vec<Location> = Vec::new();
    for (offset_ms, coordinate) in samples {
        let recorded_at_ms = NOW + offset_ms;
        let received_at_ms = recorded_at_ms + 100;
        let r = classify(
            scope.vehicle_id,
            Fix {
                sample_id: Uuid::new_v4(),
                recorded_at_ms,
                coordinate,
                accuracy_m: 3.,
                speed_mps: None,
                heading_deg: None,
            },
            received_at_ms,
            locations.last().map(|l| &l.record),
        );
        assert_eq!(r.disposition, Disposition::Published);
        locations.push(Location::at(r, received_at_ms));
    }
    locations
}

#[test]
fn observed_turns_keep_the_bend_and_a_legal_continuation() -> Result<()> {
    let (graph, engine, scope) = junction()?;
    let mut tracker = engine.tracker(scope, &[])?;
    // Each pair straddles a different node, including the tip of the bend.
    let points = [
        (0, c(46.67065, 24.70000)),
        (6, c(46.67125, 24.70030)),
        (12, c(46.67175, 24.70030)),
        (18, c(46.67225, 24.70000)),
        (26, c(46.67330, 24.70000)),
    ];
    let junctions = [
        c(46.671, 24.7),
        c(46.6715, 24.7006),
        c(46.672, 24.7),
        c(46.673, 24.7),
    ];
    let ways = [100, 104, 104, 102, 103];
    let mut total = 0.;
    let mut history = Vec::new();
    for (i, location) in fixes(scope, &points).iter().enumerate() {
        let observation = tracker.observe(
            &engine,
            Sample {
                scope,
                sequence: i as u64 + 1,
                location,
                now_ms: location.record.received_at_ms,
            },
        )?;
        if i == 0 {
            assert!(observation.motion().is_none());
            continue;
        }
        let motion = observation
            .motion()
            .unwrap_or_else(|| panic!("missing arc {i} ({:?})", observation.status()));
        assert_eq!(motion.geometry.len(), 3);
        assert_eq!(motion.edges.len(), 2);
        for (&id, &way) in motion.edges.iter().zip(&ways[i - 1..=i]) {
            assert_eq!(graph.graph().edge(id).unwrap().osm_way, way);
        }
        let expected = [points[i - 1].1, junctions[i - 1], points[i].1];
        for (actual, target) in motion.geometry.iter().zip(expected) {
            assert!(actual.distance_m(target) < 0.01);
        }
        let distance = expected[0].distance_m(expected[1]) + expected[1].distance_m(expected[2]);
        assert!((distance - motion.distance_m).abs() < 0.01);
        if i == 2 {
            let chord = expected[0].distance_m(expected[2]);
            assert!(motion.distance_m > chord + 30.);
            println!(
                "Synthetic bend on 104, {:.2} m along the road vs {:.2} m between GPS fixes",
                motion.distance_m, chord
            );
        }
        history.push(motion.edges[0]);
        let matched = observation.matched_driver().expect("legal directed road");
        assert_eq!(matched.sample_id, location.record.fix.sample_id);
        assert_eq!(matched.point.edge_id, motion.edges[1]);
        assert_eq!(matched.preceding_edges, history.as_slice());
        total += motion.distance_m;
    }
    println!("Synthetic approach 100→104→102→103: four matched intervals, {total:.2} m");
    Ok(())
}

#[test]
fn via_way_restriction_survives_repeated_observations_on_the_middle_way() -> Result<()> {
    let (graph, engine, scope) = junction()?;
    let mut tracker = engine.tracker(scope, &[])?;
    let locations = fixes(
        scope,
        &[
            (0, c(46.67135, 24.7)),
            (6, c(46.67225, 24.7)),
            (10, c(46.67265, 24.7)),
            (15, c(46.6733, 24.7)),
        ],
    );
    for (i, location) in locations.iter().enumerate() {
        let obs = tracker.observe(
            &engine,
            Sample {
                scope,
                sequence: i as u64 + 1,
                location,
                now_ms: location.record.received_at_ms,
            },
        )?;
        match i {
            0 => assert!(obs.motion().is_none()),
            1 | 2 => {
                let matched = obs.matched_driver().expect("102 is reachable");
                assert_eq!(
                    matched.preceding_edges,
                    &[eastbound(&graph, 101, 46.67135).edge_id]
                );
                assert_eq!(
                    matched.point.edge_id,
                    eastbound(&graph, 102, 46.67225).edge_id
                );
                assert!(obs.motion().is_some());
            }
            _ => {
                assert!(obs.motion().is_none());
                assert!(obs.matched_driver().is_none());
                println!("Synthetic prohibited 101→102→103: {:?}", obs.status());
            }
        }
    }
    Ok(())
}

#[test]
fn two_legal_branches_do_not_become_an_observed_shortcut() -> Result<()> {
    let (_, engine, scope) = junction()?;
    let mut tracker = engine.tracker(scope, &[])?;
    // At this interval both the 101 shortcut and the longer 104 detour fit.
    // No intermediate fix reveals which was taken. The histories also differ
    // in whether continuing from 102 to 103 would be permitted.
    let locations = fixes(scope, &[(0, c(46.6706, 24.7)), (9, c(46.6724, 24.7))]);
    for (i, location) in locations.iter().enumerate() {
        let obs = tracker.observe(
            &engine,
            Sample {
                scope,
                sequence: i as u64 + 1,
                location,
                now_ms: location.record.received_at_ms,
            },
        )?;
        assert!(obs.motion().is_none());
        if i == 1 {
            assert!(obs.matched_driver().is_none());
            println!(
                "Synthetic unobserved fork at 100, both routes to 102 fit: {:?}",
                obs.status()
            );
        }
    }
    Ok(())
}

#[test]
fn endpoint_uncertainty_can_make_a_second_branch_plausible() -> Result<()> {
    let (_, engine, scope) = junction()?;
    let mut tracker = engine.tracker(scope, &[])?;
    let start = c(46.6706, 24.7);
    let fork = c(46.671, 24.7);
    let bend = c(46.6715, 24.7006);
    let merge = c(46.672, 24.7);
    let end = c(46.6724, 24.7);
    let shared = start.distance_m(fork) + merge.distance_m(end);
    let shortcut = shared + fork.distance_m(merge);
    let detour = shared + fork.distance_m(bend) + bend.distance_m(merge);
    // Put the strict 45 m/s reach bound about 3 m below the longer path.
    // A 3 m uncertainty at each endpoint leaves both alternatives in play.
    let dt = ((detour - 3.) * 1000. / 45.).round() as i64;
    let limit = 45. * dt as f64 / 1000.;
    assert!(shortcut < limit && limit < detour && detour < limit + 6.);
    let locations = fixes_ms(scope, [(0, start), (dt, end)]);
    let mut feed = |i: usize| {
        tracker.observe(
            &engine,
            Sample {
                scope,
                sequence: i as u64 + 1,
                location: &locations[i],
                now_ms: locations[i].record.received_at_ms,
            },
        )
    };
    let _first = feed(0)?;
    let latest = feed(1)?;
    assert_eq!(latest.status(), Status::Ambiguous);
    assert!(latest.motion().is_none() && latest.matched_driver().is_none());
    println!("Synthetic fork in {dt} ms. The {detour:.2} m branch exceeds {limit:.2} m but fits with 6 m of GPS uncertainty.");
    Ok(())
}

#[test]
fn playback_uses_the_bend_only_between_its_two_observation_times() -> Result<()> {
    let (_, engine, scope) = junction()?;
    let mut tracker = engine.tracker(scope, &[])?;
    let locations = fixes(
        scope,
        &[(0, c(46.67125, 24.70030)), (6, c(46.67175, 24.70030))],
    );
    let frame = |i: usize| Sample {
        scope,
        sequence: i as u64 + 1,
        location: &locations[i],
        now_ms: locations[i].record.received_at_ms,
    };
    let previous = tracker.observe(&engine, frame(0))?;
    let current = tracker.observe(&engine, frame(1))?;
    let playback = tracker
        .playback_after(
            previous.cursor(),
            current.cursor(),
            locations[1].record.received_at_ms,
        )
        .expect("the complete bend is available from the previous sample");
    assert_eq!(playback.intervals.len(), 1);
    let arc = playback.intervals[0];
    assert_eq!(&arc.from, previous.cursor());
    assert_eq!(&arc.to, current.cursor());
    let mid = arc.display_at(NOW + 3000).unwrap().projected;
    assert!(mid.distance_m(c(46.6715, 24.7006)) < 0.1);
    assert!(mid.distance_m(c(46.6715, 24.7003)) > 30.);
    assert!(arc.display_at(NOW - 1).is_none());
    assert!(arc.display_at(NOW + 6001).is_none());
    Ok(())
}

#[test]
fn missing_sequence_before_a_restricted_edge_does_not_reconstruct_history() -> Result<()> {
    let (_, engine, scope) = junction()?;
    let mut tracker = engine.tracker(scope, &[])?;
    let locations = fixes(
        scope,
        &[
            (0, c(46.67135, 24.7)),
            (6, c(46.67225, 24.7)),
            (10, c(46.67265, 24.7)),
        ],
    );
    for (i, sequence) in [1, 3, 4].into_iter().enumerate() {
        let obs = tracker.observe(
            &engine,
            Sample {
                scope,
                sequence,
                location: &locations[i],
                now_ms: locations[i].record.received_at_ms,
            },
        )?;
        if i > 0 {
            assert!(obs.motion().is_none());
            assert!(obs.matched_driver().is_none());
            assert_eq!(
                obs.status(),
                if i == 1 {
                    Status::Gap
                } else {
                    Status::MissingHistory
                }
            );
        }
    }
    Ok(())
}

fn event<S>(scope: S, sequence: u64, location: &Location) -> Sample<'_, S> {
    Sample {
        scope,
        sequence,
        location,
        now_ms: location.record.received_at_ms,
    }
}

fn boarded(scope: Scope, at: i64) -> Scope {
    Scope {
        trip_revision: scope.trip_revision + 1,
        started_at_ms: at,
        leg: Leg::Dropoff,
        ..scope
    }
}

fn after_boarding(g: &TrafficGraph, engine: &EtaEngine, scope: Scope) -> Result<live::Session> {
    Ok(engine.live_session(
        scope,
        request(engine, 46.67245, 46.6738),
        DirectedStops {
            graph_sha256: g.sha(),
            pickup: eastbound(g, 102, 46.67245),
            dropoff: eastbound(g, 103, 46.6738),
            priority: spector_routing::model::JourneyPriority::PickupFirst,
            permitted_reversals: &[],
        },
    )?)
}

#[test]
fn handoffs_preserve_the_legal_approach_without_exposing_prior_observations() -> Result<()> {
    let (g, e, base) = junction()?;
    let duty = tracking::Duty {
        tenant_id: base.tenant_id,
        session_id: Uuid::new_v4(),
        session_revision: 1,
        vehicle_id: base.vehicle_id,
        started_at_ms: base.started_at_ms,
    };
    let mut shift = e.duty_tracker(duty, &[])?;
    let fixes = fixes(
        base,
        &[
            (0, c(46.67065, 24.7)),
            (6, c(46.67125, 24.7003)),
            (12, c(46.67175, 24.7003)),
            (18, c(46.67225, 24.7)),
            (21, c(46.67245, 24.7)),
            (24, c(46.67265, 24.7)),
            (29, c(46.6733, 24.7)),
        ],
    );
    for (i, l) in fixes[..4].iter().enumerate() {
        shift.observe(&e, event(duty, 10 + i as u64, l))?;
    }
    let s = Scope {
        started_at_ms: NOW + 19_000,
        ..base
    };
    let first = event(s, 1, &fixes[4]);
    let last_id = fixes[3].record.fix.sample_id;
    let wrong_duty = tracking::Duty {
        session_revision: 2,
        ..duty
    };
    assert!(shift.assign(&e, wrong_duty, last_id, first, &[]).is_err());
    assert!(shift
        .assign(&e, duty, fixes[2].record.fix.sample_id, first, &[])
        .is_err());
    let (pickup, at_a) = shift.assign(&e, duty, last_id, first, &[])?;
    assert_eq!(at_a.cursor().sequence, 1);
    assert_eq!(at_a.location().record, fixes[4].record);
    assert!(at_a.motion().is_none());
    let history = at_a.matched_driver().unwrap().preceding_edges;
    assert_eq!(
        history
            .iter()
            .map(|&id| g.graph().edge(id).unwrap().osm_way)
            .collect::<Vec<_>>(),
        [100, 104, 104]
    );

    let ride = boarded(s, NOW + 22_000);
    let first = event(ride, 1, &fixes[5]);
    let isolated = e.tracker(ride, &[])?.observe(&e, first)?;
    assert_eq!(isolated.status(), Status::MissingHistory);
    let (mut moving, a) = pickup.board(&e, at_a.cursor(), first, &[])?;
    assert_eq!(a.scope(), Some(ride));
    assert_eq!(a.cursor().sequence, 1);
    assert_eq!(a.matched_driver().unwrap().preceding_edges, history);
    assert_eq!(a.location().record, fixes[5].record);
    assert!(a.motion().is_none());
    let mut session = after_boarding(&g, &e, ride)?;
    let eta = moving.update_eta(&e, a.cursor(), &mut session, None, first.now_ms, |_, _| {
        true
    })?;
    assert_eq!(eta.sample_id, fixes[5].record.fix.sample_id);
    assert_eq!(
        eta.raw.route.requested_origin,
        fixes[5].record.fix.coordinate
    );
    assert!(eta
        .passenger_at(ride, a.cursor().sample_id, first.now_ms)
        .is_some());
    let b = moving.observe(&e, event(ride, 2, &fixes[6]))?;
    let now = fixes[6].record.received_at_ms;
    assert!(moving
        .playback_after(at_a.cursor(), b.cursor(), now)
        .is_none());
    let chain = moving.playback_after(a.cursor(), b.cursor(), now).unwrap();
    assert_eq!(chain.intervals.len(), 1);
    assert_eq!(
        chain.intervals[0].measured_from,
        fixes[5].record.fix.coordinate
    );
    Ok(())
}

#[test]
fn boarding_cannot_clear_an_active_turn_restriction() -> Result<()> {
    let (g, e, s) = junction()?;
    let mut tracker = e.tracker(s, &[])?;
    let fixes = fixes(
        s,
        &[
            (0, c(46.67135, 24.7)),
            (6, c(46.67245, 24.7)),
            (9, c(46.67265, 24.7)),
            (14, c(46.6733, 24.7)),
        ],
    );
    tracker.observe(&e, event(s, 1, &fixes[0]))?;
    let pickup = tracker.observe(&e, event(s, 2, &fixes[1]))?;
    let ride = boarded(s, NOW + 7_000);
    let first = event(ride, 1, &fixes[2]);
    let (mut moving, a) = tracker.board(&e, pickup.cursor(), first, &[])?;
    assert_eq!(
        a.matched_driver().unwrap().preceding_edges,
        &[eastbound(&g, 101, 46.67135).edge_id]
    );
    let mut session = after_boarding(&g, &e, ride)?;
    assert!(matches!(
        moving.update_eta(&e, a.cursor(), &mut session, None, first.now_ms, |_, _| {
            true
        }),
        Err(live::LiveError::Routing(RouteEtaError::Estimate(
            EtaError::NoRoute
        )))
    ));
    let b = moving.observe(&e, event(ride, 2, &fixes[3]))?;
    assert_eq!(b.status(), Status::NoTransition);
    assert!(b.matched_driver().is_none() && b.motion().is_none());
    // A transition directly to the prohibited street also stays blocked.
    let (_, blocked) = tracker.board(&e, pickup.cursor(), event(ride, 1, &fixes[3]), &[])?;
    assert_eq!(blocked.status(), Status::NoTransition);
    assert!(blocked.matched_driver().is_none() && blocked.motion().is_none());
    Ok(())
}

#[test]
fn handoffs_reject_unknown_history_gaps_and_identity_changes() -> Result<()> {
    let (_, e, s) = junction()?;
    let (_, other_engine) = prepared()?;
    let fixes = fixes(
        s,
        &[
            (0, c(46.67135, 24.7)),
            (6, c(46.67245, 24.7)),
            (9, c(46.67265, 24.7)),
            (17, c(46.6727, 24.7)),
        ],
    );
    let mut tracker = e.tracker(s, &[])?;
    let old = tracker.observe(&e, event(s, 1, &fixes[0]))?;
    let at_a = tracker.observe(&e, event(s, 2, &fixes[1]))?;
    let ride = boarded(s, NOW + 7_000);
    let first = event(ride, 1, &fixes[2]);
    let board = |input| tracker.board(&e, at_a.cursor(), input, &[]);
    for scope in [
        Scope {
            tenant_id: Uuid::new_v4(),
            ..ride
        },
        Scope {
            vehicle_id: Uuid::new_v4(),
            ..ride
        },
        Scope {
            assignment_id: Uuid::new_v4(),
            ..ride
        },
        Scope {
            trip_id: Uuid::new_v4(),
            ..ride
        },
        Scope {
            trip_revision: s.trip_revision,
            ..ride
        },
        Scope {
            route_revision: s.route_revision + 1,
            ..ride
        },
        Scope {
            started_at_ms: NOW + 6050,
            ..ride
        },
        Scope {
            started_at_ms: NOW + 9050,
            ..ride
        },
        Scope {
            leg: Leg::Pickup,
            ..ride
        },
    ] {
        assert!(board(Sample { scope, ..first }).is_err());
    }
    assert!(tracker
        .board(&other_engine, at_a.cursor(), first, &[])
        .is_err());
    assert!(tracker.board(&e, old.cursor(), first, &[]).is_err());
    assert!(tracker.board(&e, at_a.cursor(), first, &[(0, 1)]).is_err());
    assert!(board(Sample {
        sequence: 2,
        ..first
    })
    .is_err());
    assert!(board(Sample {
        now_ms: NOW + 6000 + FRESH_MS,
        ..first
    })
    .is_err());
    assert!(board(event(ride, 1, &fixes[3])).is_err());
    let mut duplicate = fixes[2].clone();
    duplicate.record.fix.sample_id = at_a.cursor().sample_id;
    assert!(board(event(ride, 1, &duplicate)).is_err());
    let mut missing = e.tracker(s, &[])?;
    let last = missing.observe(&e, event(s, 1, &fixes[1]))?;
    assert_eq!(last.status(), Status::MissingHistory);
    assert!(missing.board(&e, last.cursor(), first, &[]).is_err());
    assert!(board(first).is_ok());
    Ok(())
}
