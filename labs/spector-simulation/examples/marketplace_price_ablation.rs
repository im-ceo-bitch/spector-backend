//! LAB-M01: isolated open-loop tariff sensitivity, not a marketplace policy.
//! The existing detailed simulator executes real dispatch and canonical fare
//! calculations. Fixed exogenous opportunities/behavior; no dynamic surge or
//! marketplace strategy, no online stores. Results deliberately cannot be
//! labelled three-arm, production, or closed-loop market evidence.
#![recursion_limit = "256"]

use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use spector_simulation::{
    parity_cases, run_twin, CommercialPlan, CommercialPolicy, CommercialSnapshot, Control,
    RouteInput, Scenario, TwinConfig, TwinReport,
};
use uuid::Uuid;

const REPS: u64 = 5;
const STATIC_BPS: u32 = 10_000;
const FIXED_BPS: u32 = 12_500;
const MAX_TRAJECTORY_VISITS: u64 = 100_000;
const FIXTURE: &str =
    include_str!("../../../labs/examples/simulation/marketplace-riyadh-ablation-v1.json");

fn hash_json<T: serde::Serialize + ?Sized>(input: &T) -> Result<String> {
    let bytes = serde_json::to_vec(input)?;
    Ok(Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

// Distinct deterministic immutable synthetic tariff ID for the altered
// snapshot, based on prior tariff and selected factor. No policy mutation.
fn fixed_variant(base: &Scenario) -> Result<Scenario> {
    let mut fixed = base.clone();
    ensure!(
        base.tariff.multiplier_bps == STATIC_BPS,
        "neutral base required"
    );
    ensure!(
        base.tariff.max_multiplier_bps >= FIXED_BPS,
        "configured cap rejects fixture factor"
    );
    ensure!(
        base.tariff.terms.is_none(),
        "scoped v2 requires Core route-evidence adapter"
    );
    let mut h = Sha256::new();
    h.update(b"lab-m01-fixed-factor-v1");
    h.update(serde_json::to_vec(&base.tariff)?);
    h.update(FIXED_BPS.to_be_bytes());
    let hash = h.finalize();
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&hash[..16]);
    bytes[6] = (bytes[6] & 0x0f) | 0x80; // UUID custom v8
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    fixed.tariff.id = Uuid::from_bytes(bytes);
    fixed.tariff.code = "labm01-riyadh-fixed-factor-v1".to_string();
    fixed.tariff.multiplier_bps = FIXED_BPS;
    fixed.validate()?;
    Ok(fixed)
}

fn summarize(r: &TwinReport, optimized: bool, plan: &CommercialPlan) -> Result<Value> {
    let p = if optimized { &r.spector } else { &r.baseline };
    let ledger = &p.horizon_ledger;
    let val = CommercialPolicy::value(ledger, plan)?;
    let completed = p.app.completed + p.street.completed;
    let requests = p.app.requests + p.street.requests;
    let cancelled = p.app.passenger_cancelled + p.street.passenger_cancelled;
    let rejected = p.app.driver_rejected + p.street.driver_rejected;
    let no_route = p.app.no_route + p.street.no_route;
    let no_supply = p.app.no_supply + p.street.no_supply;
    let failed = p.app.pickup_failed + p.street.pickup_failed;
    let active = p.app.active_at_horizon + p.street.active_at_horizon;
    ensure!(
        requests == completed + cancelled + rejected + no_route + no_supply + failed + active,
        "opportunity partition"
    );
    ensure!(
        completed == ledger.completed && requests == r.total_requests,
        "ledger partition"
    );
    let bps = |n: u64| n.checked_mul(10_000).and_then(|v| v.checked_div(requests));
    Ok(json!({
        "dispatch_policy": p.policy,
        "logical_requests": requests,
        "completed": completed,
        "completion_bps_of_fixed_requests": bps(completed),
        "passenger_cancelled": cancelled,
        "cancelled_bps_of_fixed_requests": bps(cancelled),
        "driver_rejected": rejected,
        "no_route": no_route,
        "no_supply": no_supply,
        "pickup_failed": failed,
        "active_at_horizon": active,
        "p50_pickup_seconds_boarded": p.p50_pickup_seconds,
        "p95_pickup_seconds_boarded": p.p95_pickup_seconds,
        "airport_offers": p.airport_offers,
        "airport_queue_wait_seconds_sum": p.airport_queue_wait_seconds_sum,
        "empty_pickup_meters": ledger.empty_meters,
        "occupied_meters": ledger.occupied_meters,
        "modeled_gross_halalas_per_completed": val.gross_per_completed_halalas,
        "supplier_contribution_halalas_not_driver_income": val.cases[1].supplier_contribution_halalas,
        "platform_contribution_halalas": val.cases[1].platform_contribution_halalas,
        "combined_contribution_halalas_not_profit": val.cases[1].combined_contribution_halalas,
        "driver_net_per_online_hour_halalas": null,
        "market_recovery_seconds": null,
        "event_sha256": p.event_sha256,
        "app": p.app,
        "street": p.street,
        "ledger": ledger,
        "cost_cases": val.cases,
    }))
}

// Same-policy physical trajectories and outcome partitions must not change
// when only fare changes in the OLD open-loop twin: a negative control, not
// evidence that real demand or drivers are inelastic. Use the event digest
// plus state/time/distance/outcome invariants; never compare monetary fields.
fn verify_open_loop(base: &TwinReport, fixed: &TwinReport) -> Result<()> {
    ensure!(
        base.seed == fixed.seed
            && base.total_requests == fixed.total_requests
            && base.fleet_size == fixed.fleet_size
            && base.horizon_seconds == fixed.horizon_seconds
            && base.workload_sha256 == fixed.workload_sha256
            && base.od_workload_sha256 == fixed.od_workload_sha256
            && base.twin_sha256 == fixed.twin_sha256
            && base.route_evidence == fixed.route_evidence,
        "paired fixture inputs diverged"
    );
    for (a, b) in [
        (&base.baseline, &fixed.baseline),
        (&base.spector, &fixed.spector),
    ] {
        ensure!(
            a.policy == b.policy
                && a.app == b.app
                && a.street == b.street
                && a.event_sha256 == b.event_sha256
                && a.event_count == b.event_count
                && a.p50_pickup_seconds == b.p50_pickup_seconds
                && a.p95_pickup_seconds == b.p95_pickup_seconds
                && a.airport_offers == b.airport_offers
                && a.airport_queue_wait_seconds_sum == b.airport_queue_wait_seconds_sum
                && a.fleet_state_seconds == b.fleet_state_seconds
                && a.horizon_ledger.completed == b.horizon_ledger.completed
                && a.horizon_ledger.empty_meters == b.horizon_ledger.empty_meters
                && a.horizon_ledger.occupied_meters == b.horizon_ledger.occupied_meters
                && a.horizon_ledger.busy_seconds == b.horizon_ledger.busy_seconds
                && a.horizon_ledger.occupied_seconds == b.horizon_ledger.occupied_seconds
                && a.horizon_ledger.fleet_seconds == b.horizon_ledger.fleet_seconds,
            "open-loop physical outcomes changed; re-review this isolated negative control"
        );
    }
    Ok(())
}

fn signed_delta(a: &Value, b: &Value, key: &str) -> Result<Option<i64>> {
    match (a.get(key), b.get(key)) {
        (Some(Value::Null), _) | (_, Some(Value::Null)) => Ok(None),
        (Some(x), Some(y)) => {
            let x = x.as_i64().context("expected safe integer metric")?;
            let y = y.as_i64().context("expected safe integer metric")?;
            Ok(Some(y.checked_sub(x).context("metric overflow")?))
        }
        _ => anyhow::bail!("missing required metric: {key}"),
    }
}

fn experiment() -> Result<Value> {
    let mut base: Scenario = serde_json::from_str(FIXTURE)?;
    base.validate()?;
    ensure!(
        matches!(&base.routes, RouteInput::Assumed { .. }),
        "assumed fixture only"
    );
    ensure!(
        base.seed <= 9_007_199_254_740_991 - (REPS - 1),
        "seed bound"
    );
    let visits = base
        .total_requests()
        .checked_mul(REPS)
        .and_then(|n| n.checked_mul(4))
        .context("workload overflow")?;
    ensure!(
        visits <= MAX_TRAJECTORY_VISITS && base.fleet_size() <= 500,
        "ablation budget"
    );
    let first_seed = base.seed;
    let static_sha = base.fingerprint()?;
    let first_fixed = fixed_variant(&base)?;
    let fixed_sha = first_fixed.fingerprint()?;
    let twin = TwinConfig::default();
    twin.validate()?;
    let cost_plan = CommercialPlan::default();
    cost_plan.validate()?;
    let static_tariff = CommercialSnapshot::new(&base, &cost_plan)?;
    let fixed_tariff = CommercialSnapshot::new(&first_fixed, &cost_plan)?;
    let parity = parity_cases()?;
    let mut seeds = Vec::with_capacity(REPS as usize);
    for seed in first_seed..first_seed + REPS {
        base.seed = seed;
        let fixed = fixed_variant(&base)?;
        let a = run_twin(&base, &twin, None, &Control::default())?;
        let b = run_twin(&fixed, &twin, None, &Control::default())?;
        verify_open_loop(&a, &b)?;
        let mut cells = Vec::with_capacity(2);
        for optimized in [false, true] {
            let x = summarize(&a, optimized, &cost_plan)?;
            let y = summarize(&b, optimized, &cost_plan)?;
            let keys = [
                "completion_bps_of_fixed_requests",
                "cancelled_bps_of_fixed_requests",
                "p95_pickup_seconds_boarded",
                "empty_pickup_meters",
                "modeled_gross_halalas_per_completed",
                "supplier_contribution_halalas_not_driver_income",
                "platform_contribution_halalas",
                "combined_contribution_halalas_not_profit",
            ];
            let mut deltas = serde_json::Map::new();
            for key in keys {
                deltas.insert(key.to_string(), json!(signed_delta(&x, &y, key)?));
            }
            cells.push(json!({
                "dispatch_policy": x["dispatch_policy"],
                "static": x,
                "fixed_factor": y,
                "paired_delta_fixed_minus_static": deltas,
            }));
        }
        seeds.push(json!({
            "seed": seed,
            "workload_sha256": a.workload_sha256,
            "od_workload_sha256": a.od_workload_sha256,
            "static_scenario_sha256": a.scenario_sha256,
            "fixed_scenario_sha256": b.scenario_sha256,
            "static_twin_report_sha256": hash_json(&a)?,
            "fixed_twin_report_sha256": hash_json(&b)?,
            "same_policy_physical_outcomes_verified": true,
            "cells": cells,
        }));
    }
    let mut out = json!({
        "report_kind": "marketplace_open_loop_price_ablation_v1",
        "schema_version": 1,
        "simulation_crate_version": env!("CARGO_PKG_VERSION"),
        "declared_source_revision": option_env!("SPECTOR_LAB_SOURCE_SHA"),
        "data_mode": "synthetic_assumed",
        "route_evidence": "assumed_legacy_matrix",
        "runtime_mode": "sandbox",
        "currency": "SAR",
        "money_unit": "halala",
        "time_zone": "Asia/Riyadh",
        "comparison": "static neutral versus fixed factor; both dispatch policies",
        "full_marketplace_experiment": {
            "status": "blocked",
            "rule_dynamic": {"status": "not_implemented", "result": null},
            "spector_marketplace": {"status": "core_marketplace_contract_required", "result": null},
            "reason": "current twin has no closed-loop price response, adaptive driver supply or marketplace decision"
        },
        "limitations": [
            "No real operator data, fare approval, live map or live meter settlement.",
            "Fixed factor is not surge; price does not affect current rider/driver behavior.",
            "Legacy twin prices street/app via one synthetic upfront proxy; not a street tariff recommendation.",
            "No personalized adjustment, incentives, relocation response or dynamic driver-hours.",
            "Empty movement is current model pickup only; excludes future marketplace relocation/return.",
            "Supplier/platform contribution are conditional modeled accrual, not measured profit or driver pay.",
            "Pickup quantiles are among boarded trips; no-service opportunities remain in denominators.",
            "Paired seed outcomes only; no inference about commercial operation."
        ],
        "static_factor_bps": STATIC_BPS,
        "fixed_factor_bps": FIXED_BPS,
        "first_seed": first_seed,
        "repetitions": REPS,
        "logical_requests_per_seed": base.total_requests(),
        "trajectory_logical_visits": visits,
        "fleet": base.fleet_size(),
        "static_base_scenario_sha256": static_sha,
        "fixed_base_scenario_sha256": fixed_sha,
        "static_tariff": static_tariff,
        "fixed_tariff": fixed_tariff,
        "twin_config": twin,
        "cost_plan": cost_plan,
        "core_dispatch_parity": parity,
        "seeds": seeds,
    });
    let digest = hash_json(&out)?;
    out["deterministic_report_sha256"] = json!(digest);
    Ok(out)
}

fn main() -> Result<()> {
    println!("{}", serde_json::to_string_pretty(&experiment()?)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compare_and_reproduce() -> Result<()> {
        let a = experiment()?;
        let b = experiment()?;
        ensure!(a == b, "deterministic report mismatch");
        ensure!(a["full_marketplace_experiment"]["spector_marketplace"]["result"].is_null());
        ensure!(a["seeds"].as_array().context("seed rows")?.len() == REPS as usize);
        for row in a["seeds"].as_array().context("seed rows")? {
            for cell in row["cells"].as_array().context("dispatch cells")? {
                ensure!(cell["static"]["driver_net_per_online_hour_halalas"].is_null());
                ensure!(cell["fixed_factor"]["driver_net_per_online_hour_halalas"].is_null());
                ensure!(
                    cell["paired_delta_fixed_minus_static"]["completion_bps_of_fixed_requests"]
                        == 0
                );
                ensure!(cell["paired_delta_fixed_minus_static"]["empty_pickup_meters"] == 0);
            }
        }
        Ok(())
    }

    #[test]
    fn invalid_cap_rejected() -> Result<()> {
        let mut base: Scenario = serde_json::from_str(FIXTURE)?;
        base.tariff.max_multiplier_bps = STATIC_BPS;
        ensure!(
            fixed_variant(&base).is_err(),
            "must not override tariff cap"
        );
        Ok(())
    }
}
