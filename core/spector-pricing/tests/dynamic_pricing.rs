use spector_core::{
    contracts::{PolicyIdentity, RouteEvaluation, Sha256Hex, TrafficValidity, TrafficWindow},
    RuntimeMode, TenantId,
};
use spector_eta::EstimateBasis;
use spector_fleet::ServiceClass;
use spector_pricing::*;
use spector_telemetry::Coordinate;
use spector_traffic::SnapshotStatus;
use uuid::Uuid;

const NOW: i64 = 1_800_000_000_000;
fn range(low: u32, central: u32, high: u32) -> Range {
    Range { low, central, high }
}
struct Fixture {
    tariff: Tariff,
    route: Evidence,
    policy: DynamicPricingPolicy,
    balance: PricingBalance,
    forecast: QuoteExposureForecast,
    elasticity: ElasticityEvidence,
}
impl Fixture {
    fn new() -> Self {
        let graph = Sha256Hex::parse(&"a".repeat(64)).unwrap();
        let tenant = TenantId::new(Uuid::from_u128(42)).unwrap();
        let tariff_id = Uuid::from_u128(3);
        let scope = PricingScope {
            tenant,
            market: Market::Riyadh,
            market_label: "riyadh".into(),
            zone_id: "olaya".into(),
            service_class: ServiceClass::Comfort,
            graph_sha256: graph.clone(),
            balance_policy_id: "riyadh-v3".into(),
            balance_policy_version: 3,
            tariff_id,
            tariff_version: 1,
            cohort_id: "gross-3000-comfort".into(),
            reference_gross_halalas: 3000,
        };
        let a = Coordinate {
            lon: 46.67,
            lat: 24.70,
        };
        let b = Coordinate {
            lon: 46.68,
            lat: 24.71,
        };
        let tariff = Tariff {
            id: tariff_id,
            code: "riyadh-shadow".into(),
            version: 1,
            market: Market::Riyadh,
            service_class: ServiceClass::Comfort,
            kind: FareKind::AppUpfront,
            source: PolicySource::Synthetic,
            approval_ref: "synthetic".into(),
            graph_sha256: graph.as_str().into(),
            valid_from_ms: NOW - 60_000,
            valid_until_ms: NOW + 60_000,
            quote_ttl_seconds: 120,
            base_halalas: 600,
            per_km_halalas: 200,
            per_minute_halalas: 100,
            booking_halalas: 0,
            fixed_discount_halalas: 0,
            multiplier_bps: 10_000,
            max_multiplier_bps: 18_000,
            min_halalas: 1000,
            max_halalas: 5000,
            tax: TaxPolicy {
                mode: TaxMode::Inclusive,
                vat_bps: 1500,
                treatment_ref: "scenario-tax".into(),
            },
            platform_share_bps: 2000,
            avoid_tolls: true,
            terms: Some(FareTerms {
                schema_version: 2,
                currency: CURRENCY.into(),
                scope: FareScope::Local {
                    area: FareZone {
                        lon_e6: 46_670_000,
                        lat_e6: 24_700_000,
                        radius_m: 10_000,
                    },
                },
                price_model: PriceModel::DistanceTime,
                max_route_m: 30000,
                max_route_seconds: 3600,
                max_snap_m: 30,
                rider_ceiling_halalas: 5000,
                fees: vec![],
                adjustment: None,
                waiting_grace_seconds: 0,
                waiting_per_minute_halalas: 0,
                cancellation_grace_seconds: 120,
                cancellation_nominal_halalas: 0,
                adapters: vec![],
            }),
        };
        let route = Evidence {
            graph_sha256: graph.as_str().into(),
            origin: a,
            destination: b,
            distance_m: 7000,
            driving_seconds: 600,
            traffic_status: SnapshotStatus::Fresh,
            traffic_as_of_ms: Some(NOW - 1000),
            estimate_basis: EstimateBasis::FleetProbes,
            evaluated_at_ms: NOW - 100,
            uses_toll_road: false,
            snaps: Some(RouteSnaps {
                origin: a,
                destination: b,
            }),
        };
        let policy = DynamicPricingPolicy {
            schema_version: 1,
            id: "shadow-v1".into(),
            version: 1,
            scope: scope.clone(),
            source: PolicySource::Synthetic,
            approval_ref: "scenario-policy".into(),
            valid_from_ms: NOW - 60_000,
            valid_until_ms: NOW + 60_000,
            min_factor_bps: 8000,
            max_factor_bps: 15000,
            grid_step_bps: 500,
            max_change_bps: 2000,
            cooldown_ms: 30_000,
            surplus_below_bps: 8000,
            scarcity_above_bps: 12000,
            min_served_retention_bps: 9800,
            min_conversion_retention_bps: 7000,
            min_supplier_retention_bps: 9800,
            min_gain_millihalalas: 100,
            platform_variable_cost_halalas: 200,
            supplier_floor_halalas: 1000,
            allow_static_sandbox: false,
        };
        let balance = PricingBalance {
            schema_version: 1,
            scope: scope.clone(),
            mode: RuntimeMode::Sandbox,
            status: BalanceStatus::Ready,
            zone: ZoneBounds {
                min_lon: 46.60,
                min_lat: 24.65,
                max_lon: 46.75,
                max_lat: 24.80,
            },
            as_of_ms: NOW - 500,
            rechecked_at_ms: Some(NOW - 200),
            valid_until_ms: Some(NOW + 4500),
            horizon_seconds: 300,
            protected: false,
            approved_probe: true,
            idle_census_censored: false,
            open_online_requests: Some(5),
            local_modeled_unmatched_exact: Some(0),
            local_probe_reachable: Some(15),
            global_exclusive_matches: Some(5),
            global_modeled_unmatched_exact: Some(0),
            global_eligible_pool: Some(25),
            uncertain_cells: 0,
            static_baseline_cells: 0,
            mixed_traffic_cells: 0,
            route_evaluation: Some(RouteEvaluation {
                schema_version: 1,
                policy: PolicyIdentity {
                    id: spector_eta::POLICY.into(),
                    schema_version: spector_eta::SCHEMA,
                },
                graph_sha256: graph.clone(),
                evaluated_at_ms: NOW - 300,
                traffic_status: TrafficValidity::Fresh,
                traffic_window: Some(TrafficWindow {
                    graph_sha256: graph,
                    as_of_ms: NOW - 1000,
                    expires_at_ms: NOW + 10_000,
                }),
            }),
        };
        let forecast = QuoteExposureForecast {
            scope: scope.clone(),
            source: PolicySource::Synthetic,
            evidence_ref: "synthetic-exposures".into(),
            as_of_ms: NOW - 500,
            horizon_end_ms: NOW + 299_500,
            new_exposures_milli: range(40_000, 45_000, 50_000),
            heldout_windows: 0,
            model_mae_milli: 0,
            naive_mae_milli: 0,
        };
        let elasticity = ElasticityEvidence {
            scope,
            evidence_ref: "synthetic-response".into(),
            observed_from_ms: NOW - 10_000,
            observed_until_ms: NOW - 1000,
            valid_until_ms: NOW + 60_000,
            source: ElasticitySource::Synthetic {
                assumptions: ElasticityAssumption {
                    control_conversion_ppm: range(650_000, 700_000, 750_000),
                    discount_elasticity_bps: range(20_000, 25_000, 30_000),
                    uplift_elasticity_bps: range(5000, 10_000, 15_000),
                    min_gross_ratio_bps: 8000,
                    max_gross_ratio_bps: 15000,
                },
            },
        };
        Self {
            tariff,
            route,
            policy,
            balance,
            forecast,
            elasticity,
        }
    }
    fn run_at(
        &self,
        mode: RuntimeMode,
        now: i64,
        prev: Option<&PreviousRecommendation>,
    ) -> PricingDecision {
        dynamic_price(DynamicPricingInput {
            policy: &self.policy,
            tariff: &self.tariff,
            route: &self.route,
            balance: &self.balance,
            forecast: &self.forecast,
            elasticity: &self.elasticity,
            previous: prev,
            tenant: self.policy.scope.tenant,
            mode,
            now_ms: now,
        })
    }
    fn run(&self) -> PricingDecision {
        self.run_at(RuntimeMode::Sandbox, NOW, None)
    }
    fn surplus(&mut self) {
        self.forecast.new_exposures_milli = range(4000, 5000, 6000);
        self.balance.local_probe_reachable = Some(25);
    }
    fn assumptions(&mut self) -> &mut ElasticityAssumption {
        match &mut self.elasticity.source {
            ElasticitySource::Synthetic { assumptions } => assumptions,
            _ => unreachable!(),
        }
    }
}
#[test]
fn scarcity_uplift_improves_contribution_without_inventing_supply() {
    let f = Fixture::new();
    let d = f.run();
    assert_eq!(d.reason, PricingReason::RecommendedUplift);
    assert_eq!(d.remaining_probe_capacity_lower_bound, Some(10));
    assert_eq!(d.traffic_basis, Some(PricingTrafficBasis::LiveFleetProbes));
    let a = d.baseline.unwrap();
    let b = d.selected.unwrap();
    assert!(b.fare.total_halalas > a.fare.total_halalas);
    assert_eq!(b.central.served_milli, a.central.served_milli);
    assert!(b.central.unserved_milli < a.central.unserved_milli);
    assert!(b.worst_gain_millihalalas > 0);
    println!("synthetic scarcity: reference={} selected={} factor={} served_milli={} gain_floor_millihalalas={}", a.fare.total_halalas, b.fare.total_halalas, b.factor_bps, b.central.served_milli, b.worst_gain_millihalalas);
    assert!(b.factor_bps <= 12000);
    assert_eq!(f.tariff.multiplier_bps, 10000);
    assert!(d.advisory_only && !d.binding && !d.automatic_price_adjustment);
    assert!(d.valid_until_ms.unwrap() <= NOW + 4500);
}
#[test]
fn surplus_discount_can_increase_trips_and_supplier_proceeds() {
    let mut f = Fixture::new();
    f.surplus();
    let d = f.run();
    assert_eq!(d.reason, PricingReason::RecommendedDiscount);
    let a = d.baseline.unwrap();
    let b = d.selected.unwrap();
    assert!(b.fare.total_halalas < a.fare.total_halalas);
    assert!(b.central.served_milli > a.central.served_milli);
    assert!(b.central.supplier_proceeds_millihalalas >= a.central.supplier_proceeds_millihalalas);
    assert!(b.worst_gain_millihalalas >= 100);
    println!("synthetic surplus: reference={} selected={} factor={} served_milli {} -> {} gain_floor_millihalalas={}", a.fare.total_halalas, b.fare.total_halalas, b.factor_bps, a.central.served_milli, b.central.served_milli, b.worst_gain_millihalalas);
    assert_eq!(
        b.fare.net_halalas + b.fare.vat_halalas,
        b.fare.total_halalas
    );
    assert_eq!(
        b.fare.indicative_platform_halalas + b.fare.indicative_supplier_halalas,
        b.fare.net_halalas
    );
    assert_eq!(f.tariff.fixed_discount_halalas, 0);
}
#[test]
fn no_false_surge_on_zero_unknown_or_partial_capacity() {
    let mut f = Fixture::new();
    f.balance.local_probe_reachable = Some(5);
    assert_eq!(f.run().reason, PricingReason::NoRemainingCapacity);
    f.balance.local_probe_reachable = None;
    assert_eq!(f.run().reason, PricingReason::IncompleteBalance);
    f.balance.local_probe_reachable = Some(15);
    f.balance.status = BalanceStatus::PartialRouteEvidence;
    assert_eq!(f.run().reason, PricingReason::IncompleteBalance);
    f.balance.status = BalanceStatus::Ready;
    f.balance.idle_census_censored = true;
    assert_eq!(f.run().reason, PricingReason::IncompleteBalance);
    f.balance.idle_census_censored = false;
    f.balance.uncertain_cells = 1;
    assert_eq!(f.run().reason, PricingReason::IncompleteBalance);
}
#[test]
fn rejects_protected_stale_wrong_scope_and_graph() {
    let mut f = Fixture::new();
    f.balance.protected = true;
    assert_eq!(f.run().reason, PricingReason::ProtectedZone);
    f.balance.protected = false;
    f.balance.valid_until_ms = Some(NOW);
    assert_eq!(f.run().reason, PricingReason::StaleBalance);
    f.balance.valid_until_ms = Some(NOW + 4500);
    f.balance.scope.tenant = TenantId::new(Uuid::from_u128(99)).unwrap();
    assert_eq!(f.run().reason, PricingReason::ScopeMismatch);
    f.balance.scope = f.policy.scope.clone();
    f.route.graph_sha256 = "b".repeat(64);
    assert_eq!(f.run().reason, PricingReason::ScopeMismatch);
}
#[test]
fn strict_traffic_and_explicit_sandbox_static() {
    let mut f = Fixture::new();
    f.balance.static_baseline_cells = 1;
    assert_eq!(f.run().reason, PricingReason::TrafficInsufficient);
    f.policy.allow_static_sandbox = true;
    assert_eq!(f.run().reason, PricingReason::RecommendedUplift);
    f.balance.route_evaluation.as_mut().unwrap().policy.id = "wrong-policy".into();
    assert_eq!(f.run().reason, PricingReason::TrafficInsufficient);
}
#[test]
fn stable_market_and_weak_response_do_not_change_price() {
    let mut f = Fixture::new();
    f.forecast.new_exposures_milli = range(13_000, 14_000, 15_000);
    assert_eq!(f.run().reason, PricingReason::Balanced);
    f.surplus();
    f.assumptions().discount_elasticity_bps = range(0, 0, 100);
    let d = f.run();
    assert_eq!(d.reason, PricingReason::NoRobustImprovement);
    assert_eq!(d.selected.unwrap().factor_bps, 10000);
}
#[test]
fn no_discount_if_any_local_backlog_unmatched() {
    let mut f = Fixture::new();
    f.surplus();
    f.balance.local_modeled_unmatched_exact = Some(1);
    f.balance.global_modeled_unmatched_exact = Some(1);
    assert_eq!(f.run().reason, PricingReason::Balanced);
}
#[test]
fn fare_ceiling_floor_and_stacked_or_meter_tariffs() {
    let mut f = Fixture::new();
    f.tariff.max_halalas = 3000;
    assert_eq!(f.run().reason, PricingReason::NoRobustImprovement);
    f.tariff.max_halalas = 5000;
    f.tariff.min_halalas = 3000;
    f.surplus();
    assert_eq!(f.run().reason, PricingReason::NoRobustImprovement);
    f.tariff.fixed_discount_halalas = 10;
    assert_eq!(f.run().reason, PricingReason::TariffNotEligible);
    f.tariff.fixed_discount_halalas = 0;
    f.tariff.kind = FareKind::MeterEstimate;
    assert_eq!(f.run().reason, PricingReason::TariffNotEligible);
}
#[test]
fn invalid_calibration_or_forecast_never_carries_previous_surcharge() {
    let mut f = Fixture::new();
    let prev = PreviousRecommendation {
        scope: f.policy.scope.clone(),
        policy_id: f.policy.id.clone(),
        policy_version: 1,
        factor_bps: 11000,
        changed_at_ms: NOW - 1000,
    };
    let d = f.run_at(RuntimeMode::Sandbox, NOW, Some(&prev));
    assert_eq!(d.selected.unwrap().factor_bps, 11000);
    f.elasticity.valid_until_ms = NOW;
    let d = f.run_at(RuntimeMode::Sandbox, NOW, Some(&prev));
    assert_eq!(d.reason, PricingReason::ElasticityUnavailable);
    assert!(d.selected.is_none());
    f.elasticity.valid_until_ms = NOW + 1000;
    f.forecast.as_of_ms = NOW - 10_000;
    assert_eq!(f.run().reason, PricingReason::ForecastUnavailable);
}
#[test]
fn calibrated_response_requires_two_significant_directions() {
    let mut f = Fixture::new();
    let discount = ExposureArm {
        gross_ratio_bps: 8000,
        exposures: 100_000,
        accepted: 80_000,
    };
    let control = ExposureArm {
        gross_ratio_bps: 10000,
        exposures: 100_000,
        accepted: 60_000,
    };
    let uplift = ExposureArm {
        gross_ratio_bps: 12500,
        exposures: 100_000,
        accepted: 46_000,
    };
    f.elasticity.source = ElasticitySource::ControlledExperiment {
        experiment_ref: "approved-aggregate".into(),
        randomized_comparable_disjoint: true,
        discount,
        control,
        uplift,
    };
    let m = estimate_elasticity(&f.elasticity, RuntimeMode::Production, NOW).unwrap();
    assert!(m.calibrated);
    assert!((11000..14000).contains(&m.discount_elasticity_bps.central));
    assert!((10000..14000).contains(&m.uplift_elasticity_bps.central));
    assert!(estimate_elasticity(&f.elasticity, RuntimeMode::Sandbox, NOW).is_none());
    f.elasticity.source = ElasticitySource::ControlledExperiment {
        experiment_ref: "weak".into(),
        randomized_comparable_disjoint: true,
        discount: ExposureArm {
            accepted: 60_001,
            ..discount
        },
        control,
        uplift,
    };
    assert!(estimate_elasticity(&f.elasticity, RuntimeMode::Production, NOW).is_none());
}
#[test]
fn production_shadow_needs_attested_inputs_and_quality() {
    let mut f = Fixture::new();
    assert_eq!(
        f.run_at(RuntimeMode::Production, NOW, None).reason,
        PricingReason::InvalidPolicy
    );
    f.policy.source = PolicySource::OperatorAttested;
    f.tariff.source = PolicySource::OperatorAttested;
    f.balance.mode = RuntimeMode::Production;
    f.forecast.source = PolicySource::OperatorAttested;
    assert_eq!(
        f.run_at(RuntimeMode::Production, NOW, None).reason,
        PricingReason::ForecastUnavailable
    );
    f.forecast.heldout_windows = 48;
    f.forecast.naive_mae_milli = 1000;
    f.forecast.model_mae_milli = 900;
    assert_eq!(
        f.run_at(RuntimeMode::Production, NOW, None).reason,
        PricingReason::ElasticityUnavailable
    );
    f.elasticity.source = ElasticitySource::ControlledExperiment {
        experiment_ref: "synthetic-test-for-shadow-gating".into(),
        randomized_comparable_disjoint: true,
        discount: ExposureArm {
            gross_ratio_bps: 8000,
            exposures: 100_000,
            accepted: 80_000,
        },
        control: ExposureArm {
            gross_ratio_bps: 10000,
            exposures: 100_000,
            accepted: 60_000,
        },
        uplift: ExposureArm {
            gross_ratio_bps: 12500,
            exposures: 100_000,
            accepted: 46_000,
        },
    };
    let d = f.run_at(RuntimeMode::Production, NOW, None);
    assert_eq!(d.reason, PricingReason::RecommendedUplift);
    assert!(d.advisory_only && !d.automatic_price_adjustment && !d.binding);
}
#[test]
fn cohort_and_route_geography_are_not_interchangeable() {
    let mut f = Fixture::new();
    f.forecast.scope.cohort_id = "different".into();
    assert_eq!(f.run().reason, PricingReason::ScopeMismatch);
    f.forecast.scope = f.policy.scope.clone();
    f.balance.zone.min_lon = 46.671;
    assert_eq!(f.run().reason, PricingReason::IncompleteBalance);
    f.balance.zone.min_lon = 46.6;
    f.tariff.base_halalas += 1;
    assert_eq!(f.run().reason, PricingReason::ReferenceFareMismatch);
}
#[test]
fn determinism_and_bounded_grid_across_scenarios() {
    let mut f = Fixture::new();
    for i in 0..100 {
        f.forecast.new_exposures_milli = range(i * 1000, i * 1000 + 100, i * 1000 + 200);
        let d = f.run();
        assert_eq!(d, f.run());
        assert!(d.evaluated_candidates <= 61);
        if let Some(c) = d.selected {
            assert!((8000..=12000).contains(&c.factor_bps));
            assert!(c.fare.total_halalas <= 5000);
            assert!(c.central.served_milli <= 10_000);
            assert_eq!(
                c.central.accepted_milli,
                c.central.served_milli + c.central.unserved_milli
            );
        }
    }
}

#[test]
fn inconsistent_counts_and_traffic_generations_fail_closed() {
    let mut f = Fixture::new();
    f.balance.global_modeled_unmatched_exact = Some(u32::MAX);
    assert_eq!(f.run().reason, PricingReason::IncompleteBalance);
    f.balance.global_modeled_unmatched_exact = Some(0);
    f.policy.allow_static_sandbox = true;
    f.route.traffic_as_of_ms = Some(NOW - 2000);
    assert_eq!(f.run().reason, PricingReason::TrafficInsufficient);
    f.route.traffic_as_of_ms = Some(NOW - 1000);
    f.balance.mixed_traffic_cells = 1;
    f.policy.allow_static_sandbox = false;
    assert_eq!(f.run().reason, PricingReason::TrafficInsufficient);
}

#[test]
fn competing_global_backlog_blocks_discount() {
    let mut f = Fixture::new();
    f.surplus();
    f.balance.global_modeled_unmatched_exact = Some(1);
    assert_eq!(f.run().reason, PricingReason::Balanced);
}

#[test]
fn no_extrapolation_beyond_calibrated_gross_range_and_supplier_floor() {
    let mut f = Fixture::new();
    f.assumptions().max_gross_ratio_bps = 10_000;
    assert_eq!(f.run().reason, PricingReason::NoRobustImprovement);
    f.assumptions().max_gross_ratio_bps = 15_000;
    f.policy.supplier_floor_halalas = 10_000;
    assert_eq!(f.run().reason, PricingReason::NoRobustImprovement);
}

#[test]
fn explicit_static_missing_traffic_not_as_live() {
    let mut f = Fixture::new();
    let r = f.balance.route_evaluation.as_mut().unwrap();
    r.traffic_status = TrafficValidity::Missing;
    r.traffic_window = None;
    f.route.traffic_status = SnapshotStatus::Missing;
    f.route.traffic_as_of_ms = None;
    f.route.estimate_basis = EstimateBasis::StaticBaseline;
    f.balance.static_baseline_cells = 10;
    assert_eq!(f.run().reason, PricingReason::TrafficInsufficient);
    f.policy.allow_static_sandbox = true;
    assert_eq!(f.run().reason, PricingReason::RecommendedUplift);
}

mod driver_supply_cases;
