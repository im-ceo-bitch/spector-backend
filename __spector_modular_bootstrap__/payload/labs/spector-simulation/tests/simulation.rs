use spector_core::RuntimeMode;
use spector_simulation::*;
fn fixture() -> Scenario {
    serde_json::from_str(include_str!(
        "../../../labs/examples/simulation/riyadh-airport.json"
    ))
    .unwrap()
}
fn small() -> Scenario {
    let mut s = fixture();
    s.phases.truncate(1);
    s.phases[0].duration_seconds = 600;
    s.phases[0].requests = 120;
    s
}
#[test]
fn reproducibility_and_accounting() {
    let s = small();
    let a = run(&s, None, &Control::default()).unwrap();
    let b = run(&s, None, &Control::default()).unwrap();
    assert_eq!(a, b);
    assert_eq!(a.runtime_mode, RuntimeMode::Sandbox);
    assert_eq!(a.currency, "SAR");
    assert!(a.synthetic);
    for strategy in [&a.baseline, &a.spector] {
        let m = &strategy.metrics;
        assert_eq!(m.counts.requests, 120);
        assert_eq!(
            m.counts.requests,
            m.counts.assigned + m.counts.no_passenger_route + m.counts.no_eligible_supply
        );
        assert_eq!(
            m.counts.assigned,
            m.counts.completed_by_horizon + m.counts.in_flight_at_horizon
        );
        assert_eq!(
            strategy
                .zones
                .iter()
                .map(|z| z.available_at_horizon as u64)
                .sum::<u64>()
                + m.counts.in_flight_at_horizon,
            u64::from(s.fleet_size())
        );
        assert_eq!(
            m.projected_money.net_halalas + m.projected_money.vat_halalas,
            m.projected_money.gross_halalas
        );
        assert_eq!(
            m.projected_money.platform_halalas + m.projected_money.supplier_halalas,
            m.projected_money.net_halalas
        );
        assert_eq!(
            m.projected_money.supplier_contribution_halalas,
            m.projected_money.supplier_halalas as i64
                - m.projected_money.estimated_variable_cost_halalas as i64
        );
        assert!(m.completed_money.gross_halalas <= m.projected_money.gross_halalas);
        assert!(m.utilization_bps <= 10_000);
    }
    let mut changed = s.clone();
    changed.seed += 1;
    assert_ne!(
        a.workload_sha256,
        run(&changed, None, &Control::default())
            .unwrap()
            .workload_sha256
    );
}
#[test]
fn exact_phase_counts_and_conservation() {
    let mut s = small();
    s.phases[0].requests = 19;
    let mut p = s.phases[0].clone();
    p.requests = 11;
    s.phases.push(p);
    let r = run(&s, None, &Control::default()).unwrap();
    for strategy in [r.baseline, r.spector] {
        assert_eq!(strategy.phases[0].counts.requests, 19);
        assert_eq!(strategy.phases[1].counts.requests, 11);
        assert_eq!(
            strategy
                .zones
                .iter()
                .map(|z| z.origin_counts.requests)
                .sum::<u64>(),
            30
        );
    }
}
#[test]
fn no_route_is_not_a_free_trip() {
    let mut s = small();
    s.phases[0].flows = vec![Flow {
        from: 0,
        to: 1,
        weight: 1,
    }];
    let RouteInput::Assumed { rows } = &mut s.routes else {
        panic!()
    };
    rows[0][1] = None;
    let r = run(&s, None, &Control::default()).unwrap();
    for x in [r.baseline, r.spector] {
        assert_eq!(x.metrics.counts.no_passenger_route, 120);
        assert_eq!(x.metrics.counts.assigned, 0);
        assert_eq!(x.metrics.p95_pickup_seconds, None);
        assert_eq!(x.metrics.pickup_sla_rate_bps, None);
        assert_eq!(x.metrics.projected_money.gross_halalas, 0);
    }
}
#[test]
fn busy_car_cannot_be_dispatched_twice() {
    let mut s = small();
    s.zones.truncate(1);
    s.zones[0].initial_vehicles = 1;
    s.zones[0].local_pickup = Leg {
        meters: 100,
        seconds: 10,
    };
    s.zones[0].local_ride = Leg {
        meters: 1000,
        seconds: 100,
    };
    s.routes = RouteInput::Assumed {
        rows: vec![vec![None]],
    };
    s.phases[0].flows = vec![Flow {
        from: 0,
        to: 0,
        weight: 1,
    }];
    s.phases[0].duration_seconds = 30;
    s.phases[0].requests = 10;
    s.tick_seconds = 10;
    s.batch_size = 4;
    let r = run(&s, None, &Control::default()).unwrap();
    for x in [r.baseline, r.spector] {
        assert_eq!(x.metrics.counts.assigned, 1);
        assert_eq!(x.metrics.counts.no_eligible_supply, 9);
        assert_eq!(x.metrics.counts.in_flight_at_horizon, 1);
        assert_eq!(x.metrics.counts.completed_by_horizon, 0);
        assert_eq!(x.metrics.busy_vehicle_seconds_in_horizon, 20);
        assert_eq!(x.peak_busy_vehicles, 1);
    }
}
#[test]
fn completion_releases_at_destination_on_virtual_clock() {
    let mut s = small();
    s.zones.truncate(2);
    s.zones[0].initial_vehicles = 1;
    s.zones[1].initial_vehicles = 0;
    s.zones[0].local_pickup = Leg {
        meters: 10,
        seconds: 1,
    };
    s.zones[1].local_pickup = Leg {
        meters: 10,
        seconds: 1,
    };
    s.routes = RouteInput::Assumed {
        rows: vec![
            vec![
                None,
                Some(Leg {
                    meters: 100,
                    seconds: 5,
                }),
            ],
            vec![None, None],
        ],
    };
    s.phases = vec![
        Phase {
            name: "out".into(),
            duration_seconds: 30,
            requests: 1,
            traffic_bps: 10000,
            flows: vec![Flow {
                from: 0,
                to: 1,
                weight: 1,
            }],
        },
        Phase {
            name: "at destination".into(),
            duration_seconds: 30,
            requests: 1,
            traffic_bps: 10000,
            flows: vec![Flow {
                from: 1,
                to: 1,
                weight: 1,
            }],
        },
    ];
    s.zones[1].local_ride = Leg {
        meters: 100,
        seconds: 3,
    };
    s.tick_seconds = 10;
    let r = run(&s, None, &Control::default()).unwrap();
    for x in [r.baseline, r.spector] {
        assert_eq!(x.metrics.counts.assigned, 2);
        assert_eq!(x.metrics.counts.completed_by_horizon, 1);
        assert_eq!(x.metrics.counts.in_flight_at_horizon, 1);
        assert_eq!(x.metrics.deadhead_meters, 20);
        assert_eq!(x.metrics.passenger_meters, 200);
    }
}
#[test]
fn invalid_inputs_rejected_before_work() {
    let mut s = small();
    s.zones[0].center.lat = 51.5;
    assert!(s.validate().is_err());
    let mut s = small();
    s.phases[0].requests = 1_000_001;
    assert!(s.validate().is_err());
    let mut s = small();
    s.zones[0].initial_vehicles = u32::MAX;
    assert!(s.validate().is_err());
    let mut s = small();
    s.phases[0].duration_seconds = 601;
    assert!(s.validate().is_err());
    let mut s = small();
    s.tariff.source = spector_pricing::PolicySource::OperatorAttested;
    assert!(s.validate().is_err());
    let mut s = small();
    s.routes = RouteInput::PinnedGraph;
    assert!(matches!(
        run(&s, None, &Control::default()),
        Err(SimulationError::GraphUnavailable)
    ));
}
#[test]
fn cancel_before_work_and_progress_exact() {
    let s = small();
    let c = Control::default();
    c.cancel();
    assert!(matches!(run(&s, None, &c), Err(SimulationError::Cancelled)));
    assert_eq!(c.processed(), 0);
    let c = Control::default();
    let _ = run(&s, None, &c).unwrap();
    assert_eq!(c.processed(), 120);
}
#[test]
fn all_saudi_presets_validate() {
    for json in [
        include_str!("../../../labs/examples/simulation/riyadh-airport.json"),
        include_str!("../../../labs/examples/simulation/jeddah-makkah.json"),
        include_str!("../../../labs/examples/simulation/million-requests.json"),
    ] {
        serde_json::from_str::<Scenario>(json)
            .unwrap()
            .validate()
            .unwrap();
    }
}

#[test]
fn horizon_ledger_never_recognizes_in_flight_fares() {
    let mut s = small();
    s.phases[0].duration_seconds = s.tick_seconds;
    s.phases[0].requests = 1;
    let r = run(&s, None, &Control::default()).unwrap();
    for p in [&r.baseline, &r.spector] {
        let l = p.metrics.horizon_ledger.as_ref().unwrap();
        assert_eq!(l.completed, 0);
        assert_eq!(l.revenue.gross_halalas, 0);
        assert_eq!(l.empty_meters + l.occupied_meters, 0);
        assert_eq!(l.busy_seconds, 0);
        assert!(
            CommercialPolicy::value(l, &CommercialPlan::default())
                .unwrap()
                .cases[1]
                .combined_contribution_halalas
                < 0
        );
    }
}

#[test]
fn economic_revaluation_does_not_change_paired_workload_or_assignments() {
    let mut s = small();
    s.batch_size = 16;
    let plan = BenchmarkPlan {
        version: 1,
        repetitions: 3,
        demand_bps: Some(12000),
        traffic_bps: None,
    };
    let p = CommercialPlan::default();
    let mut q = p.clone();
    q.fleet_per_hour_halalas += 100;
    let a = run_benchmark_commercial(&s, &plan, None, None, Some(&p), &Control::default()).unwrap();
    let b = run_benchmark_commercial(&s, &plan, None, None, Some(&q), &Control::default()).unwrap();
    assert_ne!(a.experiment_sha256, b.experiment_sha256);
    for (v, w) in a.variants.iter().zip(&b.variants) {
        for (x, y) in v.pairs.iter().zip(&w.pairs) {
            assert_eq!(x.baseline, y.baseline);
            assert_eq!(x.spector, y.spector);
            assert_eq!(x.workload_sha256, y.workload_sha256);
            assert_eq!(x.report_sha256, y.report_sha256);
            let x = x.commercial.as_ref().unwrap();
            let y = y.commercial.as_ref().unwrap();
            assert_eq!(x.spector.ledger, y.spector.ledger);
            assert!(
                y.spector.cases[1].combined_contribution_halalas
                    <= x.spector.cases[1].combined_contribution_halalas
            );
        }
    }
}

#[test]
fn commercial_max_seed_arm_report_fits_retention_budget() {
    let mut s = small();
    s.batch_size = 16;
    let plan = BenchmarkPlan {
        version: 1,
        repetitions: 12,
        demand_bps: Some(12500),
        traffic_bps: Some(11000),
    };
    let config = TwinConfig::default();
    let p = CommercialPlan {
        distance_per_km_halalas: 100000,
        busy_per_hour_halalas: 100000,
        fleet_per_hour_halalas: 100000,
        platform_per_completed_halalas: 100000,
        high_cost_bps: 20000,
        ..Default::default()
    };
    let r = run_benchmark_commercial(
        &s,
        &plan,
        Some(&config),
        None,
        Some(&p),
        &Control::default(),
    )
    .unwrap();
    assert_eq!(r.variants.iter().map(|v| v.pairs.len()).sum::<usize>(), 36);
    assert!(serde_json::to_vec(&r).unwrap().len() < 400_000);
}
