use anyhow::Result;
use spector_map_data::Catalog;
use spector_road_graph::{
    build,
    model::{
        Artifact, BuildLimits, Coordinate, Direction, Edge, ForbiddenTurn, GraphStats, Node,
        Provenance, RoadClass, GRAPH_SCHEMA, PROFILE,
    },
    storage, RoadGraph,
};
use spector_routing::{
    model::{Objective, Route, RouteOptions, RouteRequest, SearchLimits},
    RouteError, Router,
};
use std::{collections::HashSet, path::PathBuf};

fn c(lon: f64, lat: f64) -> Coordinate {
    Coordinate::new(lon, lat).unwrap()
}
fn req(a: Coordinate, b: Coordinate) -> RouteRequest {
    RouteRequest {
        origin: a,
        destination: b,
        options: RouteOptions {
            snap_radius_m: 1.0,
            ..RouteOptions::default()
        },
    }
}
fn ids(r: &Route) -> Vec<u32> {
    r.segments.iter().map(|e| e.edge_id).collect()
}
fn assert_route(r: &Route, graph: &RoadGraph) {
    assert_eq!(r.geometry.first(), Some(&r.origin_snap.coordinate));
    assert_eq!(r.geometry.last(), Some(&r.destination_snap.coordinate));
    assert_eq!(r.geometry.len(), r.segments.len() + 1);
    assert_eq!(r.score.total, r.score.road_cost + r.score.snap_penalty);
    assert!((r.distance_m - r.segments.iter().map(|s| s.distance_m).sum::<f64>()).abs() < 1e-6);
    assert!(
        (r.baseline_duration_s
            - r.segments
                .iter()
                .map(|s| s.baseline_duration_s)
                .sum::<f64>())
        .abs()
            < 1e-6
    );
    for (i, s) in r.segments.iter().enumerate() {
        assert_eq!(r.geometry[i], s.from);
        assert_eq!(r.geometry[i + 1], s.to);
        assert!(s.from_fraction >= 0.0 && s.to_fraction <= 1.0 && s.from_fraction <= s.to_fraction);
        assert!(s.distance_m > 0.0 && s.baseline_duration_s > 0.0);
        assert_eq!(graph.edge(s.edge_id).unwrap().osm_way, s.osm_way);
    }
    for p in r.segments.windows(2) {
        assert!(graph.turn_allowed(p[0].edge_id, p[1].edge_id));
    }
    assert_eq!(
        r.graph_sha256,
        storage::fingerprint(graph.artifact()).unwrap()
    );
}
#[derive(Clone, Copy)]
struct E {
    from: u32,
    to: u32,
    way: i64,
    direction: Direction,
    class: RoadClass,
    speed: f64,
    toll: bool,
}
fn e(from: u32, to: u32, way: i64, speed: f64, toll: bool) -> E {
    E {
        from,
        to,
        way,
        direction: Direction::Forward,
        class: if speed > 25.0 {
            RoadClass::Motorway
        } else {
            RoadClass::Residential
        },
        speed,
        toll,
    }
}
fn graph(coords: &[Coordinate], spec: &[E], turns: &[(u32, u32)]) -> Result<RoadGraph> {
    let nodes: Vec<_> = coords
        .iter()
        .enumerate()
        .map(|(i, &coordinate)| Node {
            osm_id: (i + 1) as i64,
            coordinate,
            traffic_signal: false,
        })
        .collect();
    let edges: Vec<_> = spec
        .iter()
        .map(|s| Edge {
            from: s.from,
            to: s.to,
            osm_way: s.way,
            segment: 0,
            direction: s.direction,
            class: s.class,
            length_m: coords[s.from as usize].distance_m(coords[s.to as usize]),
            posted_speed_kmh: None,
            baseline_speed_kmh: s.speed,
            name: Some(format!("Synthetic {}", s.way)),
            name_ar: Some("طريق تجريبي".into()),
            name_en: Some("Synthetic road".into()),
            road_ref: None,
            lanes: None,
            bridge: false,
            tunnel: false,
            toll: s.toll,
            link: false,
            roundabout: false,
            surface: None,
        })
        .collect();
    // Independent weak-component oracle for test fixture stats.
    let mut adjacent = vec![Vec::new(); coords.len()];
    for edge in spec {
        adjacent[edge.from as usize].push(edge.to as usize);
        adjacent[edge.to as usize].push(edge.from as usize);
    }
    let mut unused: HashSet<usize> = (0..coords.len()).collect();
    let mut components = 0;
    let mut largest = 0;
    while let Some(&start) = unused.iter().next() {
        unused.remove(&start);
        let mut pending = vec![start];
        let mut n = 0;
        while let Some(v) = pending.pop() {
            n += 1;
            for &other in &adjacent[v] {
                if unused.remove(&other) {
                    pending.push(other);
                }
            }
        }
        components += 1;
        largest = largest.max(n);
    }
    let mut forbidden_turns: Vec<_> = turns
        .iter()
        .map(|&(incoming, outgoing)| ForbiddenTurn { incoming, outgoing })
        .collect();
    forbidden_turns.sort();
    let stats = GraphStats {
        nodes: nodes.len() as u64,
        directed_edges: edges.len() as u64,
        forbidden_turns: forbidden_turns.len() as u64,
        weak_components: components,
        largest_component_nodes: largest,
        edges_without_posted_speed: edges.len() as u64,
        ..GraphStats::default()
    };
    RoadGraph::new(Artifact {
        schema_version: GRAPH_SCHEMA,
        region_policy: None,
        profile: PROFILE.into(),
        source: Provenance {
            region: "synthetic-test".into(),
            map_release: "v1".into(),
            manifest_sha256: "0".repeat(64),
            dataset: "osm".into(),
            upstream_release: "synthetic".into(),
            license: "ODbL-1.0".into(),
            attribution: "OpenStreetMap format, invented graph".into(),
        },
        stats,
        nodes,
        edges,
        forbidden_turns,
        path_restrictions: vec![],
    })
}
fn diamond(turns: &[(u32, u32)]) -> Result<RoadGraph> {
    let points = [
        c(46.670, 24.700),
        c(46.671, 24.700),
        c(46.672, 24.700),
        c(46.671, 24.701),
    ];
    graph(
        &points,
        &[
            e(0, 1, 100, 20., false),
            e(1, 2, 101, 20., false),
            e(0, 3, 102, 80., true),
            e(3, 2, 103, 80., false),
            e(1, 3, 104, 20., false),
        ],
        turns,
    )
}
#[test]
fn fastest_shortest_and_tolls_are_distinct() -> Result<()> {
    let g = diamond(&[])?;
    let router = Router::new(&g)?;
    let request = req(c(46.670, 24.700), c(46.672, 24.700));
    let cmp = router.compare(request)?;
    assert_eq!(ids(&cmp.fastest), vec![2, 3]);
    assert_eq!(ids(&cmp.shortest), vec![0, 1]);
    assert!(!cmp.same_road_path);
    assert!(cmp.fastest.uses_toll_road);
    assert!(cmp.fastest.distance_m > cmp.shortest.distance_m);
    assert!(cmp.fastest.baseline_duration_s < cmp.shortest.baseline_duration_s);
    let mut avoid = request;
    avoid.options.avoid_tolls = true;
    let r = router.route(avoid)?;
    assert_eq!(ids(&r), vec![0, 1]);
    assert!(!r.uses_toll_road);
    assert_route(&cmp.fastest, &g);
    assert_route(&cmp.shortest, &g);
    assert_route(&r, &g);
    assert_eq!(router.route(request)?.score.total, cmp.fastest.score.total);
    Ok(())
}
#[test]
fn incoming_edge_restriction_requires_detour_but_junction_start_does_not() -> Result<()> {
    let g = diamond(&[(0, 1)])?;
    let router = Router::new(&g)?;
    let mut q = req(c(46.6702, 24.700), c(46.672, 24.700));
    q.options.objective = Objective::Shortest;
    let r = router.route(q)?;
    assert_eq!(ids(&r), vec![0, 4, 3]);
    assert!((r.segments[0].from_fraction - 0.2).abs() < 1e-6);
    assert_route(&r, &g);
    q.origin = c(46.671, 24.700);
    let r = router.route(q)?;
    assert_eq!(ids(&r), vec![1]);
    assert_route(&r, &g);
    q.origin = c(46.6702, 24.700);
    q.destination = c(46.671, 24.700);
    assert_eq!(ids(&router.route(q)?), vec![0]); // can terminate at junction
    Ok(())
}
#[test]
fn same_edge_partial_forward_reverse_and_zero_route() -> Result<()> {
    let g = diamond(&[])?;
    let router = Router::new(&g)?;
    let q = req(c(46.67025, 24.700), c(46.67075, 24.700));
    let r = router.route(q)?;
    assert_eq!(ids(&r), vec![0]);
    assert!((r.segments[0].from_fraction - 0.25).abs() < 1e-6);
    assert!((r.segments[0].to_fraction - 0.75).abs() < 1e-6);
    assert!((50.0..52.0).contains(&r.distance_m));
    assert_route(&r, &g);
    assert!(matches!(
        router.route(req(q.destination, q.origin)),
        Err(RouteError::NoRoute)
    ));
    let zero = router.route(req(q.origin, q.origin))?;
    assert!(zero.segments.is_empty());
    assert_eq!(zero.distance_m, 0.0);
    assert_route(&zero, &g);
    let cmp = router.compare(q)?;
    assert!(cmp.same_road_path);
    Ok(())
}
#[test]
fn immediate_uturn_is_opt_in_and_never_overrides_mapped_ban() -> Result<()> {
    let points = [
        c(46.670, 24.700),
        c(46.671, 24.700),
        c(46.672, 24.700),
        c(46.671, 24.701),
    ];
    let mut reverse = e(2, 1, 201, 20., false);
    reverse.direction = Direction::Reverse;
    let spec = [
        e(0, 1, 200, 20., false),
        e(1, 2, 201, 20., false),
        reverse,
        e(1, 3, 202, 20., false),
    ];
    let g = graph(&points, &spec, &[(0, 3)])?;
    let router = Router::new(&g)?;
    let mut q = req(c(46.6705, 24.700), c(46.671, 24.7008));
    assert!(matches!(router.route(q), Err(RouteError::NoRoute)));
    q.options.allow_immediate_u_turns = true;
    let r = router.route(q)?;
    assert_eq!(ids(&r), vec![0, 1, 2, 3]);
    assert_route(&r, &g);
    let banned = graph(&points, &spec, &[(0, 3), (1, 2)])?;
    assert!(matches!(
        Router::new(&banned)?.route(q),
        Err(RouteError::NoRoute)
    ));
    Ok(())
}
#[test]
fn input_snap_and_work_budgets_fail_explicitly() -> Result<()> {
    let g = diamond(&[])?;
    let router = Router::new(&g)?;
    let mut q = req(c(46.670, 24.700), c(46.672, 24.700));
    let small = SearchLimits {
        max_expanded: 1,
        ..SearchLimits::default()
    };
    assert!(matches!(
        router.route_with_limits(q, small),
        Err(RouteError::SearchBudget)
    ));
    let small = SearchLimits {
        max_examined: 1,
        ..SearchLimits::default()
    };
    assert!(matches!(
        router.route_with_limits(q, small),
        Err(RouteError::SearchBudget)
    ));
    let small = SearchLimits {
        max_segments: 1,
        ..SearchLimits::default()
    };
    assert!(matches!(
        router.route_with_limits(q, small),
        Err(RouteError::OutputBudget)
    ));
    q.options.snap_radius_m = 501.0;
    assert!(matches!(
        router.route(q),
        Err(RouteError::InvalidRequest(_))
    ));
    q.options.snap_radius_m = 1.0;
    q.options.snap_candidates = 33;
    assert!(matches!(
        router.route(q),
        Err(RouteError::InvalidRequest(_))
    ));
    q.options.snap_candidates = 16;
    q.origin = c(47.0, 25.);
    assert!(matches!(router.route(q), Err(RouteError::NoSnap("origin"))));
    q.origin = Coordinate {
        lon: f64::NAN,
        lat: 24.7,
    };
    assert!(matches!(
        router.route(q),
        Err(RouteError::InvalidRequest(_))
    ));
    Ok(())
}
#[test]
fn toll_only_road_cannot_be_snapped_when_avoided() -> Result<()> {
    let points = [c(46.67, 24.7), c(46.671, 24.7)];
    let g = graph(&points, &[e(0, 1, 300, 80., true)], &[])?;
    let mut q = req(points[0], points[1]);
    assert!(Router::new(&g)?.route(q)?.uses_toll_road);
    q.options.avoid_tolls = true;
    assert!(matches!(
        Router::new(&g)?.route(q),
        Err(RouteError::NoSnap("origin"))
    ));
    Ok(())
}
#[test]
fn endpoint_candidates_can_find_connected_road_without_fake_geometry() -> Result<()> {
    let points = [
        c(46.670, 24.700),
        c(46.671, 24.700),
        c(46.670, 24.70005),
        c(46.672, 24.70005),
    ];
    let g = graph(
        &points,
        &[e(0, 1, 400, 20., false), e(2, 3, 401, 20., false)],
        &[],
    )?;
    let router = Router::new(&g)?;
    let mut q = req(c(46.6705, 24.700), c(46.6718, 24.70005));
    assert!(matches!(router.route(q), Err(RouteError::NoRoute)));
    q.options.snap_radius_m = 10.;
    let r = router.route(q)?;
    assert_eq!(ids(&r), vec![1]);
    assert!((5.0..6.0).contains(&r.origin_snap.distance_m));
    assert_ne!(r.geometry[0], q.origin);
    assert!(r.score.snap_penalty > 0);
    assert_route(&r, &g);
    Ok(())
}
#[test]
fn actual_block03_imported_fixture_and_grade_separation() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let catalog = Catalog::new(dir.path().join("maps"));
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../maps/examples/road-graph/manifest.json");
    catalog.sync(&fixture, true)?;
    let artifact = build(
        &catalog.open("saudi-synthetic", Some("v1"))?,
        "osm",
        BuildLimits::default(),
    )?;
    let path = dir.path().join("graph.json");
    let checksum = storage::save(&artifact, &path)?;
    let g = storage::load(&path)?;
    let router = Router::new(&g)?;
    let r = router.route(req(c(46.6702, 24.700), c(46.6718, 24.700)))?;
    assert_eq!(
        r.segments.iter().map(|s| s.osm_way).collect::<Vec<_>>(),
        vec![100, 101]
    );
    assert_eq!(r.graph_sha256, checksum);
    assert_route(&r, &g);
    assert!(matches!(
        router.route(req(c(46.6702, 24.700), c(46.671, 24.7008))),
        Err(RouteError::NoRoute)
    ));
    // Bridge crossing is not an intersection: no route from road 100 to bridge 108.
    assert!(matches!(
        router.route(req(c(46.6702, 24.700), c(46.671, 24.6997))),
        Err(RouteError::NoRoute)
    ));
    Ok(())
}

#[test]
fn bounded_regional_grid_smoke() -> Result<()> {
    // Invented grid (not map data or a national throughput benchmark).
    const N: u32 = 60;
    let mut coords = Vec::new();
    let mut spec = Vec::new();
    let mut way = 10_000;
    for y in 0..N {
        for x in 0..N {
            coords.push(c(
                46.65 + f64::from(x) * 0.0002,
                24.68 + f64::from(y) * 0.0002,
            ));
            let a = y * N + x;
            for b in [(x + 1 < N).then_some(a + 1), (y + 1 < N).then_some(a + N)]
                .into_iter()
                .flatten()
            {
                let f = e(a, b, way, 25., false);
                let mut r = e(b, a, way, 25., false);
                r.direction = Direction::Reverse;
                spec.extend([f, r]);
                way += 1;
            }
        }
    }
    let g = graph(&coords, &spec, &[])?;
    assert_eq!(g.artifact().nodes.len(), 3600);
    assert_eq!(g.artifact().edges.len(), 14160);
    let router = Router::new(&g)?;
    let mut q = req(coords[0], *coords.last().unwrap());
    q.options.objective = Objective::Shortest;
    let r = router.route(q)?;
    assert_eq!(r.segments.len(), 118);
    assert!(r.search.expanded_states <= SearchLimits::default().max_expanded);
    assert!(r.search.examined_transitions <= SearchLimits::default().max_examined);
    assert_route(&r, &g);
    Ok(())
}

#[test]
fn prepared_targets_share_turn_toll_and_partial_edge_policy() -> Result<()> {
    use spector_routing::TargetCell;
    let g = diamond(&[(0, 1)])?;
    let router = Router::new(&g)?;
    let a = c(46.6702, 24.700);
    let points = [c(46.672, 24.700), c(46.670, 24.700), c(46.6707, 24.700), a];
    let mut o = req(a, points[0]).options;
    o.objective = Objective::Shortest;
    o.avoid_tolls = true;
    let prepared = router.prepare_targets(&points, o)?;
    let row = prepared.search(a, SearchLimits::default())?;
    for (i, &destination) in points.iter().enumerate() {
        match (
            &row.cells[i],
            router.route(RouteRequest {
                origin: a,
                destination,
                options: o,
            }),
        ) {
            (TargetCell::Reachable { metrics }, Ok(route)) => {
                assert_eq!(metrics.score.total, route.score.total);
                assert_eq!(metrics.segment_count, route.segments.len());
                assert!((metrics.distance_m - route.distance_m).abs() < 1e-8);
                assert!((metrics.baseline_duration_s - route.baseline_duration_s).abs() < 1e-8);
                assert!(!metrics.uses_toll_road);
            }
            (TargetCell::Unreachable, Err(RouteError::NoRoute)) => {}
            (cell, route) => panic!("{cell:?} vs {route:?}"),
        }
    }
    assert!(matches!(&row.cells[0],TargetCell::Reachable {metrics} if metrics.segment_count==3));
    assert!(matches!(row.cells[1], TargetCell::Unreachable));
    assert!(matches!(&row.cells[3],TargetCell::Reachable {metrics} if metrics.distance_m==0.));
    Ok(())
}

#[test]
fn pinned_speed_overlay_changes_fastest_path_and_partial_time() -> Result<()> {
    let g = diamond(&[])?;
    let router = Router::new(&g)?;
    let request = req(c(46.670, 24.700), c(46.672, 24.700));
    let static_route = router.route(request)?;
    assert_eq!(ids(&static_route), vec![2, 3]);
    let overlay = router.speed_overlay(router.graph_sha256(), [(2, 5.)].into())?;
    let dynamic = router.route_with_overlay(request, SearchLimits::default(), &overlay)?;
    assert_eq!(ids(&dynamic), vec![0, 1]);
    assert_eq!(dynamic.estimated_duration_s, dynamic.baseline_duration_s);
    assert!(dynamic.estimated_duration_s > static_route.baseline_duration_s);
    let direct = req(c(46.6702, 24.7), c(46.6708, 24.7));
    let overlay = router.speed_overlay(router.graph_sha256(), [(0, 5.)].into())?;
    let r = router.route_with_overlay(direct, SearchLimits::default(), &overlay)?;
    assert_eq!(ids(&r), vec![0]);
    assert!((r.estimated_duration_s / r.baseline_duration_s - 4.).abs() < 1e-9);
    assert_eq!(r.segments[0].effective_speed_kmh, 5.);
    assert_eq!(
        r.score.road_cost,
        (r.estimated_duration_s * 1000.).ceil() as u64
    );
    assert_eq!(r.cost_model, spector_routing::model::OVERLAY_COST_MODEL);
    assert!(router.speed_overlay("wrong", [(0, 5.)].into()).is_err());
    assert!(router
        .speed_overlay(router.graph_sha256(), [(0, 21.)].into())
        .is_err());
    assert!(router
        .speed_overlay(router.graph_sha256(), [(0, f64::NAN)].into())
        .is_err());
    assert!(router
        .speed_overlay(router.graph_sha256(), [(u32::MAX, 5.)].into())
        .is_err());
    let mut shortest = request;
    shortest.options.objective = Objective::Shortest;
    assert_eq!(
        ids(&router.route_with_overlay(shortest, SearchLimits::default(), &overlay)?),
        vec![0, 1]
    );
    assert_eq!(ids(&router.route(request)?), vec![2, 3]); // no mutation of baseline
    Ok(())
}

#[test]
fn ride_continuation_pins_snap_and_preserves_mapped_turn_ban() -> Result<()> {
    let g = diamond(&[(0, 1)])?;
    let router = Router::new(&g)?;
    let first = req(c(46.6702, 24.7), c(46.671, 24.7));
    let second = req(c(46.671, 24.7), c(46.672, 24.7));
    let (a, b) = router.route_pair(first, second, SearchLimits::default(), None)?;
    assert_eq!(ids(&a), vec![0]);
    assert_eq!(ids(&b), vec![4, 3]); // even after pickup, cannot violate mapped turn
    assert_eq!(a.destination_snap.coordinate, b.origin_snap.coordinate);
    let first = req(c(46.6702, 24.7), c(46.6705, 24.7));
    let second = req(c(46.6705, 24.7), c(46.672, 24.7));
    let (a, b) = router.route_pair(first, second, SearchLimits::default(), None)?;
    assert_eq!(a.destination_snap.edge_id, b.origin_snap.edge_id);
    assert_eq!(a.destination_snap.fraction, b.origin_snap.fraction);
    assert_eq!(a.destination_snap.coordinate, b.origin_snap.coordinate);
    assert_eq!(ids(&b), vec![0, 4, 3]);
    Ok(())
}

#[test]
fn via_way_history_is_enforced_in_astar_matrix_and_partial_pickup_continuation() -> Result<()> {
    use spector_road_graph::model::PathRestriction;
    use spector_routing::TargetCell;
    let p = [
        c(46.670, 24.700),
        c(46.671, 24.700),
        c(46.672, 24.700),
        c(46.673, 24.700),
        c(46.6725, 24.7005),
    ];
    let base = graph(
        &p,
        &[
            e(0, 1, 100, 20., false),
            e(1, 2, 101, 20., false),
            e(2, 3, 102, 20., false),
            e(2, 4, 103, 20., false),
            e(4, 3, 104, 20., false),
        ],
        &[],
    )?;
    let mut a = base.artifact().clone();
    a.path_restrictions = vec![PathRestriction {
        edges: vec![0, 1, 2],
        only: false,
    }];
    a.stats.path_restrictions = 1;
    let g = RoadGraph::new(a)?;
    let router = Router::new(&g)?;
    let request = req(p[0], p[3]);
    let direct = router.route(request)?;
    assert_eq!(ids(&direct), vec![0, 1, 3, 4]);
    assert_eq!(ids(&router.route(req(p[1], p[3]))?), vec![1, 2]);
    let row = router
        .prepare_targets(&[p[3]], request.options)?
        .search(p[0], SearchLimits::default())?;
    let TargetCell::Reachable { metrics } = &row.cells[0] else {
        panic!("expected reachable");
    };
    assert_eq!(metrics.score.total, direct.score.total);
    let mid = c(46.6715, 24.700);
    let (first, second) = router.route_pair(
        req(p[0], mid),
        req(mid, p[3]),
        SearchLimits::default(),
        None,
    )?;
    assert_eq!(ids(&first), vec![0, 1]);
    assert_eq!(ids(&second), vec![1, 3, 4]);
    // The forbidden prefix still applies if the destination ends partway
    // through the restricted outgoing edge, including prepared directed pins.
    let pinned = router.prepare_directed_targets(&[c(46.6725, 24.7)], &[2], request.options)?;
    assert!(matches!(
        pinned.search(p[0], SearchLimits::default())?.cells[0],
        TargetCell::Unreachable
    ));
    assert!(matches!(
        &pinned.search(p[1], SearchLimits::default())?.cells[0],
        TargetCell::Reachable { metrics } if metrics.destination_snap.edge_id == 2
    ));
    Ok(())
}

#[test]
fn only_via_way_blocks_exit_and_allows_unrelated_arrival() -> Result<()> {
    use spector_road_graph::model::PathRestriction;
    let p = [
        c(46.670, 24.700),
        c(46.671, 24.700),
        c(46.672, 24.700),
        c(46.673, 24.700),
        c(46.6725, 24.7005),
    ];
    let base = graph(
        &p,
        &[
            e(0, 1, 200, 20., false),
            e(1, 2, 201, 20., false),
            e(2, 3, 202, 20., false),
            e(2, 4, 203, 20., false),
        ],
        &[],
    )?;
    let mut a = base.artifact().clone();
    a.path_restrictions = vec![PathRestriction {
        edges: vec![0, 1, 2],
        only: true,
    }];
    a.stats.path_restrictions = 1;
    let g = RoadGraph::new(a)?;
    let router = Router::new(&g)?;
    assert!(matches!(
        router.route(req(p[0], p[4])),
        Err(RouteError::NoRoute)
    ));
    assert_eq!(ids(&router.route(req(p[0], p[3]))?), vec![0, 1, 2]);
    assert_eq!(ids(&router.route(req(p[1], p[4]))?), vec![1, 3]);
    let result = router.route_pair(
        req(p[0], p[2]),
        req(p[2], p[4]),
        SearchLimits::default(),
        None,
    );
    assert!(matches!(result, Err(RouteError::NoRoute)));
    Ok(())
}

#[test]
fn alternatives_keep_endpoints_and_bounded_detour() -> Result<()> {
    let p = [
        c(46.670, 24.700),
        c(46.671, 24.700),
        c(46.672, 24.700),
        c(46.673, 24.700),
        c(46.6715, 24.70015),
    ];
    let g = graph(
        &p,
        &[
            e(0, 1, 300, 20., false),
            e(1, 2, 301, 20., false),
            e(2, 3, 302, 20., false),
            e(1, 4, 303, 20., false),
            e(4, 2, 304, 20., false),
        ],
        &[],
    )?;
    let r = Router::new(&g)?.alternatives(req(p[0], p[3]), SearchLimits::default(), 2)?;
    assert_eq!(ids(&r.primary), vec![0, 1, 2]);
    assert_eq!(r.alternatives.len(), 1);
    assert_eq!(ids(&r.alternatives[0]), vec![0, 3, 4, 2]);
    assert_eq!(
        r.primary.origin_snap.coordinate,
        r.alternatives[0].origin_snap.coordinate
    );
    assert_eq!(
        r.primary.destination_snap.coordinate,
        r.alternatives[0].destination_snap.coordinate
    );
    assert!(r.candidates_attempted <= 7);
    Ok(())
}

#[test]
fn route_and_matrix_agree_on_directed_charges_inside_one_segment() -> Result<()> {
    use spector_routing::TargetCell;
    let endpoints = [c(46.67, 24.7), c(46.671, 24.7)];
    let mut reverse = e(1, 0, 54, 30., false);
    reverse.direction = Direction::Reverse;
    let g = graph(&endpoints, &[e(0, 1, 54, 30., true), reverse], &[])?;
    let router = Router::new(&g)?;
    let (a, b) = (c(46.67025, 24.7), c(46.67075, 24.7));
    for (origin, destination, paid) in [(a, b, true), (b, a, false)] {
        for avoid in [true, false] {
            let mut q = req(origin, destination);
            q.options.avoid_tolls = avoid;
            let row = router
                .prepare_targets(&[destination], q.options)?
                .search(origin, SearchLimits::default())?;
            if paid && avoid {
                // Only the reverse edge is eligible for snapping. It cannot
                // carry a forward trip, even wholly inside the segment.
                assert!(matches!(router.route(q), Err(RouteError::NoRoute)));
                assert!(matches!(row.cells[0], TargetCell::Unreachable));
            } else {
                let route = router.route(q)?;
                assert_eq!(route.uses_toll_road, paid);
                assert!(matches!(&row.cells[0], TargetCell::Reachable { metrics }
                    if metrics.uses_toll_road == paid && metrics.score.total == route.score.total));
            }
        }
    }
    Ok(())
}

#[test]
fn directed_arrival_compares_direct_with_loop_and_respects_ban() -> Result<()> {
    use spector_routing::TargetCell;
    let points = [
        c(46.670, 24.700),
        c(46.671, 24.700),
        c(46.672, 24.700),
        c(46.672, 24.701),
        c(46.673, 24.701),
    ];
    let mut back = e(2, 1, 201, 20., false);
    back.direction = Direction::Reverse;
    let edges = [
        e(0, 1, 200, 20., false),
        e(1, 2, 201, 20., false),
        back,
        e(2, 3, 202, 20., false),
        e(3, 4, 203, 20., false),
        e(4, 2, 204, 20., false),
    ];
    let start = c(46.6705, 24.700);
    let end = c(46.6715, 24.700);
    for blocked in [false, true] {
        let bans = if blocked { vec![(1, 3)] } else { vec![] };
        let g = graph(&points, &edges, &bans)?;
        let router = Router::new(&g)?;
        let options = req(start, end).options;
        let row = router
            .prepare_directed_targets(&[end, end], &[1, 2], options)?
            .search(start, SearchLimits::default())?;
        let TargetCell::Reachable { metrics: direct } = &row.cells[0] else {
            anyhow::bail!("missing direct arrival")
        };
        assert_eq!(direct.destination_snap.edge_id, 1);
        if blocked {
            assert!(matches!(row.cells[1], TargetCell::Unreachable));
        } else {
            let TargetCell::Reachable { metrics: around } = &row.cells[1] else {
                anyhow::bail!("missing loop")
            };
            assert_eq!(around.destination_snap.edge_id, 2);
            assert!(around.distance_m > direct.distance_m + 200.);
        }
    }
    Ok(())
}

#[test]
fn directed_targets_filter_before_shortlist_and_keep_column_identity() -> Result<()> {
    use spector_routing::TargetCell;
    let p = [c(46.670, 24.7), c(46.671, 24.7)];
    let edges: Vec<_> = (0..24).map(|id| e(0, 1, 210 + id, 20., id == 22)).collect();
    let g = graph(&p, &edges, &[])?;
    let router = Router::new(&g)?;
    let mid = c(46.6705, 24.7);
    let opts = RouteOptions {
        snap_candidates: 1,
        avoid_tolls: true,
        ..req(p[0], mid).options
    };
    let targets =
        router.prepare_directed_targets(&[mid, mid, mid, p[1], mid], &[23, 22, 0, 0, 23], opts)?;
    let row = targets.search(p[0], SearchLimits::default())?;
    let pruned = targets.search_pruning_disconnected(p[0], SearchLimits::default())?;
    for r in [row, pruned] {
        assert_eq!(r.search.destination_candidates, 3);
        assert_eq!(r.search.origin_candidates, 1);
        assert_eq!(r.cells.len(), 5);
        for (col, id) in [(0, 23), (2, 0), (4, 23)] {
            assert!(matches!(&r.cells[col], TargetCell::Reachable { metrics }
                if metrics.destination_snap.edge_id == id && metrics.segment_count == 1));
        }
        for col in [1, 3] {
            assert!(matches!(r.cells[col], TargetCell::NoDestinationSnap));
        }
    }
    Ok(())
}

#[test]
fn directed_pin_respects_tolerance_slack_and_stricter_snap_radius() -> Result<()> {
    use spector_routing::TargetCell;
    // A different parallel road passes exactly through the queried coordinate.
    let p = [
        c(46.670, 24.7),
        c(46.671, 24.7),
        c(46.670, 24.700005),
        c(46.671, 24.700005),
    ];
    let g = graph(
        &p,
        &[e(0, 1, 301, 20., false), e(2, 3, 302, 20., false)],
        &[],
    )?;
    let router = Router::new(&g)?;
    let pin = c(46.6705, 24.700005);
    for (radius, slack, allowed) in [
        (10., None, true),
        (0.2, None, false),
        (10., Some(0.1), false),
    ] {
        let opts = RouteOptions {
            snap_radius_m: radius,
            snap_slack_m: slack,
            snap_candidates: 1,
            ..Default::default()
        };
        let row = router
            .prepare_directed_targets(&[pin, c(46.6705, 24.70002)], &[0, 0], opts)?
            .search(p[0], SearchLimits::default())?;
        if allowed {
            assert!(matches!(&row.cells[0], TargetCell::Reachable { metrics }
                if metrics.destination_snap.edge_id == 0 && metrics.destination_snap.distance_m > 0.5));
        } else {
            assert!(matches!(row.cells[0], TargetCell::NoDestinationSnap));
        }
        assert!(matches!(row.cells[1], TargetCell::NoDestinationSnap));
    }
    Ok(())
}

#[test]
fn directed_coincident_origin_is_not_an_arrival_and_ordinary_matrix_is_unchanged() -> Result<()> {
    use spector_routing::TargetCell;
    let p = [c(46.670, 24.7), c(46.671, 24.7)];
    let mut reverse = e(1, 0, 401, 20., false);
    reverse.direction = Direction::Reverse;
    let g = graph(&p, &[e(0, 1, 401, 20., false), reverse], &[])?;
    let router = Router::new(&g)?;
    let mid = c(46.6705, 24.7);
    let opts = req(p[0], mid).options;
    let pins = router.prepare_directed_targets(&[mid, mid], &[0, 1], opts)?;
    for origin in [mid, c(46.6705, 24.700005)] {
        let row = pins.search(origin, SearchLimits::default())?;
        assert!(row
            .cells
            .iter()
            .all(|cell| matches!(cell, TargetCell::Unreachable)));
        let normal = router
            .prepare_targets(&[mid], opts)?
            .search(origin, SearchLimits::default())?;
        assert!(
            matches!(&normal.cells[0], TargetCell::Reachable { metrics } if metrics.distance_m == 0.)
        );
    }
    for (destinations, edges) in [
        (&[mid][..], &[][..]),
        (&[mid][..], &[2][..]),
        (&[][..], &[][..]),
    ] {
        assert!(matches!(
            router.prepare_directed_targets(destinations, edges, opts),
            Err(RouteError::InvalidRequest(_))
        ));
    }
    let invalid = RouteOptions {
        snap_candidates: 0,
        ..opts
    };
    assert!(matches!(
        router.prepare_directed_targets(&[mid], &[0], invalid),
        Err(RouteError::InvalidRequest(_))
    ));
    Ok(())
}

#[path = "routing/journey.rs"]
mod journey;

#[path = "routing/fleet.rs"]
mod fleet;

#[path = "routing/trace.rs"]
mod trace;

#[path = "routing/navigation.rs"]
mod navigation;
