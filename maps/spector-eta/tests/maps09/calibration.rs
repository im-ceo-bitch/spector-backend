//! Synthetic translations used only in the regional fixture suite.
use super::*;
use spector_eta::{
    calibration::{Basis, Origin, Trace},
    matching::MatchingGrant,
};

#[test]
fn regional_calendar_handles_repeated_and_missing_hours() -> Result<()> {
    let mut p = policy([69., 41., 70., 42.]);
    p.timezone = "America/New_York".into();
    let zone = RegionContext::new(Some(p))?;
    let spring = 1_772_951_400_000;
    let fall = 1_793_511_000_000;
    assert_eq!(zone.local_day_and_hour(spring), Some((20260308, 1)));
    assert_eq!(
        zone.local_day_and_hour(spring + 3_600_000),
        Some((20260308, 3))
    );
    for utc in [fall, fall + 3_600_000] {
        assert_eq!(zone.local_day_and_hour(utc), Some((20261101, 1)));
    }
    for invalid in [0, -1, i64::MAX] {
        assert_eq!(zone.local_day_and_hour(invalid), None);
    }
    assert_eq!(RegionContext::legacy().local_day_and_hour(fall), None);
    Ok(())
}

fn stream() -> Vec<Record> {
    let vehicle = Uuid::new_v4();
    (0..4)
        .map(|i| {
            let mut r = record(
                vehicle,
                NOW - 13_000 + i * 4_000,
                c(69.25013 + 0.00022 * i as f64, 41.3),
            );
            r.fix.speed_mps = Some(4.6);
            r.fix.heading_deg = Some(90.);
            r
        })
        .collect()
}

#[test]
fn corroborated_generation_requires_support_freshness_consent_and_scope() -> Result<()> {
    let g = graph()?;
    let engine = EtaEngine::new(Arc::new(TrafficGraph::from_shared(g.clone())?))?;
    let tenant = TenantId::new(Uuid::new_v4())?;
    let scope = engine.calibration_scope(tenant, Origin::Synthetic)?;
    let req = RouteEtaRequest {
        graph_sha256: engine.graph_sha().into(),
        origin: c(69.2502, 41.3),
        destination: c(69.2508, 41.3),
        avoid_tolls: false,
    };
    let rows = [stream(), stream(), stream()];
    let mut traces = rows
        .iter()
        .map(|records| Trace {
            scope: &scope,
            records,
            grant: MatchingGrant {
                tenant,
                vehicle_id: records[0].vehicle_id,
                session_id: Uuid::new_v4(),
                starts_at_ms: NOW - 100_000,
                expires_at_ms: NOW + 500_000,
            },
        })
        .collect::<Vec<_>>();
    let mut window = engine.matched_window(&scope, NOW, &traces)?;
    let full = engine.forecast(&scope, req.clone(), Some(&window), NOW)?;
    assert!(full.synthetic());
    assert_eq!(full.basis(), Basis::FrozenCurrent);
    assert!((full.coverage() - 1.).abs() < 1e-6);
    assert!(full.preview_seconds() > full.static_seconds());
    let insufficient = engine.matched_window(&scope, NOW, &traces[..2])?;
    let empty = engine.matched_window(&scope, NOW, &[])?;
    for (generation, at, basis) in [
        (None, NOW, Basis::NoProbes),
        (Some(&empty), NOW, Basis::NoProbes),
        (Some(&insufficient), NOW, Basis::InsufficientSupport),
        (Some(&window), NOW - 1, Basis::Future),
        (Some(&window), NOW + TTL_MS, Basis::Stale),
    ] {
        let result = engine.forecast(&scope, req.clone(), generation, at)?;
        assert_eq!(result.basis(), basis);
        assert_eq!(result.preview_seconds(), full.static_seconds());
    }
    let long = RouteEtaRequest {
        origin: c(69.2507, 41.3),
        destination: c(69.2518, 41.3),
        ..req.clone()
    };
    let sparse = engine.forecast(&scope, long, Some(&window), NOW)?;
    assert_eq!(sparse.basis(), Basis::Sparse);
    assert!(sparse.coverage() > 0. && sparse.coverage() < 0.5);
    assert_eq!(sparse.preview_seconds(), sparse.static_seconds());
    for other in [
        engine.calibration_scope(tenant, Origin::Field)?,
        engine.calibration_scope(TenantId::new(Uuid::new_v4())?, Origin::Synthetic)?,
    ] {
        assert!(engine
            .forecast(&other, req.clone(), Some(&window), NOW)
            .is_err());
        assert!(engine.matched_window(&other, NOW, &traces).is_err());
    }
    let mut foreign = g.artifact().clone();
    foreign.region_policy.as_mut().unwrap().revision = "new-test".into();
    let revised = EtaEngine::new(Arc::new(TrafficGraph::new(RoadGraph::new(foreign)?)?))?;
    assert!(revised.matched_window(&scope, NOW, &[]).is_err());
    assert!(engine
        .forecast(&scope, req.clone(), None, i64::MAX)
        .is_err());
    assert!(window
        .advance(engine.matched_window(&scope, NOW - 1, &[])?, NOW)
        .is_err());
    assert!(window
        .advance(engine.matched_window(&scope, NOW, &[])?, NOW)
        .is_err());
    assert!(window
        .advance(engine.matched_window(&scope, NOW + 1, &[])?, NOW)
        .is_err());
    assert_eq!(
        engine
            .forecast(&scope, req.clone(), Some(&window), NOW + 50)?
            .generation_age_ms(),
        Some(50)
    );
    window.advance(engine.matched_window(&scope, NOW + 1, &[])?, NOW + 1)?;
    assert_eq!(
        engine
            .forecast(&scope, req.clone(), Some(&window), NOW + 1)?
            .basis(),
        Basis::NoProbes
    );
    traces[0].grant.expires_at_ms = NOW + 100;
    let early = engine.matched_window(&scope, NOW, &traces)?;
    assert_eq!(
        engine
            .forecast(&scope, req, Some(&early), NOW + 100)?
            .basis(),
        Basis::Stale
    );
    traces[0].grant.expires_at_ms = NOW;
    assert!(engine.matched_window(&scope, NOW, &traces).is_err());
    traces[0].grant.expires_at_ms = NOW + 500_000;
    traces[0].records = &rows[1];
    traces[0].grant.vehicle_id = rows[1][0].vehicle_id;
    assert!(engine.matched_window(&scope, NOW, &traces).is_err());
    let mut invalid = stream();
    invalid[1].fix.sample_id = invalid[0].fix.sample_id;
    traces[0].records = &invalid;
    traces[0].grant.vehicle_id = invalid[0].vehicle_id;
    assert!(engine.matched_window(&scope, NOW, &traces).is_err());
    Ok(())
}
