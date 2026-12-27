use super::*;
use spector_routing::trace::{
    Candidate, TraceBudget, MAX_CANDIDATES, MAX_EDGES, MAX_PAIRS, MAX_PATHS, MAX_TRANSITIONS,
};

fn pin(r: &Router<'_>, edge: u32, x: f64) -> Result<Candidate> {
    Ok(r.trace_candidates(c(x, 24.7), 1.)?
        .into_iter()
        .find(|p| p.point.edge_id == edge)
        .expect("fixture edge"))
}

#[test]
fn partial_edges_exclude_gps_offsets_and_preserve_junction_identity() -> Result<()> {
    let g = journey::fork(false, false)?;
    let r = Router::new(&g)?;
    let a = r.trace_candidates(c(46.6702, 24.70004), 8.)?.remove(0);
    let b = pin(&r, 0, 46.6708)?;
    assert!(a.is_interior() && (4.0..5.0).contains(&a.distance_m));
    assert!((a.bearing_deg - 90.).abs() < 0.01);
    let mut work = TraceBudget::default();
    let paths = r.trace_paths(&a, &b, &[], &[], 70., &mut work)?;
    assert_eq!(paths.len(), 1);
    assert_eq!(paths[0].edges, [0]);
    assert_eq!(paths[0].geometry, [a.point.coordinate, b.point.coordinate]);
    assert!((60.0..61.0).contains(&paths[0].distance_m));
    assert!(r.trace_paths(&a, &b, &[], &[], 60., &mut work)?.is_empty());
    assert!(r.trace_paths(&b, &a, &[], &[], 70., &mut work)?.is_empty());
    let fixed = r.trace_paths(&a, &a, &[], &[], 0., &mut work)?;
    assert_eq!(fixed[0].geometry, [a.point.coordinate]);
    assert_eq!(fixed[0].distance_m, 0.);
    let u = pin(&r, 0, 46.671)?;
    let v = pin(&r, 1, 46.671)?;
    assert!(!u.is_interior() && !v.is_interior());
    let junction = r.trace_paths(&u, &v, &[], &[], 0., &mut work)?;
    assert_eq!(junction[0].geometry, [u.point.coordinate]);
    assert_eq!(junction[0].edges, [0, 1]);
    assert_eq!((work.pairs, work.paths), (5, 3));
    Ok(())
}

#[test]
fn all_reconverging_paths_remain_distinct_and_via_way_history_survives() -> Result<()> {
    for only in [false, true] {
        let g = journey::fork(only, false)?;
        let r = Router::new(&g)?;
        let a = pin(&r, 0, 46.6705)?;
        let b = pin(&r, 2, 46.6725)?;
        let d = pin(&r, 3, 46.6735)?;
        assert!(!r.trace_needs_history(&a));
        assert!(r.trace_needs_history(&b));
        let mut work = TraceBudget::default();
        let mut paths = r.trace_paths(&a, &b, &[], &[], 350., &mut work)?;
        paths.sort_by(|x, y| x.distance_m.total_cmp(&y.distance_m));
        assert_eq!(paths.len(), 2);
        assert_eq!(paths[0].edges, [0, 1, 2]);
        assert_eq!(paths[1].edges, [0, 4, 5, 2]);
        assert!(paths[1].geometry.contains(&c(46.6715, 24.7006)));
        for p in paths {
            let length: f64 = p.geometry.windows(2).map(|w| w[0].distance_m(w[1])).sum();
            assert!((length - p.distance_m).abs() < 1e-6);
            assert_eq!(p.geometry.first(), Some(&a.point.coordinate));
            assert_eq!(p.geometry.last(), Some(&b.point.coordinate));
        }
        assert!(r
            .trace_paths(&b, &d, &[0, 1], &[], 200., &mut work)?
            .is_empty());
        assert_eq!(
            r.trace_paths(&b, &d, &[0, 4, 5], &[], 200., &mut work)?
                .len(),
            1
        );
        assert!(r.trace_paths(&b, &d, &[0], &[], 200., &mut work).is_err());
        let legal = r.trace_paths(&a, &d, &[], &[], 440., &mut work)?;
        assert_eq!(legal.len(), 1);
        assert_eq!(legal[0].edges, [0, 4, 5, 2, 3]);
    }
    Ok(())
}

#[test]
fn directional_reversal_can_add_a_reentry_loop_but_never_override_a_ban() -> Result<()> {
    let points = [c(46.67, 24.7), c(46.671, 24.7)];
    let mut back = e(1, 0, 100, 20., false);
    back.direction = Direction::Reverse;
    let roads = [e(0, 1, 100, 20., false), back];
    for banned in [false, true] {
        let g = graph(&points, &roads, if banned { &[(0, 1)] } else { &[] })?;
        let r = Router::new(&g)?;
        let a = pin(&r, 0, 46.6702)?;
        let b = pin(&r, 0, 46.6708)?;
        let mut work = TraceBudget::default();
        assert_eq!(r.trace_paths(&a, &b, &[], &[], 300., &mut work)?.len(), 1);
        assert_eq!(
            r.trace_paths(&a, &b, &[], &[(0, 1)], 300., &mut work)?
                .len(),
            1
        );
        let paths = r.trace_paths(&a, &b, &[], &[(0, 1), (1, 0)], 300., &mut work)?;
        if banned {
            assert_eq!(paths.len(), 1);
        } else {
            assert_eq!(paths.len(), 2);
            assert_eq!(paths[1].edges, [0, 1, 0]);
            assert_eq!(
                paths[1].geometry,
                [a.point.coordinate, points[1], points[0], b.point.coordinate]
            );
        }
        assert!(r.validate_trace_reversals(&[(0, 0)]).is_err());
    }
    Ok(())
}

#[test]
fn wrong_graph_overwritten_candidate_or_budget_exhaustion_never_returns_a_subset() -> Result<()> {
    let g = journey::fork(false, false)?;
    let other = journey::fork(true, false)?;
    let r = Router::new(&g)?;
    let a = pin(&r, 0, 46.6702)?;
    let b = pin(&r, 2, 46.6725)?;
    let mut edited = a.clone();
    edited.point.edge_id = u32::MAX;
    for candidate in [edited, pin(&Router::new(&other)?, 0, 46.6702)?] {
        assert!(r.trace_needs_history(&candidate));
        assert!(matches!(
            r.trace_paths(&candidate, &b, &[], &[], 400., &mut TraceBudget::default()),
            Err(RouteError::InvalidRequest(_))
        ));
    }
    let mut work = TraceBudget::default();
    for limit in [-1., 500.01, f64::NAN] {
        assert!(r.trace_paths(&a, &b, &[], &[], limit, &mut work).is_err());
    }
    work.paths = MAX_PATHS - 1;
    assert!(matches!(
        r.trace_paths(&a, &b, &[], &[], 400., &mut work),
        Err(RouteError::SearchBudget)
    ));
    assert_eq!(work.paths, MAX_PATHS);
    work.transitions = MAX_TRANSITIONS;
    assert!(matches!(
        r.trace_paths(&a, &b, &[], &[], 400., &mut work),
        Err(RouteError::SearchBudget)
    ));
    work.pairs = MAX_PAIRS;
    assert!(matches!(
        r.trace_paths(&a, &b, &[], &[], 0., &mut work),
        Err(RouteError::SearchBudget)
    ));
    Ok(())
}

#[test]
fn dense_intersection_and_excessive_depth_are_explicit_errors() -> Result<()> {
    let edges = (0..=MAX_CANDIDATES)
        .map(|i| e(0, 1, i as i64 + 1, 20., false))
        .collect::<Vec<_>>();
    let dense = graph(&[c(46.67, 24.7), c(46.671, 24.7)], &edges, &[])?;
    assert!(matches!(
        Router::new(&dense)?.trace_candidates(c(46.6705, 24.7), 1.),
        Err(RouteError::SearchBudget)
    ));
    let x = |i: f64| 46.67 + 0.00004 * i;
    let points = (0..=MAX_EDGES + 1)
        .map(|i| c(x(i as f64), 24.7))
        .collect::<Vec<_>>();
    let roads = (0..=MAX_EDGES as u32)
        .map(|i| e(i, i + 1, i64::from(i) + 1, 20., false))
        .collect::<Vec<_>>();
    let g = graph(&points, &roads, &[])?;
    let r = Router::new(&g)?;
    let a = pin(&r, 0, x(0.5))?;
    let b = pin(&r, MAX_EDGES as u32, x(MAX_EDGES as f64 + 0.5))?;
    assert!(matches!(
        r.trace_paths(&a, &b, &[], &[], 400., &mut TraceBudget::default()),
        Err(RouteError::OutputBudget)
    ));
    Ok(())
}
