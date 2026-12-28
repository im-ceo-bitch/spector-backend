//! Independent, synthetic ground truth in local metres. No sensor or user data.
use spector_road_graph::{model::*, RoadGraph};
use spector_routing::{
    matching::{Fix, Match, MatchState::*, Matcher},
    Router,
};

fn p(x: f64, y: f64) -> Coordinate {
    Coordinate::new(46.67 + x / 101_100., 24.7 + y / 110_800.).unwrap()
}
fn fix(x: f64, y: f64, t_ms: u64) -> Fix {
    Fix {
        p: p(x, y),
        t_ms,
        accuracy_m: 3.,
        speed_mps: Some(10.),
        course_deg: Some(90.),
    }
}
fn roads(points: &[(f64, f64)], spec: &[(u32, u32)], components: u64, largest: u64) -> Artifact {
    let nodes: Vec<_> = points
        .iter()
        .enumerate()
        .map(|(i, &(x, y))| Node {
            osm_id: i as i64 + 1,
            coordinate: p(x, y),
            traffic_signal: false,
        })
        .collect();
    let edges: Vec<_> = spec
        .iter()
        .enumerate()
        .map(|(i, &(from, to))| Edge {
            from,
            to,
            osm_way: i as i64 + 1,
            segment: 0,
            direction: Direction::Forward,
            class: RoadClass::Residential,
            length_m: nodes[from as usize]
                .coordinate
                .distance_m(nodes[to as usize].coordinate),
            posted_speed_kmh: None,
            baseline_speed_kmh: 20.,
            name: None,
            name_ar: None,
            name_en: None,
            road_ref: None,
            lanes: None,
            bridge: false,
            tunnel: false,
            toll: false,
            link: false,
            roundabout: false,
            surface: None,
        })
        .collect();
    Artifact {
        schema_version: GRAPH_SCHEMA,
        profile: PROFILE.into(),
        region_policy: None,
        source: Provenance {
            region: "synthetic-test".into(),
            map_release: "v1".into(),
            manifest_sha256: "0".repeat(64),
            dataset: "osm".into(),
            upstream_release: "synthetic".into(),
            license: "ODbL-1.0".into(),
            attribution: "OpenStreetMap format, invented test graph".into(),
        },
        stats: GraphStats {
            nodes: nodes.len() as u64,
            directed_edges: edges.len() as u64,
            weak_components: components,
            largest_component_nodes: largest,
            edges_without_posted_speed: edges.len() as u64,
            ..Default::default()
        },
        edges,
        nodes,
        forbidden_turns: vec![],
        path_restrictions: vec![],
    }
}
fn line() -> RoadGraph {
    RoadGraph::new(roads(&[(0., 0.), (300., 0.)], &[(0, 1)], 1, 2)).unwrap()
}
fn abstain(v: &Match) {
    assert!(v.point.is_none() && v.preceding_edges.is_empty());
    assert!(v.offset_m.is_none() && v.fraction.is_none());
    assert_eq!(v.confidence, 0.);
    assert_ne!(v.state, Matched);
}
fn edge(v: &Match, expected: u32) {
    assert_eq!(v.state, Matched, "{v:?}");
    assert_eq!(v.point.unwrap().edge_id, expected);
    assert!((0.55..=1.).contains(&v.confidence));
    assert!((0.0..1.).contains(&v.fraction.unwrap()));
}

#[test]
fn noisy_parallel_road_and_nearest_baseline() {
    let g = RoadGraph::new(roads(
        &[(0., 0.), (100., 0.), (0., 6.), (100., 6.)],
        &[(0, 1), (2, 3)],
        2,
        2,
    ))
    .unwrap();
    let r = Router::new(&g).unwrap();
    let mut m = Matcher::new(&r);
    let mut wrong_nearest = 0;
    for (i, y) in [0.4, -0.7, 3.8, 0.1, 3.5, -0.3].into_iter().enumerate() {
        let f = fix(10. + 10. * i as f64, y, 1000 * i as u64);
        let nearest = g.snap(f.p, 6., 1).unwrap()[0].edge_id;
        wrong_nearest += u32::from(nearest != 0);
        let got = m.update(&r, f).unwrap();
        if i == 0 {
            abstain(&got);
            continue;
        }
        edge(&got, 0);
        assert_eq!(got.graph_sha256, r.graph_sha256());
        assert!((got.offset_m.unwrap() - y.abs()).abs() < 0.1);
        assert!((got.fraction.unwrap() - (i + 1) as f64 / 10.).abs() < 0.001);
    }
    assert_eq!(wrong_nearest, 2);
}

#[test]
fn ambiguous_then_recover_no_hindsight() {
    let g = RoadGraph::new(roads(
        &[(0., 0.), (100., 0.), (0., 6.), (100., 6.)],
        &[(0, 1), (2, 3)],
        2,
        2,
    ))
    .unwrap();
    let r = Router::new(&g).unwrap();
    let mut m = Matcher::new(&r);
    let first = m.update(&r, fix(10., 3., 0)).unwrap();
    let earlier = m.update(&r, fix(20., 3., 1000)).unwrap();
    let unique = m.update(&r, fix(30., 5.8, 2000)).unwrap();
    abstain(&first);
    assert_eq!(earlier.state, Ambiguous);
    abstain(&earlier);
    edge(&unique, 1);
    m.reset();
    let _ = m.update(&r, fix(10., 3., 0)).unwrap();
    assert_eq!(
        serde_json::to_vec(&earlier).unwrap(),
        serde_json::to_vec(&m.update(&r, fix(20., 3., 1000)).unwrap()).unwrap()
    );
    edge(&m.update(&r, fix(30., 0.2, 2000)).unwrap(), 0);
}

#[test]
fn crossing_levels_and_tunnel_gap_do_not_switch_roads() {
    let mut a = roads(
        &[(0., 0.), (100., 0.), (50., -50.), (50., 50.)],
        &[(0, 1), (2, 3)],
        2,
        2,
    );
    a.edges[0].bridge = true;
    a.edges[1].tunnel = true;
    let g = RoadGraph::new(a).unwrap();
    let r = Router::new(&g).unwrap();
    let mut m = Matcher::new(&r);
    let _ = m.update(&r, fix(40., 0., 0)).unwrap();
    edge(&m.update(&r, fix(50., 1., 1000)).unwrap(), 0);
    let north = Fix {
        course_deg: Some(0.),
        ..fix(50., 11., 2000)
    };
    let impossible = m.update(&r, north).unwrap();
    assert_eq!(impossible.state, Disconnected);
    abstain(&impossible);
    let gap = m
        .update(
            &r,
            Fix {
                t_ms: 10001,
                ..north
            },
        )
        .unwrap();
    assert_eq!(gap.state, Gap);
    abstain(&gap);
    edge(
        &m.update(
            &r,
            Fix {
                course_deg: Some(0.),
                ..fix(50., 21., 11001)
            },
        )
        .unwrap(),
        1,
    );
}

#[test]
fn no_immediate_reversal_or_stationary_course() {
    let mut a = roads(&[(0., 0.), (300., 0.)], &[(0, 1), (1, 0)], 1, 2);
    a.edges[1].osm_way = a.edges[0].osm_way;
    a.edges[1].direction = Direction::Reverse;
    let g = RoadGraph::new(a).unwrap();
    let r = Router::new(&g).unwrap();
    let mut m = Matcher::new(&r);
    let stopped = Fix {
        speed_mps: Some(0.),
        course_deg: Some(270.),
        ..fix(30., 0., 0)
    };
    let waiting = m.update(&r, stopped).unwrap();
    assert_eq!(waiting.state, Stationary);
    abstain(&waiting);
    let forward = m.update(&r, fix(40., 0., 1000)).unwrap();
    edge(&forward, 0);
    let wait = m
        .update(
            &r,
            Fix {
                p: p(40., 0.),
                t_ms: 2000,
                ..stopped
            },
        )
        .unwrap();
    abstain(&wait);
    assert_eq!(wait.state, Stationary);
    let reversal = m
        .update(
            &r,
            Fix {
                course_deg: Some(270.),
                ..fix(30., 0., 3000)
            },
        )
        .unwrap();
    assert_eq!(reversal.state, Disconnected);
    abstain(&reversal);
}

#[test]
fn via_ban_is_preserved_and_never_reacquired_mid_rule() {
    let mut a = roads(
        &[(0., 0.), (30., 0.), (60., 0.), (90., 0.)],
        &[(0, 1), (1, 2), (2, 3)],
        1,
        4,
    );
    a.path_restrictions = vec![PathRestriction {
        edges: vec![0, 1, 2],
        only: false,
    }];
    a.stats.path_restrictions = 1;
    let g = RoadGraph::new(a).unwrap();
    let r = Router::new(&g).unwrap();
    let mut m = Matcher::new(&r);
    abstain(&m.update(&r, fix(20., 0., 0)).unwrap());
    let via = m.update(&r, fix(40., 0., 2000)).unwrap();
    edge(&via, 1);
    assert_eq!(via.preceding_edges, [0]);
    let denied = m.update(&r, fix(70., 0., 5000)).unwrap();
    assert_eq!(denied.state, Disconnected);
    abstain(&denied);
    m.reset();
    for (i, x) in [40., 50., 70.].into_iter().enumerate() {
        abstain(&m.update(&r, fix(x, 0., i as u64 * 1000)).unwrap());
    }
}

#[test]
fn rejects_non_monotonic_or_invalid_fixes_without_changing_graph_or_state() {
    let g = line();
    let r = Router::new(&g).unwrap();
    let mut m = Matcher::new(&r);
    let a = fix(10., 0., 2000);
    abstain(&m.update(&r, a).unwrap());
    let b = fix(20., 0., 3000);
    let other = RoadGraph::new(roads(&[(0., 0.), (100., 0.)], &[(0, 1)], 1, 2)).unwrap();
    assert!(m.update(&Router::new(&other).unwrap(), b).is_err());
    for bad in [
        a,
        Fix { t_ms: 1999, ..a },
        Fix {
            course_deg: Some(360.),
            ..b
        },
        Fix {
            accuracy_m: f64::NAN,
            ..b
        },
        Fix {
            p: Coordinate { lon: 0., lat: 0. },
            ..b
        },
        Fix {
            speed_mps: Some(-1.),
            ..b
        },
    ] {
        assert!(m.update(&r, bad).is_err());
    }
    edge(&m.update(&r, b).unwrap(), 0);
}

#[test]
fn bad_quality_jumps_and_missing_coverage_break_continuity() {
    let g = line();
    let r = Router::new(&g).unwrap();
    let mut m = Matcher::new(&r);
    abstain(&m.update(&r, fix(10., 0., 0)).unwrap());
    for (f, expected) in [
        (fix(250., 0., 1000), Outlier),
        (fix(20., 70., 2000), NoRoad),
        (
            Fix {
                accuracy_m: 38.,
                ..fix(30., 0., 3000)
            },
            PoorAccuracy,
        ),
        (fix(40., 0., 4000), Acquiring),
    ] {
        let got = m.update(&r, f).unwrap();
        assert_eq!(got.state, expected);
        abstain(&got);
    }
    edge(
        &m.update(
            &r,
            Fix {
                speed_mps: None,
                course_deg: None,
                ..fix(110., 0., 11000)
            },
        )
        .unwrap(),
        0,
    );
}

#[test]
fn one_way_junction_and_known_forbidden_turn() {
    let mut a = roads(&[(0., 0.), (30., 0.), (80., 0.)], &[(0, 1), (1, 2)], 1, 3);
    a.forbidden_turns = vec![ForbiddenTurn {
        incoming: 0,
        outgoing: 1,
    }];
    a.stats.forbidden_turns = 1;
    let g = RoadGraph::new(a).unwrap();
    let r = Router::new(&g).unwrap();
    let mut m = Matcher::new(&r);
    abstain(&m.update(&r, fix(20., 0., 1000)).unwrap());
    abstain(&m.update(&r, fix(30., 0., 2000)).unwrap());
    abstain(&m.update(&r, fix(40., 0., 3000)).unwrap());
    m.reset();
    abstain(&m.update(&r, fix(20., 0., 0)).unwrap());
    abstain(&m.update(&r, fix(10., 0., 1000)).unwrap());
}

#[test]
fn dense_intersection_never_uses_truncated_candidates() {
    let g = RoadGraph::new(roads(&[(0., 0.), (40., 0.)], &[(0, 1); 9], 1, 2)).unwrap();
    let r = Router::new(&g).unwrap();
    let mut m = Matcher::new(&r);
    let got = m.update(&r, fix(10., 0., 1000)).unwrap();
    assert_eq!(got.state, Budget);
    abstain(&got);
}
