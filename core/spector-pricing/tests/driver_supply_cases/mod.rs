use super::*;

struct SupplyFixture {
    market: Fixture,
    policy: IncentivePolicy,
    opportunity: SupplyOpportunity,
    response: SupplyResponseEvidence,
    budget: IncentiveBudget,
}
fn point(net: u32, low: u32, central: u32, high: u32) -> ResponsePoint {
    ResponsePoint {
        net_proxy_halalas: net,
        ready_at_probe_ppm: range(low, central, high),
    }
}
impl SupplyFixture {
    fn new() -> Self {
        let market = Fixture::new();
        let cohort = SupplyCohort {
            scope: market.policy.scope.clone(),
            pricing_policy_id: market.policy.id.clone(),
            pricing_policy_version: market.policy.version,
            incentive_policy_id: "incentive-shadow-v1".into(),
            incentive_policy_version: 1,
            opportunity_cohort_id: "eligible-activation".into(),
            kind: SupplyKind::Activation,
            origin_zone_id: "olaya".into(),
        };
        let policy = IncentivePolicy {
            schema_version: SUPPLY_INCENTIVE_SCHEMA,
            cohort: cohort.clone(),
            source: PolicySource::Synthetic,
            approval_ref: "scenario-incentive-policy".into(),
            valid_from_ms: NOW - 60_000,
            valid_until_ms: NOW + 60_000,
            driver_passthrough_bps: 10_000,
            driver_trip_cost_halalas: 500,
            driver_net_floor_halalas: 100,
            max_bonus_halalas: 300,
            bonus_step_halalas: 50,
            max_bonus_change_halalas: 200,
            cooldown_ms: 30_000,
            max_reservation_halalas: 10_000,
            min_platform_margin_halalas: 25,
            min_incremental_served_milli: 100,
            min_incremental_gain_millihalalas: 100,
            max_candidate_count: 128,
        };
        let opportunity = SupplyOpportunity {
            schema_version: 1,
            cohort: cohort.clone(),
            source: PolicySource::Synthetic,
            opportunity_ref: "synthetic-opportunity".into(),
            roster_ref: "dedup-roster".into(),
            as_of_ms: NOW - 500,
            valid_until_ms: NOW + 4500,
            eligible_pairs: 12,
            complete_uncensored: true,
            unique_disjoint_from_balance: true,
            qualified_opt_in_no_active_trip_or_offer: true,
            duty_and_location_fresh: true,
            origin_protected: false,
            target_probe_approved: true,
            route_ref: "frozen-route-roster".into(),
            route_evaluation: market.balance.route_evaluation.clone().unwrap(),
            route_basis: EstimateBasis::FleetProbes,
            max_deadhead_seconds: 100,
            max_activation_seconds: 60,
            max_deadhead_meters: 1000,
            entry_cost_halalas: 100,
            donor: None,
        };
        let base = calculate(
            &market.tariff,
            RuntimeMode::Sandbox,
            market.route.distance_m,
            market.route.driving_seconds,
            NOW,
        )
        .unwrap();
        let selected = market.run().selected.unwrap().fare;
        let neutral_net = (base.indicative_supplier_halalas - 600) as u32;
        let selected_net = (selected.indicative_supplier_halalas - 600) as u32;
        assert!(selected_net - neutral_net >= 150);
        let response = SupplyResponseEvidence {
            cohort: cohort.clone(),
            evidence_ref: "synthetic-driver-response".into(),
            horizon_seconds: 300,
            observed_from_ms: NOW - 10_000,
            observed_until_ms: NOW - 1000,
            valid_until_ms: NOW + 60_000,
            source: SupplyResponseSource::Synthetic {
                points: vec![
                    point(neutral_net, 50_000, 70_000, 100_000),
                    point(neutral_net + 100, 650_000, 700_000, 750_000),
                    // Split into a different fixture for uplift: monotonic, not a
                    // deliberately discontinuous response across higher signal.
                    point(selected_net, 700_000, 720_000, 760_000),
                    point(selected_net + 100, 920_000, 960_000, 990_000),
                    point(selected_net + 200, 940_000, 970_000, 1_000_000),
                ],
            },
        };
        let budget = IncentiveBudget {
            cohort,
            source: PolicySource::Synthetic,
            budget_ref: "scenario-budget".into(),
            revision: 1,
            as_of_ms: NOW - 300,
            valid_until_ms: NOW + 4500,
            available_halalas: 10_000,
        };
        let mut f = Self {
            market,
            policy,
            opportunity,
            response,
            budget,
        };
        // For price-uplift tests use a cohort with modest natural response
        // until the stronger conditional completion bonus is offered.
        f.points_mut()[1].ready_at_probe_ppm = range(90_000, 100_000, 120_000);
        f.points_mut()[2].ready_at_probe_ppm = range(130_000, 160_000, 200_000);
        f.points_mut()[3].ready_at_probe_ppm = range(750_000, 800_000, 850_000);
        f.points_mut()[4].ready_at_probe_ppm = range(800_000, 850_000, 900_000);
        f
    }
    fn points_mut(&mut self) -> &mut Vec<ResponsePoint> {
        match &mut self.response.source {
            SupplyResponseSource::Synthetic { points } => points,
            _ => panic!("fixture model"),
        }
    }
    fn run_at(
        &self,
        mode: RuntimeMode,
        now: i64,
        previous: Option<&PreviousIncentive>,
    ) -> IncentiveDecision {
        driver_supply_incentive(DriverSupplyInput {
            pricing: DynamicPricingInput {
                policy: &self.market.policy,
                tariff: &self.market.tariff,
                route: &self.market.route,
                balance: &self.market.balance,
                forecast: &self.market.forecast,
                elasticity: &self.market.elasticity,
                previous: None,
                tenant: self.market.policy.scope.tenant,
                mode,
                now_ms: now,
            },
            policy: &self.policy,
            opportunity: &self.opportunity,
            response: &self.response,
            budget: &self.budget,
            previous,
        })
    }
    fn run(&self) -> IncentiveDecision {
        self.run_at(RuntimeMode::Sandbox, NOW, None)
    }
    fn empty_balance(&mut self) {
        let b = &mut self.market.balance;
        b.local_probe_reachable = Some(0);
        b.global_eligible_pool = Some(0);
        b.global_exclusive_matches = Some(0);
        b.open_online_requests = Some(5);
        b.local_modeled_unmatched_exact = Some(5);
        b.global_modeled_unmatched_exact = Some(5);
        b.route_evaluation = None;
        // direct activation response with high uptake on a +100 halala offer
        let anchor = self.points_mut()[0].net_proxy_halalas;
        *self.points_mut() = vec![
            point(anchor, 50_000, 70_000, 100_000),
            point(anchor + 100, 800_000, 850_000, 900_000),
            point(anchor + 200, 900_000, 920_000, 950_000),
        ];
    }
    fn reposition(&mut self) {
        let mut cohort = self.policy.cohort.clone();
        cohort.kind = SupplyKind::Reposition;
        cohort.origin_zone_id = "north-donor".into();
        self.policy.cohort = cohort.clone();
        self.opportunity.cohort = cohort.clone();
        self.response.cohort = cohort.clone();
        self.budget.cohort = cohort.clone();
        self.opportunity.donor = Some(DonorGuard {
            tenant: cohort.scope.tenant,
            market: cohort.scope.market,
            source: PolicySource::Synthetic,
            origin_zone_id: cohort.origin_zone_id,
            origin_policy_id: "donor-policy".into(),
            origin_policy_version: 1,
            graph_sha256: cohort.scope.graph_sha256,
            market_label: cohort.scope.market_label,
            service_class: cohort.scope.service_class,
            evidence_ref: "verified-donor".into(),
            as_of_ms: NOW - 500,
            valid_until_ms: NOW + 4500,
            protected: false,
            complete_and_route_confirmed: true,
            spare_after_demand: 20,
            mandatory_reserve: 5,
            already_committed: 3,
        });
    }
}
#[test]
fn supply_price_only_reaction_and_profitable_completion_bonus() {
    let f = SupplyFixture::new();
    let d = f.run();
    assert_eq!(
        d.reason,
        IncentiveReason::RecommendedCompletionBonus,
        "{d:?}"
    );
    assert_eq!(d.pricing_factor_bps, Some(12_000));
    assert_eq!(d.rider_gross_halalas, Some(3600));
    let delta = d.price_only_response_delta_milli.unwrap();
    assert!(delta[0] > 0 && delta[1] > 0);
    let baseline = d.baseline.unwrap();
    let selected = d.selected.unwrap();
    assert_eq!(selected.driver_signal.bonus_halalas, 100);
    assert_eq!(selected.required_reservation_halalas, 1200);
    assert!(selected.served_new_milli > baseline.served_new_milli);
    assert!(selected.worst_tested_incremental_gain_millihalalas > 0);
    assert!(selected.worst_tested_gain_vs_neutral_millihalalas.unwrap() >= 0);
    assert_eq!(selected.estimated_bonus_cost_millihalalas, 960_000);
    assert!(
        d.advisory_only
            && !d.binding
            && !d.automatic_payout
            && !d.automatic_driver_contact
            && !d.automatic_reposition
    );
    assert!(d.requires_atomic_budget_reservation);
    assert_eq!(d.traffic_basis, Some(PricingTrafficBasis::LiveFleetProbes));
    assert_eq!(f.market.tariff.multiplier_bps, 10_000);
    assert_eq!(f.budget.available_halalas, 10_000);
    println!("synthetic uplift: fare={} driver_net {} -> {} bonus={} natural={} modeled={} reserve={} worst_gain={}",
        d.rider_gross_halalas.unwrap(),baseline.driver_signal.driver_net_proxy_halalas,selected.driver_signal.driver_net_proxy_halalas,
        selected.driver_signal.bonus_halalas,baseline.served_new_milli,selected.served_new_milli,
        selected.required_reservation_halalas,selected.worst_tested_incremental_gain_millihalalas);
}
#[test]
fn supply_empty_pool_can_offer_neutral_bonus_without_fake_surge_or_backlog_double_count() {
    let mut f = SupplyFixture::new();
    f.empty_balance();
    let d = f.run();
    assert_eq!(d.pricing_reason, PricingReason::NoRemainingCapacity);
    assert_eq!(d.pricing_factor_bps, Some(10_000));
    assert_eq!(d.rider_gross_halalas, Some(3000));
    assert_eq!(
        d.reason,
        IncentiveReason::RecommendedCompletionBonus,
        "{d:?}"
    );
    let s = d.selected.unwrap();
    assert_eq!(d.existing_capacity_proxy, Some(0));
    assert_eq!(s.pending_backlog_reserved_milli, 5000);
    assert_eq!(
        s.new_capacity_proxy_milli,
        s.driver_signal.reachable_pairs_milli.unwrap().central as u64 - 5000
    );
    assert!(s.worst_tested_incremental_gain_millihalalas > 0);
    println!("synthetic zero-supply: rider={} bonus={} pending_reserved={} new_served={} cost={} reserve={} gain_floor={}",
        d.rider_gross_halalas.unwrap(),s.driver_signal.bonus_halalas,s.pending_backlog_reserved_milli,s.served_new_milli,
        s.estimated_bonus_cost_millihalalas,s.required_reservation_halalas,s.worst_tested_incremental_gain_millihalalas);
}
#[test]
fn supply_no_bonus_without_incremental_demand_or_response() {
    let mut f = SupplyFixture::new();
    let current = f.points_mut()[2].ready_at_probe_ppm;
    f.points_mut()[3].ready_at_probe_ppm = current;
    f.points_mut()[4].ready_at_probe_ppm = current;
    let d = f.run();
    assert_eq!(d.reason, IncentiveReason::NoRobustImprovement);
    assert_eq!(d.selected.unwrap().driver_signal.bonus_halalas, 0);
    f = SupplyFixture::new();
    f.market.forecast.new_exposures_milli = range(0, 500, 1000);
    // Neutral/small discount requires model support; cannot pay for creating
    // supply in a zero-demand cohort, regardless of response curve.
    assert_ne!(f.run().reason, IncentiveReason::RecommendedCompletionBonus);
}
#[test]
fn supply_budget_is_hard_not_expected_and_versioned() {
    let mut f = SupplyFixture::new();
    f.budget.available_halalas = 1199;
    assert_eq!(f.run().reason, IncentiveReason::NoRobustImprovement);
    f.budget.available_halalas = 1200;
    let d = f.run();
    assert_eq!(d.selected.unwrap().required_reservation_halalas, 1200);
    f.budget.revision = 0;
    assert_eq!(f.run().reason, IncentiveReason::BudgetUnavailable);
    f.budget.revision = 1;
    f.budget.valid_until_ms = NOW;
    assert_eq!(f.run().reason, IncentiveReason::BudgetUnavailable);
}
#[test]
fn supply_donor_reserve_and_tenant_identity_protection() {
    let mut f = SupplyFixture::new();
    f.reposition();
    assert_eq!(f.run().reason, IncentiveReason::RecommendedCompletionBonus);
    f.opportunity.donor.as_mut().unwrap().already_committed = 4;
    assert_eq!(f.run().reason, IncentiveReason::InvalidDonor);
    f.opportunity.donor.as_mut().unwrap().already_committed = 3;
    f.opportunity.donor.as_mut().unwrap().tenant = TenantId::new(Uuid::from_u128(100)).unwrap();
    assert_eq!(f.run().reason, IncentiveReason::InvalidDonor);
    f.opportunity.donor.as_mut().unwrap().tenant = f.policy.cohort.scope.tenant;
    f.opportunity.donor.as_mut().unwrap().protected = true;
    assert_eq!(f.run().reason, IncentiveReason::InvalidDonor);
}
#[test]
fn supply_rejects_unqualified_duplicate_censored_or_active_rosters() {
    let mut f = SupplyFixture::new();
    f.opportunity.unique_disjoint_from_balance = false;
    assert_eq!(f.run().reason, IncentiveReason::IncompleteOpportunity);
    f.opportunity.unique_disjoint_from_balance = true;
    f.opportunity.qualified_opt_in_no_active_trip_or_offer = false;
    assert_eq!(f.run().reason, IncentiveReason::IncompleteOpportunity);
    f.opportunity.qualified_opt_in_no_active_trip_or_offer = true;
    f.opportunity.complete_uncensored = false;
    assert_eq!(f.run().reason, IncentiveReason::IncompleteOpportunity);
    f.opportunity.complete_uncensored = true;
    f.opportunity.eligible_pairs = 129;
    assert_eq!(f.run().reason, IncentiveReason::IncompleteOpportunity);
    f.opportunity.eligible_pairs = 0;
    assert_eq!(f.run().reason, IncentiveReason::NoEligiblePairs);
}
#[test]
fn supply_requires_proof_and_binding_scope_even_with_zero_cars() {
    let mut f = SupplyFixture::new();
    f.empty_balance();
    f.opportunity.route_evaluation.graph_sha256 = Sha256Hex::parse(&"b".repeat(64)).unwrap();
    assert_eq!(f.run().reason, IncentiveReason::TrafficInsufficient);
    f.opportunity.route_evaluation.graph_sha256 = f.policy.cohort.scope.graph_sha256.clone();
    f.opportunity.route_evaluation.evaluated_at_ms = NOW + 1;
    assert_eq!(f.run().reason, IncentiveReason::TrafficInsufficient);
    f.opportunity.route_evaluation.evaluated_at_ms = NOW - 300;
    f.opportunity.max_activation_seconds = 250;
    assert_eq!(f.run().reason, IncentiveReason::IncompleteOpportunity);
    f.opportunity.max_activation_seconds = 60;
    f.response.cohort.opportunity_cohort_id = "other".into();
    assert_eq!(f.run().reason, IncentiveReason::ScopeMismatch);
}
#[test]
fn supply_protected_zones_and_expired_opportunity_and_cooldown() {
    let mut f = SupplyFixture::new();
    f.opportunity.origin_protected = true;
    assert_eq!(f.run().reason, IncentiveReason::Protected);
    f.opportunity.origin_protected = false;
    f.opportunity.valid_until_ms = NOW;
    assert_eq!(f.run().reason, IncentiveReason::StaleOpportunity);
    f.opportunity.valid_until_ms = NOW + 4500;
    let mut prev = PreviousIncentive {
        cohort: f.policy.cohort.clone(),
        bonus_halalas: 0,
        changed_at_ms: NOW - 1000,
    };
    let d = f.run_at(RuntimeMode::Sandbox, NOW, Some(&prev));
    assert_eq!(d.reason, IncentiveReason::NoRobustImprovement);
    prev.bonus_halalas = 100;
    assert_eq!(
        f.run_at(RuntimeMode::Sandbox, NOW, Some(&prev))
            .selected
            .unwrap()
            .driver_signal
            .bonus_halalas,
        100
    );
    prev.bonus_halalas = 1000;
    assert_eq!(
        f.run_at(RuntimeMode::Sandbox, NOW, Some(&prev)).reason,
        IncentiveReason::InvalidPrevious
    );
}
#[test]
fn supply_no_extrapolation_and_conservative_interpolation() {
    let mut f = SupplyFixture::new();
    let points = f.points_mut().clone();
    let m = estimate_supply_response(&f.response, RuntimeMode::Sandbox, NOW).unwrap();
    assert_eq!(
        m.response_at(points[2].net_proxy_halalas),
        Some(points[2].ready_at_probe_ppm)
    );
    let r = m.response_at(points[2].net_proxy_halalas + 50).unwrap();
    assert_eq!(r.low, points[2].ready_at_probe_ppm.low);
    assert_eq!(r.high, points[3].ready_at_probe_ppm.high);
    assert!(m.response_at(points[4].net_proxy_halalas + 1).is_none());
    f.points_mut().truncate(3);
    assert_eq!(f.run().reason, IncentiveReason::NoRobustImprovement);
    f.points_mut()[1].net_proxy_halalas = points[0].net_proxy_halalas;
    assert_eq!(f.run().reason, IncentiveReason::ResponseUnavailable);
}
#[test]
fn supply_controlled_calibration_strict_direction_and_production_source() {
    let mut f = SupplyFixture::new();
    assert!(estimate_supply_response(&f.response, RuntimeMode::Production, NOW).is_none());
    let arms = vec![
        SupplyExperimentArm {
            net_proxy_halalas: 1000,
            exposed: 10_000,
            ready_at_probe: 1000,
        },
        SupplyExperimentArm {
            net_proxy_halalas: 1500,
            exposed: 10_000,
            ready_at_probe: 3000,
        },
        SupplyExperimentArm {
            net_proxy_halalas: 2000,
            exposed: 10_000,
            ready_at_probe: 7000,
        },
    ];
    f.response.source = SupplyResponseSource::ControlledExperiment {
        experiment_ref: "operator-test".into(),
        randomized_comparable_disjoint: true,
        isolated_offer_effect: true,
        arms: arms.clone(),
    };
    let m = estimate_supply_response(&f.response, RuntimeMode::Production, NOW).unwrap();
    assert!(m.calibrated);
    assert_eq!(m.response_at(1500).unwrap().central, 300_000);
    assert!(estimate_supply_response(&f.response, RuntimeMode::Sandbox, NOW).is_none());
    f.response.source = SupplyResponseSource::ControlledExperiment {
        experiment_ref: "operator-test".into(),
        randomized_comparable_disjoint: true,
        isolated_offer_effect: true,
        arms: vec![
            arms[0],
            SupplyExperimentArm {
                ready_at_probe: 1001,
                ..arms[1]
            },
            arms[2],
        ],
    };
    assert!(estimate_supply_response(&f.response, RuntimeMode::Production, NOW).is_none());
    f.response.source = SupplyResponseSource::ControlledExperiment {
        experiment_ref: "operator-test".into(),
        randomized_comparable_disjoint: true,
        isolated_offer_effect: false,
        arms,
    };
    assert!(estimate_supply_response(&f.response, RuntimeMode::Production, NOW).is_none());
}
#[test]
fn supply_production_shadow_requires_attested_response_and_budgets() {
    let mut f = SupplyFixture::new();
    f.empty_balance();
    f.market.policy.source = PolicySource::OperatorAttested;
    f.market.tariff.source = PolicySource::OperatorAttested;
    f.market.balance.mode = RuntimeMode::Production;
    f.market.forecast.source = PolicySource::OperatorAttested;
    f.market.forecast.heldout_windows = 48;
    f.market.forecast.naive_mae_milli = 1000;
    f.market.forecast.model_mae_milli = 900;
    f.market.elasticity.source = ElasticitySource::ControlledExperiment {
        experiment_ref: "controlled-demand".into(),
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
    f.policy.source = PolicySource::OperatorAttested;
    f.opportunity.source = PolicySource::OperatorAttested;
    assert_eq!(
        f.run_at(RuntimeMode::Production, NOW, None).reason,
        IncentiveReason::ResponseUnavailable
    );
    let anchor = f.points_mut()[0].net_proxy_halalas;
    f.response.source = SupplyResponseSource::ControlledExperiment {
        experiment_ref: "controlled-supply".into(),
        randomized_comparable_disjoint: true,
        isolated_offer_effect: true,
        arms: vec![
            SupplyExperimentArm {
                net_proxy_halalas: anchor,
                exposed: 100_000,
                ready_at_probe: 7000,
            },
            SupplyExperimentArm {
                net_proxy_halalas: anchor + 100,
                exposed: 100_000,
                ready_at_probe: 85_000,
            },
            SupplyExperimentArm {
                net_proxy_halalas: anchor + 200,
                exposed: 100_000,
                ready_at_probe: 92_000,
            },
        ],
    };
    assert_eq!(
        f.run_at(RuntimeMode::Production, NOW, None).reason,
        IncentiveReason::BudgetUnavailable
    );
    f.budget.source = PolicySource::OperatorAttested;
    let d = f.run_at(RuntimeMode::Production, NOW, None);
    assert_eq!(
        d.reason,
        IncentiveReason::RecommendedCompletionBonus,
        "{d:?}"
    );
    assert_eq!(d.response_calibrated, Some(true));
    assert!(d.advisory_only && !d.binding && !d.automatic_payout);
}
#[test]
fn supply_preserves_payout_floor_and_does_not_take_from_supplier_share() {
    let mut f = SupplyFixture::new();
    f.policy.driver_net_floor_halalas = 3000;
    assert_eq!(f.run().reason, IncentiveReason::NoRobustImprovement);
    f.policy.driver_net_floor_halalas = 100;
    f.policy.min_platform_margin_halalas = 1000;
    assert_eq!(f.run().reason, IncentiveReason::DriverEconomicsInsufficient);
    f.policy.min_platform_margin_halalas = 25;
    f.policy.driver_passthrough_bps = 7000;
    assert_eq!(f.run().reason, IncentiveReason::NoModelSupport);
    let d = SupplyFixture::new().run();
    let a = d.baseline.unwrap();
    let b = d.selected.unwrap();
    assert_eq!(
        a.driver_signal.supplier_share_halalas,
        b.driver_signal.supplier_share_halalas
    );
    assert_eq!(
        b.driver_signal.driver_net_proxy_halalas - a.driver_signal.driver_net_proxy_halalas,
        i64::from(b.driver_signal.bonus_halalas)
    );
}
#[test]
fn supply_determinism_and_conservation_across_1000_scenarios() {
    let mut f = SupplyFixture::new();
    for i in 0..1000 {
        f.market.forecast.new_exposures_milli =
            range(10_000 + i * 50, 11_000 + i * 50, 12_000 + i * 50);
        f.budget.available_halalas = u64::from(i % 30) * 100;
        let d = f.run();
        assert_eq!(d, f.run());
        assert!(d.evaluated_candidates <= 100);
        if let Some(s) = d.selected {
            assert_eq!(s.accepted_milli, s.served_new_milli + s.unserved_new_milli);
            assert!(s.served_new_milli <= s.new_capacity_proxy_milli);
            assert!(s.required_reservation_halalas <= f.budget.available_halalas);
            assert!(s.driver_signal.bonus_halalas <= f.policy.max_bonus_halalas);
            if d.reason == IncentiveReason::RecommendedCompletionBonus {
                assert!(s.worst_tested_incremental_gain_millihalalas >= 100);
                assert!(s.min_tested_incremental_served_milli >= 100);
            }
        }
    }
}

#[test]
fn supply_discount_can_reduce_driver_response_without_subsidizing_an_oversupplied_market() {
    let mut f = SupplyFixture::new();
    f.market.surplus();
    let fare = f.market.run().selected.unwrap().fare;
    assert_eq!(fare.total_halalas, 2700);
    let lower = (fare.indicative_supplier_halalas - 600) as u32;
    let neutral = f.points_mut()[0].net_proxy_halalas;
    *f.points_mut() = vec![
        point(lower, 100_000, 150_000, 200_000),
        point(neutral, 500_000, 550_000, 600_000),
        point(neutral + 100, 700_000, 750_000, 800_000),
    ];
    let d = f.run();
    assert_eq!(d.reason, IncentiveReason::NoRobustImprovement);
    assert_eq!(d.rider_gross_halalas, Some(2700));
    assert!(d.price_only_response_delta_milli.unwrap()[2] < 0);
    assert_eq!(d.selected.unwrap().driver_signal.bonus_halalas, 0);
}

#[test]
fn supply_prices_should_be_rechecked_if_natural_entry_changes_the_market() {
    let mut f = SupplyFixture::new();
    f.opportunity.eligible_pairs = 40;
    let a = f.points_mut()[0].net_proxy_halalas;
    let b = f.points_mut()[2].net_proxy_halalas;
    *f.points_mut() = vec![
        point(a, 800_000, 820_000, 840_000),
        point(b, 850_000, 870_000, 890_000),
        point(b + 100, 900_000, 920_000, 940_000),
    ];
    let d = f.run();
    assert!(d.pricing_recheck_recommended);
    assert_eq!(d.reason, IncentiveReason::NoRobustImprovement);
    assert!(
        d.baseline.unwrap().served_new_milli
            < d.neutral_with_natural_response.unwrap().served_new_milli
    );
}

#[test]
fn supply_full_liability_stress_rejects_thin_economics() {
    let mut f = SupplyFixture::new();
    let d = f.run();
    let s = d.selected.unwrap();
    let model_gain = s.worst_tested_incremental_gain_millihalalas;
    let full_gain = s
        .worst_tested_gain_after_full_reservation_millihalalas
        .unwrap();
    assert!(full_gain < model_gain);
    f.policy.min_incremental_gain_millihalalas = (full_gain + 1) as u64;
    assert_eq!(f.run().reason, IncentiveReason::NoRobustImprovement);
}
