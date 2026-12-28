//! Directed taxi journeys. The synthetic fork has exactly two possible
//! approaches, so the optimum can also be checked by exhaustive comparison.
use super::*;
use spector_road_graph::model::PathRestriction;
use spector_routing::model::{DirectedPoint, JourneyPolicy, JourneyPriority, JourneyRequest};

fn pin(edge_id: u32, lon: f64) -> DirectedPoint {
    DirectedPoint {
        coordinate: c(lon, 24.700),
        edge_id,
    }
}

fn journey(g: &RoadGraph) -> JourneyRequest<'_> {
    JourneyRequest {
        graph_sha256: g.fingerprint(),
        driver: Some(pin(0, 46.6705)),
        pickup: pin(2, 46.6725),
        dropoff: pin(3, 46.6735),
        preceding_edges: &[],
    }
}

// The direct approach enters edge 2 from 1 and cannot turn into 3. The
// longer approach via 4 and 5 is exempt. Edge 6 optionally leads back to
// the junction, in which case the direct approach has a legal, slower exit.
pub(super) fn fork(only: bool, return_loop: bool) -> Result<RoadGraph> {
    let mut points = vec![
        c(46.670, 24.700),
        c(46.671, 24.700),
        c(46.672, 24.700),
        c(46.673, 24.700),
        c(46.674, 24.700),
        c(46.6715, 24.7006),
        c(46.673, 24.701),
    ];
    let mut roads = vec![
        e(0, 1, 100, 20., false),
        e(1, 2, 101, 20., false),
        e(2, 3, 102, 20., false),
        e(3, 4, 103, 20., false),
        e(1, 5, 104, 20., true),
        e(5, 2, 105, 20., false),
        e(3, 6, 106, 20., false),
    ];
    if return_loop {
        points.push(c(46.674, 24.701));
        roads.extend([e(6, 7, 107, 20., false), e(7, 3, 108, 20., false)]);
    }
    let mut a = graph(&points, &roads, &[])?.artifact().clone();
    a.path_restrictions.push(PathRestriction {
        edges: vec![1, 2, if only { 6 } else { 3 }],
        only,
    });
    a.stats.path_restrictions = 1;
    RoadGraph::new(a)
}

#[test]
fn joint_search_recovers_from_a_dead_end_for_no_and_only_restrictions() -> Result<()> {
    for only in [false, true] {
        let g = fork(only, false)?;
        let r = Router::new(&g)?;
        let q = journey(&g);
        let limits = SearchLimits::default();
        let first = req(q.driver.unwrap().coordinate, q.pickup.coordinate);
        let second = req(q.pickup.coordinate, q.dropoff.coordinate);
        assert_eq!(ids(&r.route(first)?), [0, 1, 2]);
        assert!(matches!(
            r.route_pair(first, second, limits, None),
            Err(RouteError::NoRoute)
        ));

        let result = r.directed_journey(q, JourneyPolicy::default(), limits, None)?;
        let approach = result.approach.unwrap();
        let trip = result.trip;
        assert_route(&approach, &g);
        assert_route(&trip, &g);
        assert_eq!(ids(&approach), [0, 4, 5, 2]);
        assert_eq!(ids(&trip), [2, 3]);
        assert_eq!(approach.geometry.last(), trip.geometry.first());
        assert_eq!(
            approach.segments.last().unwrap().to_fraction,
            trip.segments[0].from_fraction
        );
        let fastest_feasible = r.directed_journey(
            q,
            JourneyPolicy {
                priority: JourneyPriority::PickupFirst,
                ..Default::default()
            },
            limits,
            None,
        )?;
        assert_eq!(ids(&fastest_feasible.approach.unwrap()), [0, 4, 5, 2]);
        let free = JourneyPolicy {
            avoid_tolls: true,
            ..Default::default()
        };
        assert!(matches!(
            r.directed_journey(q, free, limits, None),
            Err(RouteError::NoRoute)
        ));
    }
    Ok(())
}

#[test]
fn joint_cost_compares_both_legs_and_responds_to_graph_bound_speeds() -> Result<()> {
    let g = fork(false, true)?;
    let r = Router::new(&g)?;
    let q = journey(&g);
    let limits = SearchLimits::default();
    let policy = JourneyPolicy::default();
    let (first, second) = r.route_pair(
        req(q.driver.unwrap().coordinate, q.pickup.coordinate),
        req(q.pickup.coordinate, q.dropoff.coordinate),
        limits,
        None,
    )?;
    assert_eq!(ids(&first), [0, 1, 2]);
    assert_eq!(ids(&second), [2, 6, 7, 8, 3]);
    let result = r.directed_journey(q, policy, limits, None)?;
    let a = result.approach.unwrap();
    assert_eq!(ids(&a), [0, 4, 5, 2]);
    assert_eq!(ids(&result.trip), [2, 3]);
    assert!(a.distance_m > first.distance_m);
    let early = r.directed_journey(
        q,
        JourneyPolicy {
            priority: JourneyPriority::PickupFirst,
            ..policy
        },
        limits,
        None,
    )?;
    let before = early.approach.unwrap();
    assert_eq!(ids(&before), [0, 1, 2]);
    assert_eq!(ids(&early.trip), [2, 6, 7, 8, 3]);
    println!(
        "Synthetic pickup first / total, seconds before A {:.2} / {:.2}, after A {:.2} / {:.2}",
        before.estimated_duration_s,
        a.estimated_duration_s,
        early.trip.estimated_duration_s,
        result.trip.estimated_duration_s
    );
    let old = first.distance_m + second.distance_m;
    let new = a.distance_m + result.trip.distance_m;
    assert!(new < old);
    println!("Synthetic total road distance: greedy {old:.2} m, joint {new:.2} m");

    let overlay = r.speed_overlay(g.fingerprint(), [(4, 1.)].into())?;
    let fast = r.directed_journey(q, policy, limits, Some(&overlay))?;
    let short = r.directed_journey(
        q,
        JourneyPolicy {
            objective: Objective::Shortest,
            ..policy
        },
        limits,
        Some(&overlay),
    )?;
    let (fa, sa) = (fast.approach.unwrap(), short.approach.unwrap());
    assert_eq!(ids(&fa), [0, 1, 2]);
    assert_eq!(ids(&fast.trip), [2, 6, 7, 8, 3]);
    assert_eq!(ids(&sa), [0, 4, 5, 2]);
    assert_eq!(ids(&short.trip), [2, 3]);
    assert!(
        fa.estimated_duration_s + fast.trip.estimated_duration_s
            < sa.estimated_duration_s + short.trip.estimated_duration_s
    );
    Ok(())
}

#[test]
fn exact_reversal_permission_shortens_approach_but_cannot_lift_a_turn_ban() -> Result<()> {
    let points = [
        c(46.670, 24.700),
        c(46.671, 24.700),
        c(46.672, 24.700),
        c(46.671, 24.701),
    ];
    let mut reverse = e(1, 0, 200, 20., false);
    reverse.direction = Direction::Reverse;
    let roads = [
        e(0, 1, 200, 20., false),
        reverse,
        e(1, 2, 201, 20., false),
        e(2, 3, 202, 20., false),
        e(3, 1, 203, 20., false),
    ];
    let bypass = [0, 2, 3, 4, 1];
    for banned in [false, true] {
        let g = graph(&points, &roads, if banned { &[(0, 1)] } else { &[] })?;
        let r = Router::new(&g)?;
        let q = JourneyRequest {
            pickup: pin(1, 46.67075),
            dropoff: pin(1, 46.67025),
            ..journey(&g)
        };
        let route = |permitted_reversals: &[(u32, u32)]| {
            r.directed_journey(
                q,
                JourneyPolicy {
                    permitted_reversals,
                    ..Default::default()
                },
                SearchLimits::default(),
                None,
            )
        };
        let normal = route(&[])?.approach.unwrap();
        assert_eq!(ids(&normal), bypass);
        assert_eq!(ids(&route(&[(1, 0)])?.approach.unwrap()), bypass);
        let allowed = route(&[(0, 1)])?;
        assert_eq!(ids(&allowed.trip), [1]);
        let approach = allowed.approach.unwrap();
        assert_route(&approach, &g);
        if banned {
            assert_eq!(ids(&approach), bypass);
        } else {
            assert_eq!(ids(&approach), [0, 1]);
            assert!(approach.distance_m < normal.distance_m);
            println!(
                "Synthetic approach: loop {:.2} m, permitted reversal {:.2} m",
                normal.distance_m, approach.distance_m
            );
        }
    }
    Ok(())
}

#[test]
fn replanning_uses_preceding_edges_even_at_zero_distance_pickup() -> Result<()> {
    let g = fork(true, false)?;
    let r = Router::new(&g)?;
    let mut q = journey(&g);
    for at_pickup in [false, true] {
        q.driver = at_pickup.then_some(q.pickup);
        for history in [&[][..], &[0, 4, 5]] {
            q.preceding_edges = history;
            let result =
                r.directed_journey(q, Default::default(), SearchLimits::default(), None)?;
            assert_eq!(ids(&result.trip), [2, 3]);
            assert_eq!(
                result.approach.map(|a| a.distance_m),
                at_pickup.then_some(0.0)
            );
        }
        q.preceding_edges = &[0, 1];
        assert!(matches!(
            r.directed_journey(q, Default::default(), SearchLimits::default(), None),
            Err(RouteError::NoRoute)
        ));
        for invalid in [&[0][..], &[0, 5], &[u32::MAX]] {
            q.preceding_edges = invalid;
            assert!(matches!(
                r.directed_journey(q, Default::default(), SearchLimits::default(), None),
                Err(RouteError::InvalidRequest(_))
            ));
        }
    }
    Ok(())
}

#[test]
fn stale_or_misplaced_pins_never_fall_back_to_a_nearby_road() -> Result<()> {
    let g = fork(false, false)?;
    let r = Router::new(&g)?;
    let q = journey(&g);
    let run = |query| r.directed_journey(query, Default::default(), SearchLimits::default(), None);
    assert!(matches!(
        run(JourneyRequest {
            graph_sha256: "stale",
            ..q
        }),
        Err(RouteError::InvalidRequest(_))
    ));
    for bad in [
        JourneyRequest {
            driver: Some(pin(1, 46.6705)),
            ..q
        },
        JourneyRequest {
            pickup: pin(2, 46.672),
            ..q
        },
        JourneyRequest {
            dropoff: pin(2, 46.6735),
            ..q
        },
        JourneyRequest {
            pickup: DirectedPoint {
                coordinate: c(46.6725, 24.70002),
                edge_id: 2,
            },
            ..q
        },
    ] {
        assert!(matches!(run(bad), Err(RouteError::NoSnap(_))));
    }
    let other = fork(false, true)?;
    let overlay = Router::new(&other)?.speed_overlay(other.fingerprint(), [(0, 15.)].into())?;
    assert!(matches!(
        r.directed_journey(
            q,
            Default::default(),
            SearchLimits::default(),
            Some(&overlay)
        ),
        Err(RouteError::InvalidRequest(_))
    ));
    Ok(())
}

#[test]
fn partial_edges_share_budgets_and_a_zero_trip_is_not_a_ride() -> Result<()> {
    let g = diamond(&[])?;
    let r = Router::new(&g)?;
    let q = JourneyRequest {
        pickup: pin(0, 46.6706),
        dropoff: pin(0, 46.6707),
        ..journey(&g)
    };
    let run = |query, limits| r.directed_journey(query, Default::default(), limits, None);
    let limits = SearchLimits::default();
    let result = run(
        q,
        SearchLimits {
            max_segments: 2,
            ..limits
        },
    )?;
    let a = result.approach.unwrap();
    assert_eq!(ids(&a), [0]);
    assert_eq!(ids(&result.trip), [0]);
    assert!((a.distance_m + result.trip.distance_m - 20.2).abs() < 0.1);
    assert!(matches!(
        run(
            q,
            SearchLimits {
                max_segments: 1,
                ..limits
            }
        ),
        Err(RouteError::OutputBudget)
    ));
    // Each leg would fit alone. One fewer expansion or transition than
    // the shared cost must abort even if a complete path was already queued.
    let exact = SearchLimits {
        max_expanded: a.search.expanded_states + result.trip.search.expanded_states,
        max_examined: a.search.examined_transitions + result.trip.search.examined_transitions,
        max_segments: 2,
    };
    run(q, exact)?;
    for small in [
        SearchLimits {
            max_expanded: exact.max_expanded - 1,
            ..exact
        },
        SearchLimits {
            max_examined: exact.max_examined - 1,
            ..exact
        },
    ] {
        assert!(matches!(run(q, small), Err(RouteError::SearchBudget)));
    }
    for dropoff in [q.pickup, pin(0, 46.670600001), pin(0, 46.6704)] {
        assert!(matches!(
            run(JourneyRequest { dropoff, ..q }, limits),
            Err(RouteError::NoRoute)
        ));
    }
    Ok(())
}

#[test]
fn every_speed_pair_matches_the_cheaper_of_the_two_legal_paths() -> Result<()> {
    // Entering via 1 forces the full positive-cost loop after pickup.
    // Entering via 4,5 permits an immediate exit. Additional loops cannot
    // improve either path. Compute the common partial edges independently.
    let mut compared = 0;
    for only in [false, true] {
        let g = fork(only, true)?;
        let r = Router::new(&g)?;
        let q = journey(&g);
        let ms = |metres: f64, kmh: f64| (metres * 3600.0 / kmh).ceil() as u64;
        let cost = |id, kmh| ms(g.edge(id).unwrap().length_m, kmh);
        let split = |p: DirectedPoint| {
            let e = g.edge(p.edge_id).unwrap();
            let node = |i: u32| g.artifact().nodes[i as usize].coordinate;
            (
                ms(p.coordinate.distance_m(node(e.from)), 20.),
                ms(p.coordinate.distance_m(node(e.to)), 20.),
            )
        };
        let (left, right) = split(q.pickup);
        let approach_base = split(q.driver.unwrap()).1 + left;
        let trip_base = right + split(q.dropoff).0;
        for pre in 1..=20 {
            for post in 1..=20 {
                let direct = f64::from(21 - pre);
                let speeds = [(1, direct), (4, f64::from(pre)), (7, f64::from(post))];
                let overlay = r.speed_overlay(g.fingerprint(), speeds.into())?;
                let result = r.directed_journey(
                    q,
                    Default::default(),
                    SearchLimits::default(),
                    Some(&overlay),
                )?;
                let with_loop = (
                    approach_base + cost(1, direct),
                    trip_base + cost(6, 20.) + cost(7, f64::from(post)) + cost(8, 20.),
                );
                let without_loop = (
                    approach_base + cost(4, f64::from(pre)) + cost(5, 20.),
                    trip_base,
                );
                assert_eq!(
                    result.approach.unwrap().score.road_cost + result.trip.score.road_cost,
                    (with_loop.0 + with_loop.1).min(without_loop.0 + without_loop.1),
                    "only={only}, speeds={speeds:?}"
                );
                let first = r.directed_journey(
                    q,
                    JourneyPolicy {
                        priority: JourneyPriority::PickupFirst,
                        ..Default::default()
                    },
                    SearchLimits::default(),
                    Some(&overlay),
                )?;
                assert_eq!(
                    (
                        first.approach.unwrap().score.road_cost,
                        first.trip.score.road_cost
                    ),
                    with_loop.min(without_loop),
                    "pickup first: only={only}, speeds={speeds:?}"
                );
                compared += 1;
            }
        }
    }
    println!("Both priorities matched hand-enumerated optima in {compared} synthetic cases each");
    Ok(())
}

#[test]
fn first_pass_at_a_is_mandatory_even_when_rounding_favors_a_late_pickup() -> Result<()> {
    // A prior turn forces a loop that passes the pickup a second time.
    let mut data = fork(true, false)?.artifact().clone();
    let mut exit = data.edges[6].clone();
    exit.from = 6;
    exit.to = 2;
    exit.osm_way = 107;
    exit.length_m = data.nodes[6]
        .coordinate
        .distance_m(data.nodes[2].coordinate);
    data.edges.push(exit);
    data.stats.directed_edges += 1;
    data.stats.edges_without_posted_speed += 1;
    let g = RoadGraph::new(data)?;
    let router = Router::new(&g)?;
    let q = JourneyRequest {
        driver: Some(pin(2, 46.67201)),
        pickup: pin(2, 46.67208),
        preceding_edges: &[0, 1],
        ..journey(&g)
    };
    let speeds = router.speed_overlay(g.fingerprint(), [(2, 19.)].into())?;
    let result = router.directed_journey(
        q,
        Default::default(),
        SearchLimits::default(),
        Some(&speeds),
    )?;
    assert_eq!(ids(&result.approach.unwrap()), [2]);
    assert_eq!(ids(&result.trip), [2, 6, 7, 2, 3]);

    // A driver who has passed A must still be able to come back around.
    let downstream = JourneyRequest {
        driver: Some(pin(2, 46.6725)),
        ..q
    };
    let result = router.directed_journey(
        downstream,
        Default::default(),
        SearchLimits::default(),
        None,
    )?;
    assert_eq!(ids(&result.approach.unwrap()), [2, 6, 7, 2]);
    assert_eq!(ids(&result.trip), [2, 3]);
    Ok(())
}

#[test]
fn cul_de_sac_filter_honours_permitted_reversals_on_either_leg() -> Result<()> {
    let points = [c(46.670, 24.700), c(46.671, 24.700)];
    let mut reverse = e(1, 0, 200, 20., false);
    reverse.direction = Direction::Reverse;
    let roads = [e(0, 1, 200, 20., false), reverse];
    for banned in [false, true] {
        let g = graph(&points, &roads, if banned { &[(0, 1)] } else { &[] })?;
        let router = Router::new(&g)?;
        for approach in [false, true] {
            let origin = pin(0, 46.67050);
            let q = JourneyRequest {
                graph_sha256: g.fingerprint(),
                driver: approach.then_some(origin),
                pickup: if approach { pin(1, 46.67075) } else { origin },
                dropoff: pin(1, 46.67025),
                preceding_edges: &[],
            };
            // A full A* cannot even leave Start under this budget. The
            // no-reversal path is disproved before expansion on either leg.
            let tiny = SearchLimits {
                max_expanded: 1,
                ..Default::default()
            };
            assert!(matches!(
                router.directed_journey(q, Default::default(), tiny, None),
                Err(RouteError::NoRoute)
            ));
            let allowed = JourneyPolicy {
                permitted_reversals: &[(0, 1)],
                ..Default::default()
            };
            let result = router.directed_journey(q, allowed, SearchLimits::default(), None);
            if banned {
                assert!(matches!(result, Err(RouteError::NoRoute)));
            } else {
                let result = result?;
                if approach {
                    assert_eq!(ids(&result.approach.unwrap()), [0, 1]);
                    assert_eq!(ids(&result.trip), [1]);
                } else {
                    assert_eq!(ids(&result.trip), [0, 1]);
                }
            }
        }
    }
    Ok(())
}
