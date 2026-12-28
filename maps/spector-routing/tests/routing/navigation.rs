use super::*;
use spector_routing::{
    matching::Fix,
    navigation::{
        replay::{generate, limits},
        Navigation, Replan, Request, Status,
    },
};

fn network() -> Result<RoadGraph> {
    graph(
        &[
            c(46.67, 24.7),
            c(46.672, 24.7),
            c(46.674, 24.7),
            c(46.676, 24.7),
            c(46.672, 24.702),
            c(46.674, 24.702),
        ],
        &[
            e(0, 1, 10, 20., false),
            e(1, 2, 11, 20., false),
            e(2, 3, 12, 20., false),
            e(1, 4, 20, 20., false),
            e(4, 5, 30, 20., false),
            e(5, 2, 40, 20., false),
        ],
        &[],
    )
}
fn request(r: &Router<'_>) -> Request {
    Request {
        region: "synthetic-test".into(),
        graph_sha256: r.graph_sha256().into(),
        origin: [46.6701, 24.70010],
        destination: [46.6759, 24.7],
    }
}
fn fix(x: f64, y: f64, heading: f64, t_ms: u64) -> Fix {
    Fix {
        p: c(x, y),
        speed_mps: Some(6.),
        course_deg: Some(heading),
        accuracy_m: 2.,
        t_ms,
    }
}
fn north(i: u64) -> Fix {
    fix(46.672, 24.7002 + i as f64 * 0.000105, 0., i * 2000)
}
fn missed(r: &Router<'_>) -> Result<(Navigation, Replan)> {
    let mut nav = Navigation::start(r, &request(r), limits(), false)?;
    for i in 0..4 {
        let (frame, ticket) = nav.observe(r, north(i))?;
        assert!(frame.next.is_none() && frame.cue.is_none());
        match i {
            0 => assert_eq!(frame.state, Status::Acquiring),
            1 | 2 => assert_eq!(frame.state, Status::Deviating),
            _ => {
                assert_eq!(frame.state, Status::OffRoute);
                return Ok((nav, ticket.unwrap()));
            }
        }
        assert!(ticket.is_none());
    }
    unreachable!()
}

#[test]
fn successful_replan_retains_destination_and_edge_identity() -> Result<()> {
    let g = network()?;
    let r = Router::new(&g)?;
    let (mut n, t) = missed(&r)?;
    let (edge, point) = (
        n.route().destination_snap.edge_id,
        n.route().destination_snap.coordinate,
    );
    assert!(n.install(t.calculate(&r, limits())?));
    assert_eq!(n.route().origin_snap.edge_id, 3);
    assert_eq!(n.route().destination_snap.edge_id, edge);
    assert_eq!(n.route().destination_snap.coordinate, point);
    assert_route(n.route(), &g);
    let (f, job) = n.observe(&r, north(4))?;
    assert_eq!(f.route, 1);
    assert_eq!(f.state, Status::Tracking);
    assert!(job.is_none());
    Ok(())
}

#[test]
fn late_cross_session_and_cancelled_work_rejected() -> Result<()> {
    let g = network()?;
    let r = Router::new(&g)?;
    let (mut n, t) = missed(&r)?;
    let update = t.calculate(&r, limits())?;
    let (mut other, t2) = missed(&r)?;
    assert!(!other.install(update));
    let old = t2.calculate(&r, limits())?;
    let (_, action) = other.observe(&r, north(4))?;
    assert!(action.is_none()); // cooldown after the first request
    assert!(!other.install(old));
    let (_, pending) = n.observe(&r, north(4))?;
    assert!(pending.is_none());
    let (mut n, t) = missed(&r)?;
    n.cancel_replan();
    assert!(t.calculate(&r, limits()).is_err());
    Ok(())
}

#[test]
fn bad_fixes_break_deviation_sequence_and_emit_no_guidance() -> Result<()> {
    let g = network()?;
    let r = Router::new(&g)?;
    let mut n = Navigation::start(&r, &request(&r), limits(), false)?;
    for i in 0..7 {
        let mut f = north(i);
        if i == 3 {
            f.accuracy_m = 130.;
        }
        let (frame, pending) = n.observe(&r, f)?;
        assert!(pending.is_none());
        if i == 3 {
            assert!(frame.next.is_none() && frame.matched.is_none() && frame.cue.is_none());
        }
    }
    assert!(n.observe(&r, north(6)).is_err());
    assert!(n.observe(&r, north(7))?.1.is_some());
    Ok(())
}

#[test]
fn replay_uses_road_only_costs_and_freezes_without_a_match() -> Result<()> {
    let g = network()?;
    let r = Router::new(&g)?;
    let s = generate(&r, &request(&r), "city", None, false)?;
    let plan = &s.routes[0];
    assert!(!plan.pickup.stopping_verified);
    assert_eq!(plan.pickup.side, "left");
    assert_eq!(plan.pickup.review, "check_side");
    assert!((10.0..12.0).contains(&plan.origin_offset_m));
    assert!((plan.distance_m * 3.6 / 20. - plan.duration_s).abs() < 0.001);
    assert!(s.frames.windows(2).all(|w| w[0].t_ms < w[1].t_ms
        && w[1].remaining_m <= w[0].remaining_m
        && (w[1].state != Status::Uncertain
            || (w[0].remaining_m == w[1].remaining_m && w[1].next.is_none()))));
    assert!(s.frames.iter().any(|f| f.state == Status::Uncertain));
    assert_eq!(s.frames.last().unwrap().state, Status::Arrived);
    let imminent = s
        .frames
        .iter()
        .filter(|f| f.cue == Some("now"))
        .map(|f| f.next.unwrap())
        .collect::<Vec<_>>();
    assert_eq!(imminent, vec![1, 2]);
    Ok(())
}

#[test]
fn strict_scope_budget_and_endpoints() -> Result<()> {
    let g = network()?;
    let r = Router::new(&g)?;
    let mut bad = request(&r);
    bad.region = "sa-national".into();
    assert!(Navigation::start(&r, &bad, limits(), false).is_err());
    let mut bad = request(&r);
    bad.graph_sha256 = "a".repeat(64);
    assert!(Navigation::start(&r, &bad, limits(), false).is_err());
    let mut bad = request(&r);
    bad.origin = bad.destination;
    assert!(Navigation::start(&r, &bad, limits(), false).is_err());
    let mut bad = request(&r);
    bad.destination = [46.71, 24.71];
    assert!(matches!(
        Navigation::start(&r, &bad, limits(), false),
        Err(RouteError::NoSnap(_))
    ));
    let (_, t) = missed(&r)?;
    let mut cap = limits();
    cap.max_expanded = 1;
    assert!(t.calculate(&r, cap).is_err());
    Ok(())
}

#[test]
fn roundabout_enter_and_exit_without_fictitious_lane_or_exit_number() -> Result<()> {
    let g = network()?;
    let mut artifact = g.artifact().clone();
    artifact.edges[1].roundabout = true;
    let roundabout = RoadGraph::new(artifact)?;
    let r = Router::new(&roundabout)?;
    let n = Navigation::start(&r, &request(&r), limits(), false)?;
    let turns = n
        .plan()
        .maneuvers
        .iter()
        .map(|m| m.kind)
        .collect::<Vec<_>>();
    assert_eq!(turns, ["depart", "roundabout", "exit_roundabout", "arrive"]);
    Ok(())
}

#[test]
fn tangent_ramp_looks_past_the_first_shape_point() -> Result<()> {
    let g = graph(
        &[
            c(46.67, 24.7),
            c(46.672, 24.7),
            c(46.67209, 24.7),
            c(46.6725, 24.6998),
            c(46.674, 24.6998),
            c(46.674, 24.7),
        ],
        &[
            e(0, 1, 1, 50., false),
            e(1, 2, 2, 30., false),
            e(2, 3, 3, 30., false),
            e(3, 4, 4, 40., false),
            e(1, 5, 5, 50., false),
        ],
        &[],
    )?;
    let mut a = g.artifact().clone();
    a.edges[1].link = true;
    a.edges[2].link = true;
    let g = RoadGraph::new(a)?;
    let r = Router::new(&g)?;
    let req = Request {
        origin: [46.6701, 24.7],
        destination: [46.6739, 24.6998],
        ..request(&r)
    };
    let nav = Navigation::start(&r, &req, limits(), false)?;
    assert_eq!(nav.plan().maneuvers[1].kind, "slight_right");
    assert_eq!(
        nav.plan().maneuvers[1].at_m,
        nav.route().segments[0].distance_m
    );
    Ok(())
}
