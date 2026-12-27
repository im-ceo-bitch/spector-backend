//! Cross-check every matrix cell against a separately resolved full journey.
use super::*;
use spector_routing::{
    fleet::{FleetCell, FleetDriver, FleetLeg, FleetLimits, FleetMatrix, FleetOrder},
    model::{DirectedPoint, JourneyPolicy, JourneyPriority, JourneyRequest},
    SpeedOverlay,
};

fn point(edge_id: u32, lon: f64) -> DirectedPoint {
    DirectedPoint {
        edge_id,
        coordinate: c(lon, 24.700),
    }
}
fn driver(point: DirectedPoint) -> FleetDriver<'static> {
    FleetDriver {
        point,
        preceding_edges: &[],
    }
}
fn order<'a>(
    pickup: DirectedPoint,
    dropoff: DirectedPoint,
    drivers: &'a [FleetDriver<'a>],
) -> FleetOrder<'a> {
    FleetOrder {
        pickup,
        dropoff,
        drivers,
        policy: JourneyPolicy::default(),
    }
}
fn check_leg(leg: FleetLeg, route: &Route, overlay: Option<&SpeedOverlay>) {
    assert_eq!(leg.distance_m, route.distance_m);
    assert_eq!(leg.baseline_duration_s, route.baseline_duration_s);
    assert_eq!(leg.estimated_duration_s, route.estimated_duration_s);
    assert_eq!(leg.road_cost, route.score.road_cost);
    assert_eq!(leg.uses_toll_road, route.uses_toll_road);
    assert_eq!(leg.segment_count, route.segments.len());
    assert_eq!(
        leg.observed_segments,
        route
            .segments
            .iter()
            .filter(|s| overlay.and_then(|o| o.speed(s.edge_id)).is_some())
            .count()
    );
}
fn compare(
    r: &Router<'_>,
    orders: &[FleetOrder<'_>],
    overlay: Option<&SpeedOverlay>,
) -> Result<FleetMatrix> {
    let m = r.fleet_matrix(r.graph_sha256(), orders, FleetLimits::default(), overlay)?;
    assert_eq!(m.rows.len(), orders.len());
    for (row, o) in m.rows.iter().zip(orders) {
        assert!(row.pickup.distance_m(o.pickup.coordinate) < 0.001);
        assert!(row.dropoff.distance_m(o.dropoff.coordinate) < 0.001);
        assert_eq!(row.cells.len(), o.drivers.len());
        for (cell, d) in row.cells.iter().copied().zip(o.drivers) {
            let q = JourneyRequest {
                graph_sha256: r.graph_sha256(),
                driver: Some(d.point),
                preceding_edges: d.preceding_edges,
                pickup: o.pickup,
                dropoff: o.dropoff,
            };
            match r.directed_journey(q, o.policy, SearchLimits::default(), overlay) {
                Ok(j) => {
                    let FleetCell::Reachable {
                        origin,
                        approach,
                        trip,
                    } = cell
                    else {
                        panic!("lost journey {q:?}")
                    };
                    let a = j.approach.unwrap();
                    assert_eq!(origin, a.origin_snap.coordinate);
                    assert_eq!(row.pickup, a.destination_snap.coordinate);
                    assert_eq!(row.dropoff, j.trip.destination_snap.coordinate);
                    check_leg(approach, &a, overlay);
                    check_leg(trip, &j.trip, overlay);
                }
                Err(RouteError::NoSnap("driver")) => {
                    assert!(matches!(cell, FleetCell::NoDriverSnap))
                }
                Err(RouteError::NoRoute) => assert!(matches!(cell, FleetCell::Unreachable)),
                Err(err) => return Err(err.into()),
            }
        }
    }
    Ok(m)
}

#[test]
fn same_locations_with_distinct_histories_priorities_and_toll_policies() -> Result<()> {
    let x = driver(point(0, 46.6705));
    let p = point(2, 46.67225);
    let drivers = [
        x,
        FleetDriver {
            point: p,
            preceding_edges: &[0, 1],
        },
        FleetDriver {
            point: p,
            preceding_edges: &[0, 4, 5],
        },
        x,
        driver(point(2, 46.6729)),
    ];
    let base = order(point(2, 46.6725), point(3, 46.6735), &drivers);
    let orders = [
        base,
        FleetOrder {
            policy: JourneyPolicy {
                priority: JourneyPriority::PickupFirst,
                ..base.policy
            },
            ..base
        },
        FleetOrder {
            policy: JourneyPolicy {
                objective: Objective::Shortest,
                ..base.policy
            },
            ..base
        },
        FleetOrder {
            policy: JourneyPolicy {
                avoid_tolls: true,
                ..base.policy
            },
            ..base
        },
    ];
    let mut compared = 0;
    for only in [false, true] {
        for with_loop in [false, true] {
            let g = journey::fork(only, with_loop)?;
            let r = Router::new(&g)?;
            let overlay = r.speed_overlay(g.fingerprint(), [(4, 1.), (2, 10.), (3, 12.)].into())?;
            for speeds in [None, Some(&overlay)] {
                let m = compare(&r, &orders, speeds)?;
                assert!(m.stats.joint_searches > 0 && m.stats.reused_cells > 0);
                if !with_loop {
                    assert!(matches!(m.rows[0].cells[1], FleetCell::Unreachable));
                    assert!(matches!(m.rows[0].cells[2], FleetCell::Reachable { .. }));
                    assert!(matches!(m.rows[3].cells[0], FleetCell::Unreachable));
                }
                compared += drivers.len() * orders.len();
            }
        }
    }
    println!("Full-journey parity on {compared} synthetic via-way cells");
    Ok(())
}

#[test]
fn shared_trip_preserves_column_order_empty_rows_and_failure_kinds() -> Result<()> {
    let g = diamond(&[])?;
    let r = Router::new(&g)?;
    let a = point(0, 46.6708);
    let b = point(1, 46.6715);
    let x = driver(point(0, 46.6702));
    let drivers = [
        x,
        driver(a),
        driver(point(0, 46.6709)),
        driver(point(1, 46.6702)),
        x,
    ];
    let base = order(a, b, &drivers);
    let speeds = r.speed_overlay(g.fingerprint(), [(0, 10.), (1, 15.)].into())?;
    let m = compare(&r, &[base], Some(&speeds))?;
    assert_eq!(m.stats.shared_trip_searches, 1);
    assert!(m.stats.reused_cells > 0);
    assert!(
        matches!(m.rows[0].cells[1],FleetCell::Reachable{approach,..} if approach.segment_count==0)
    );
    assert!(matches!(m.rows[0].cells[2], FleetCell::Unreachable));
    assert!(matches!(m.rows[0].cells[3], FleetCell::NoDriverSnap));
    let rows = [
        order(b, a, &[]),
        base,
        order(a, a, &drivers),
        order(point(0, 46.6704), a, &drivers[1..]),
    ];
    compare(&r, &rows, None)?;
    Ok(())
}

#[test]
fn reversal_permission_is_per_order_even_at_identical_coordinates() -> Result<()> {
    let mut reverse = e(1, 0, 100, 20., false);
    reverse.direction = Direction::Reverse;
    let g = graph(
        &[c(46.670, 24.700), c(46.671, 24.700)],
        &[e(0, 1, 100, 20., false), reverse],
        &[],
    )?;
    let r = Router::new(&g)?;
    let drivers = [driver(point(0, 46.6705)), driver(point(1, 46.6705))];
    let base = order(point(1, 46.6704), point(1, 46.6702), &drivers);
    let allowed = FleetOrder {
        policy: JourneyPolicy {
            permitted_reversals: &[(0, 1)],
            ..base.policy
        },
        ..base
    };
    let m = compare(&r, &[base, allowed, base], None)?;
    assert!(matches!(m.rows[0].cells[0], FleetCell::Unreachable));
    assert!(matches!(m.rows[1].cells[0], FleetCell::Reachable { .. }));
    Ok(())
}

#[test]
fn failed_search_work_counts_toward_the_single_matrix_budget() -> Result<()> {
    let g = journey::fork(true, false)?;
    let r = Router::new(&g)?;
    let p = point(2, 46.67225);
    let drivers = [
        driver(p),
        FleetDriver {
            point: p,
            preceding_edges: &[0, 1],
        },
    ];
    let o = order(point(2, 46.6725), point(3, 46.6735), &drivers);
    let first = compare(
        &r,
        &[FleetOrder {
            drivers: &drivers[..1],
            ..o
        }],
        None,
    )?
    .stats;
    let both = compare(&r, &[o], None)?;
    assert!(matches!(both.rows[0].cells[1], FleetCell::Unreachable));
    let stats = both.stats;
    assert!(
        stats.expanded_states > first.expanded_states
            && stats.examined_transitions > first.examined_transitions
    );
    let exact = FleetLimits {
        max_total_expanded: stats.expanded_states,
        max_total_examined: stats.examined_transitions,
        ..Default::default()
    };
    let run = |limits| r.fleet_matrix(g.fingerprint(), &[o], limits, None);
    run(exact)?;
    for tighter in [
        FleetLimits {
            max_total_expanded: exact.max_total_expanded - 1,
            ..exact
        },
        FleetLimits {
            max_total_examined: exact.max_total_examined - 1,
            ..exact
        },
    ] {
        assert!(matches!(run(tighter), Err(RouteError::SearchBudget)));
    }
    let mut limited = FleetLimits::default();
    limited.per_search.max_segments = 1;
    assert!(matches!(run(limited), Err(RouteError::OutputBudget)));
    Ok(())
}

#[test]
fn invalid_pins_history_graph_overlay_and_batch_dimensions_abort_the_batch() -> Result<()> {
    let g = diamond(&[])?;
    let r = Router::new(&g)?;
    let d = driver(point(0, 46.67025));
    let single = [d];
    let o = order(point(0, 46.6705), point(1, 46.6715), &single);
    let run =
        |rows: &[FleetOrder<'_>]| r.fleet_matrix(g.fingerprint(), rows, Default::default(), None);
    let wrong = FleetDriver {
        preceding_edges: &[1],
        ..d
    };
    let bad_stop = FleetOrder {
        pickup: point(1, 46.6705),
        ..o
    };
    assert!(matches!(
        run(&[o, bad_stop]),
        Err(RouteError::NoSnap(_) | RouteError::InvalidRequest(_))
    ));
    assert!(matches!(
        run(&[
            o,
            FleetOrder {
                drivers: &[wrong],
                ..o
            }
        ]),
        Err(RouteError::InvalidRequest(_))
    ));
    assert!(matches!(run(&[]), Err(RouteError::InvalidRequest(_))));
    assert!(matches!(run(&[o; 129]), Err(RouteError::InvalidRequest(_))));
    assert!(matches!(
        run(&[FleetOrder {
            drivers: &[d; 129],
            ..o
        }]),
        Err(RouteError::InvalidRequest(_))
    ));
    assert!(matches!(
        run(&[FleetOrder {
            drivers: &[d; 128],
            ..o
        }; 65]),
        Err(RouteError::InvalidRequest(_))
    ));
    let other = diamond(&[(0, 1)])?;
    let overlay = Router::new(&other)?.speed_overlay(other.fingerprint(), [(0, 10.)].into())?;
    assert!(matches!(
        r.fleet_matrix(g.fingerprint(), &[o], Default::default(), Some(&overlay)),
        Err(RouteError::InvalidRequest(_))
    ));
    assert!(matches!(
        r.fleet_matrix(other.fingerprint(), &[o], Default::default(), None),
        Err(RouteError::InvalidRequest(_))
    ));
    Ok(())
}

#[test]
fn shared_passenger_search_retains_a_restriction_starting_at_pickup() -> Result<()> {
    let g = journey::fork(false, false)?;
    let r = Router::new(&g)?;
    // Way 1 starts the prohibited path [1,2,3]. The only alternative
    // approach would bypass the mandatory stop on 1.
    let drivers = [driver(point(0, 46.6702)), driver(point(0, 46.6705))];
    let o = order(point(1, 46.6715), point(3, 46.6735), &drivers);
    let m = compare(&r, &[o], None)?;
    assert_eq!(m.stats.shared_trip_searches, 1);
    assert_eq!(m.stats.searches, 1);
    assert_eq!(m.stats.unreachable_cells, 2);
    assert_eq!(m.rows[0].cells, [FleetCell::Unreachable; 2]);
    Ok(())
}

#[test]
fn sixteen_distinct_orders_twelve_distinct_positions_match_all_full_routes() -> Result<()> {
    // One-way, equal-speed synthetic corridor. All 192 combinations are
    // distinct. Positions are inside edges; stop and driver nodes never coincide.
    let lon = |n: f64| 46.67 + n * 0.001;
    let coords: Vec<_> = (0..=64).map(|n| c(lon(f64::from(n)), 24.7)).collect();
    let roads: Vec<_> = (0..64)
        .map(|n| e(n, n + 1, 100 + i64::from(n), 20., false))
        .collect();
    let g = graph(&coords, &roads, &[])?;
    let r = Router::new(&g)?;
    let mid = |id| point(id, lon(f64::from(id) + 0.5));
    let drivers: Vec<_> = (0..12).map(|id| driver(mid(id))).collect();
    let orders: Vec<_> = (12..28)
        .map(|id| FleetOrder {
            policy: JourneyPolicy {
                priority: JourneyPriority::PickupFirst,
                ..Default::default()
            },
            ..order(mid(id), mid(id + 36), &drivers)
        })
        .collect();
    let batch = r.fleet_matrix(g.fingerprint(), &orders, FleetLimits::default(), None)?;
    assert_eq!(batch.stats.reachable_cells, 192);
    assert_eq!(batch.stats.reused_cells, 0);
    assert_eq!(batch.stats.driver_snap_lookups, 12);
    assert_eq!(batch.stats.shared_trip_searches, 16);
    assert_eq!(batch.stats.joint_searches, 0);
    let mut states = 0;
    let mut transitions = 0;
    for (o, row) in orders.iter().zip(&batch.rows) {
        for (driver, cell) in o.drivers.iter().zip(&row.cells) {
            let q = JourneyRequest {
                graph_sha256: g.fingerprint(),
                driver: Some(driver.point),
                pickup: o.pickup,
                dropoff: o.dropoff,
                preceding_edges: &[],
            };
            let journey = r.directed_journey(q, o.policy, SearchLimits::default(), None)?;
            let a = journey.approach.unwrap();
            let b = journey.trip;
            let FleetCell::Reachable { approach, trip, .. } = *cell else {
                panic!("missing corridor route")
            };
            check_leg(approach, &a, None);
            check_leg(trip, &b, None);
            // A second oracle independent of the path reconstruction.
            assert_eq!(
                approach.segment_count,
                (o.pickup.edge_id - driver.point.edge_id + 1) as usize
            );
            assert_eq!(trip.segment_count, 37);
            for leg in [approach, trip] {
                assert!((leg.estimated_duration_s - leg.distance_m * 3.6 / 20.).abs() < 1e-8);
            }
            states += a.search.expanded_states + b.search.expanded_states;
            transitions += a.search.examined_transitions + b.search.examined_transitions;
        }
    }
    assert!(batch.stats.expanded_states < states && batch.stats.examined_transitions < transitions);
    println!("Synthetic corridor, 192 feasible pairs. Separate routes vs fleet: states {states} vs {}, transitions {transitions} vs {}", batch.stats.expanded_states,batch.stats.examined_transitions);
    Ok(())
}

#[test]
fn closer_vehicle_can_take_longer_even_with_an_explicit_turnaround() -> Result<()> {
    let mut back = e(1, 0, 100, 20., false);
    back.direction = Direction::Reverse;
    let g = graph(
        &[c(46.670, 24.700), c(46.671, 24.700)],
        &[e(0, 1, 100, 20., false), back],
        &[],
    )?;
    let r = Router::new(&g)?;
    let near = driver(point(1, 46.6707));
    let far = driver(point(0, 46.6702));
    let drivers = [near, far];
    let mut o = order(point(0, 46.6708), point(0, 46.6709), &drivers);
    o.policy.permitted_reversals = &[(1, 0)];
    o.policy.priority = JourneyPriority::PickupFirst;
    let reversed = [far, near];
    let m = compare(
        &r,
        &[
            o,
            FleetOrder {
                drivers: &reversed,
                ..o
            },
        ],
        None,
    )?;
    let [FleetCell::Reachable { approach: a, .. }, FleetCell::Reachable { approach: b, .. }] =
        m.rows[0].cells[..]
    else {
        panic!("both candidates can reach the passenger")
    };
    let direct = |d: FleetDriver| d.point.coordinate.distance_m(o.pickup.coordinate);
    assert!(direct(near) < direct(far));
    assert!(a.distance_m > b.distance_m && a.estimated_duration_s > b.estimated_duration_s);
    assert_eq!(
        m.rows[0].cells.iter().rev().copied().collect::<Vec<_>>(),
        m.rows[1].cells
    );
    println!("Synthetic opposite headings: closer car {:.2} m away, {:.2} m / {:.2} s by road. Farther car {:.2} m away, {:.2} m / {:.2} s by road.",
        direct(near),a.distance_m,a.estimated_duration_s,direct(far),b.distance_m,b.estimated_duration_s);
    Ok(())
}

#[test]
fn a_toll_road_driver_snap_is_not_reused_under_a_different_toll_policy() -> Result<()> {
    let nodes = [c(46.670, 24.700), c(46.671, 24.700), c(46.672, 24.700)];
    let g = graph(
        &nodes,
        &[e(0, 1, 100, 20., true), e(1, 2, 101, 20., false)],
        &[],
    )?;
    let r = Router::new(&g)?;
    let drivers = [driver(point(0, 46.6701))];
    let enabled = order(point(1, 46.6712), point(1, 46.6718), &drivers);
    let mut skipped = enabled;
    skipped.policy.avoid_tolls = true;
    let m = compare(&r, &[enabled, skipped, enabled], None)?;
    assert_eq!(m.stats.driver_snap_lookups, 2);
    assert_eq!(m.rows[0].cells, m.rows[2].cells);
    assert!(
        matches!(m.rows[0].cells[0], FleetCell::Reachable{approach,..} if approach.uses_toll_road)
    );
    assert_eq!(m.rows[1].cells, [FleetCell::NoDriverSnap]);
    Ok(())
}
