//! No database or passenger authority is simulated by the adapter.
//! Every input below represents a separately verified server read.
use super::*;
use spector_eta::{
    fleet::{Candidate, Status},
    live::Scope,
    service::{Input, Lease, Read, Recheck, Rules, Version},
    tracking::{passenger, Duty, Sample},
};
use spector_routing::model::{StopPair, StopRef};

const RULES: Rules<'static> = Rules {
    avoid_tolls: false,
    permitted_reversals: &[],
};
fn pair(g: &TrafficGraph) -> StopPair<'_> {
    let points = stops(g);
    StopPair {
        graph_sha256: g.sha(),
        pickup: StopRef {
            selection_id: "0000000000000000000000000000000000000000000000000000000000000001",
            requested: c(46.6705, 24.6999),
            road: points.pickup,
            requires_local_confirmation: true,
        },
        dropoff: StopRef {
            selection_id: "0000000000000000000000000000000000000000000000000000000000000002",
            requested: c(46.6718, 24.6999),
            road: points.dropoff,
            requires_local_confirmation: true,
        },
    }
}
fn version(s: Scope) -> Version {
    Version {
        tenant_id: s.tenant_id,
        order_id: s.trip_id,
        order_revision: s.trip_revision,
        route_revision: s.route_revision,
        policy_revision: 6,
    }
}
fn lease(s: Scope) -> Lease {
    Lease {
        duty: Duty {
            tenant_id: s.tenant_id,
            session_id: Uuid::new_v4(),
            session_revision: 4,
            vehicle_id: s.vehicle_id,
            started_at_ms: NOW - 90_000,
        },
        until_ms: NOW + 60_000,
    }
}
fn candidate<'a>(g: &'a TrafficGraph, l: &'a Location) -> Candidate<'a> {
    Candidate {
        vehicle_id: l.record.vehicle_id,
        location: Some(l),
        matched: Some(driver(g, l)),
    }
}
fn read(s: Scope, g: &TrafficGraph) -> Read<'_> {
    Read {
        tenant_id: s.tenant_id,
        graph_sha256: g.sha(),
        traffic_as_of_ms: None,
        now_ms: NOW,
    }
}

#[test]
fn plan_keeps_marks_and_checks_operator_identity_and_version() -> Result<()> {
    let (g, e) = prepared()?;
    let s = live_cases::scope();
    let pair = pair(&g);
    let version = version(s);
    assert!(e
        .bind_plan(version, pair, RULES, |_, p| p.pickup.road.coordinate.lat
            < 24.7)
        .is_err());
    assert!(e
        .bind_plan(version, pair, RULES, |_, p| p.pickup.requested.lat >= 24.7)
        .is_err());
    assert!(e
        .bind_plan(
            version,
            StopPair {
                graph_sha256: "wrong",
                ..pair
            },
            RULES,
            |_, _| true
        )
        .is_err());
    assert!(e
        .bind_plan(
            version,
            StopPair {
                pickup: pair.dropoff,
                ..pair
            },
            RULES,
            |_, _| true
        )
        .is_err());
    let plan = e.bind_plan(version, pair, RULES, |v, p| v == version && p == pair)?;
    let preview = e.directed_route(plan.request(), plan.stops(), None, NOW)?;
    assert_eq!(preview.leg.route.requested_origin, pair.pickup.requested);
    assert_ne!(
        preview.leg.route.origin_snap.coordinate,
        pair.pickup.requested
    );
    assert_eq!(
        plan.ride_request(s.vehicle_id, 0).destination,
        pair.dropoff.requested
    );
    plan.live_session(&e, s)?;
    for scope in [
        Scope {
            route_revision: 2,
            ..s
        },
        Scope {
            trip_revision: 3,
            ..s
        },
        Scope {
            trip_id: Uuid::new_v4(),
            ..s
        },
        Scope {
            tenant_id: Uuid::new_v4(),
            ..s
        },
    ] {
        assert!(plan.live_session(&e, scope).is_err());
    }
    Ok(())
}

#[test]
fn changing_one_sample_lease_or_omitted_slot_invalidates_the_window() -> Result<()> {
    let (g, e) = prepared()?;
    let s = live_cases::scope();
    let p = e.bind_plan(version(s), pair(&g), RULES, |_, _| true)?;
    let other = Scope {
        vehicle_id: Uuid::new_v4(),
        ..s
    };
    let leases = [lease(s), lease(other)];
    let loc = live_cases::loc(s, NOW - 1000, 46.6702);
    let cars = [
        candidate(&g, &loc),
        Candidate {
            vehicle_id: other.vehicle_id,
            location: None,
            matched: None,
        },
    ];
    let input = Input {
        plan: &p,
        leases: &leases,
        candidates: &cars,
    };
    let list = [input];
    let read = read(s, &g);
    let w = e.prepare_window(read, &list, None, NOW + 10_000, |_| true)?;
    let row = &w.checked_rows(read, &list)?[0];
    assert_eq!(row.slots[0].status, Status::Quoted);
    assert_eq!(row.slots[1].status, Status::MissingLocation);
    assert!(row.batch.quotes[1].is_none());
    assert_eq!(
        w.checked_rows(
            Read {
                traffic_as_of_ms: Some(NOW),
                ..read
            },
            &list
        )
        .unwrap_err(),
        Recheck::Context
    );
    assert_eq!(
        w.checked_rows(
            Read {
                tenant_id: Uuid::new_v4(),
                ..read
            },
            &list
        )
        .unwrap_err(),
        Recheck::Context
    );
    assert_eq!(
        w.checked_rows(
            Read {
                now_ms: NOW + 10_000,
                ..read
            },
            &list
        )
        .unwrap_err(),
        Recheck::Expired
    );
    assert_eq!(
        w.checked_rows(
            Read {
                now_ms: NOW - 1,
                ..read
            },
            &list
        )
        .unwrap_err(),
        Recheck::Expired
    );
    let changed = e.bind_plan(
        Version {
            policy_revision: 7,
            ..version(s)
        },
        pair(&g),
        RULES,
        |_, _| true,
    )?;
    assert_eq!(
        w.checked_rows(
            read,
            &[Input {
                plan: &changed,
                ..input
            }]
        )
        .unwrap_err(),
        Recheck::Order
    );
    let new_loc = live_cases::loc(s, NOW - 500, 46.6702);
    let new_cars = [candidate(&g, &new_loc), cars[1]];
    let mut changed_leases = leases;
    changed_leases[1].duty.session_revision += 1;
    for edited in [
        Input {
            leases: &changed_leases,
            ..input
        },
        Input {
            candidates: &new_cars,
            ..input
        },
        Input {
            leases: &leases[..1],
            candidates: &cars[..1],
            ..input
        },
        Input {
            leases: &[leases[1], leases[0]],
            candidates: &[cars[1], cars[0]],
            ..input
        },
    ] {
        assert_eq!(
            w.checked_rows(read, &[edited]).unwrap_err(),
            Recheck::Supply
        );
    }
    assert!(e
        .prepare_window(
            read,
            &[Input {
                leases: &[leases[1], leases[0]],
                ..input
            }],
            None,
            NOW + 1,
            |_| true
        )
        .is_err());
    assert!(e
        .prepare_window(read, &list, Some(snapshot(&g)?), NOW + 1, |_| true)
        .is_err());
    let w = e.prepare_window(read, &list, None, NOW + 1, |_| false)?;
    assert_eq!(
        w.checked_rows(read, &list)?[0].slots[0].status,
        Status::PolicyRejected
    );
    Ok(())
}

#[test]
fn quote_live_and_ride_exclude_exact_thirty_second_boundary() -> Result<()> {
    let (g, e) = prepared()?;
    let s = live_cases::scope();
    let plan = e.bind_plan(version(s), pair(&g), RULES, |_, _| true)?;
    let loc = live_cases::loc(s, NOW - FRESH_MS + 1, 46.6702);
    let leases = [lease(s)];
    let candidates = [candidate(&g, &loc)];
    let list = [Input {
        plan: &plan,
        leases: &leases,
        candidates: &candidates,
    }];
    let r = read(s, &g);
    let w = e.prepare_window(r, &list, None, NOW + 10_000, |_| true)?;
    assert_eq!(w.expires_at_ms(), NOW + 1);
    assert_eq!(w.checked_rows(r, &list)?[0].slots[0].status, Status::Quoted);
    let stale = Read {
        now_ms: NOW + 1,
        ..r
    };
    assert_eq!(w.checked_rows(stale, &list).unwrap_err(), Recheck::Expired);
    let later = e.prepare_window(stale, &list, None, NOW + 10_000, |_| true)?;
    assert_eq!(
        later.checked_rows(stale, &list)?[0].slots[0].status,
        Status::StaleFix
    );
    let full = |t| {
        e.directed_ride(
            plan.ride_request(s.vehicle_id, 0),
            plan.stops(),
            driver(&g, &loc),
            Some(loc.clone()),
            None,
            t,
        )
    };
    full(NOW)?;
    assert!(matches!(
        full(NOW + 1),
        Err(RouteEtaError::Estimate(EtaError::VehicleUnavailable))
    ));
    // The original V1 contract continues to accept exactly 30 seconds.
    e.ride(plan.ride_request(s.vehicle_id, 0), Some(loc), None, NOW + 1)?;
    Ok(())
}

#[test]
fn future_and_expiring_traffic_and_leases_limit_the_decision() -> Result<()> {
    let (g, e) = prepared()?;
    let s = live_cases::scope();
    let plan = e.bind_plan(version(s), pair(&g), RULES, |_, _| true)?;
    let loc = live_cases::loc(s, NOW - 100, 46.6702);
    let candidates = [candidate(&g, &loc)];
    for (at, remaining, expected) in [
        (NOW + 300, 900, 300),
        (NOW - TTL_MS + 300, 900, 300),
        (NOW, 200, 200),
    ] {
        let leases = [Lease {
            until_ms: NOW + remaining,
            ..lease(s)
        }];
        let list = [Input {
            plan: &plan,
            leases: &leases,
            candidates: &candidates,
        }];
        let r = Read {
            traffic_as_of_ms: Some(at),
            ..read(s, &g)
        };
        let w = e.prepare_window(
            r,
            &list,
            Some(live_cases::traffic(&g, at, 80)?),
            NOW + 10_000,
            |_| true,
        )?;
        assert_eq!(w.expires_at_ms(), NOW + expected);
        assert!(w
            .checked_rows(
                Read {
                    now_ms: NOW + expected - 1,
                    ..r
                },
                &list
            )
            .is_ok());
        assert_eq!(
            w.checked_rows(
                Read {
                    now_ms: NOW + expected,
                    ..r
                },
                &list
            )
            .unwrap_err(),
            Recheck::Expired
        );
    }
    Ok(())
}

#[test]
fn display_separates_observation_animation_and_eta_expiries() -> Result<()> {
    let (g, e) = prepared()?;
    let s = live_cases::scope();
    let mut session = live_cases::session(&g, &e, s)?;
    let mut t = e.tracker(s, &[])?;
    let mut a = live_cases::loc(s, NOW - 2000, 46.67012);
    a.record.fix.speed_mps = Some(8.);
    a.record.fix.heading_deg = Some(90.);
    let mut b = live_cases::loc(s, NOW, 46.67028);
    b.record.fix.coordinate.lat += 0.00001;
    let obs = |i, loc| Sample {
        scope: s,
        sequence: i,
        location: loc,
        now_ms: NOW + 100,
    };
    let first = t.observe(&e, obs(1, &a))?;
    let current = t.observe(&e, obs(2, &b))?;
    let eta = t.update_eta(
        &e,
        current.cursor(),
        &mut session,
        None,
        NOW + 100,
        |_, _| true,
    )?;
    let r = passenger::Read {
        scope: s,
        graph_sha256: g.sha(),
        latest: current.cursor(),
        known: Some(first.cursor()),
        traffic_as_of_ms: None,
        now_ms: NOW + 100,
    };
    let frame = |r| t.passenger_frame(r, Some(&eta));
    let view = frame(r).unwrap();
    assert_eq!(view.observed.coordinate, b.record.fix.coordinate);
    assert!(view.arrival.is_some());
    assert_ne!(
        view.playback.unwrap().intervals[0].geometry.last(),
        Some(&b.record.fix.coordinate)
    );
    assert!(frame(passenger::Read {
        now_ms: NOW + 3000,
        ..r
    })
    .unwrap()
    .playback
    .is_none());
    assert!(frame(passenger::Read {
        now_ms: eta.refresh_at_ms,
        ..r
    })
    .unwrap()
    .arrival
    .is_none());
    assert!(frame(passenger::Read {
        traffic_as_of_ms: Some(NOW),
        ..r
    })
    .unwrap()
    .arrival
    .is_none());
    assert!(frame(passenger::Read {
        now_ms: NOW + FRESH_MS - 1,
        ..r
    })
    .is_some());
    assert!(frame(passenger::Read {
        now_ms: NOW + FRESH_MS,
        ..r
    })
    .is_none());
    assert!(frame(passenger::Read {
        latest: first.cursor(),
        ..r
    })
    .is_none());
    assert!(frame(passenger::Read {
        graph_sha256: "rolled",
        ..r
    })
    .is_none());
    assert!(frame(passenger::Read {
        scope: Scope {
            assignment_id: Uuid::new_v4(),
            ..s
        },
        ..r
    })
    .is_none());
    assert!(frame(passenger::Read { known: None, ..r })
        .unwrap()
        .playback
        .is_none());
    Ok(())
}
