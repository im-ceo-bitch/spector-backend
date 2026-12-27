//! LAB-05: bounded, paired multi-seed experiments on the same simulation and
//! Core queue assignment engine. No operational inputs or wall-time claims.
use crate::{engine::assign_zone, model::hex, *};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use spector_dispatch::{evaluate_batch, Plan, POLICY, QUEUE_MAX_BATCH, QUEUE_POLICY};
use uuid::Uuid;

pub const BENCHMARK_VERSION: u32 = 1;
pub const BASELINE_VERSION: &str = "greedy-nearest-eta-arrival-v1";
pub const CORE_CONTRACT: &str = "core05-cardinality-eta-age-v1";
pub const MAX_BENCHMARK_REQUESTS: u64 = 200_000;
pub const MAX_BENCHMARK_FLEET: u32 = 10_000;
pub const MAX_BENCHMARK_SEEDS: usize = 12;
pub const MAX_BENCHMARK_PAIRS: usize = 36;
const BAD: SimulationError = SimulationError::Invalid("benchmark plan or workload exceeds bounds");

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BenchmarkPlan {
    pub version: u32,
    /// Explicit, consecutive seeds starting at the scenario seed. No seed selection after results.
    pub repetitions: u8,
    /// Optional independent one-factor sensitivity arms; not combined with each other.
    pub demand_bps: Option<u32>,
    pub traffic_bps: Option<u32>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Arm {
    Base,
    Demand,
    Traffic,
}
impl BenchmarkPlan {
    pub fn variants(&self, base: &Scenario) -> Result<Vec<(Arm, Scenario)>, SimulationError> {
        base.validate()?;
        if self.version != BENCHMARK_VERSION
            || !(3..=MAX_BENCHMARK_SEEDS).contains(&(self.repetitions as usize))
            || base.seed > 9_007_199_254_740_991 - u64::from(self.repetitions - 1)
            || base.batch_size > QUEUE_MAX_BATCH as usize
            || base.fleet_size() > MAX_BENCHMARK_FLEET
            || self
                .demand_bps
                .is_some_and(|v| !(10_100..=20_000).contains(&v))
            || self
                .traffic_bps
                .is_some_and(|v| !(10_100..=15_000).contains(&v))
        {
            return Err(BAD);
        }
        let mut variants = vec![(Arm::Base, base.clone())];
        if let Some(bps) = self.demand_bps {
            let mut s = base.clone();
            for p in &mut s.phases {
                p.requests = (u64::from(p.requests) * u64::from(bps)).div_ceil(10_000) as u32;
            }
            s.validate()?;
            variants.push((Arm::Demand, s));
        }
        if let Some(bps) = self.traffic_bps {
            let mut s = base.clone();
            for p in &mut s.phases {
                p.traffic_bps = (u64::from(p.traffic_bps) * u64::from(bps)).div_ceil(10_000) as u32;
            }
            s.validate()?; // no silent clamping
            variants.push((Arm::Traffic, s));
        }
        if variants.len() * self.repetitions as usize > MAX_BENCHMARK_PAIRS
            || variants
                .iter()
                .map(|(_, s)| s.total_requests())
                .sum::<u64>()
                * u64::from(self.repetitions)
                > MAX_BENCHMARK_REQUESTS
        {
            return Err(BAD);
        }
        Ok(variants)
    }
    pub fn total_requests(&self, base: &Scenario) -> Result<u64, SimulationError> {
        Ok(self
            .variants(base)?
            .iter()
            .map(|(_, s)| s.total_requests())
            .sum::<u64>()
            * u64::from(self.repetitions))
    }
}
fn fingerprint(value: &impl Serialize) -> Result<String, SimulationError> {
    Ok(hex(Sha256::digest(
        serde_json::to_vec(value).map_err(|_| SimulationError::Internal)?,
    )))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ParityCase {
    pub name: &'static str,
    pub costs: Vec<Vec<Option<u32>>>,
    pub capacity: Vec<u32>,
    pub greedy: Vec<Option<usize>>,
    pub optimized: Vec<Option<usize>>,
    pub core_matches: usize,
    pub core_pickup_seconds: u64,
    pub greedy_matches: usize,
    pub greedy_pickup_seconds: u64,
}
// A small real Core queue planning fixture, not a second implementation of
// assignment. Each column is one vehicle, rows are oldest-first. Both
// adapters receive exactly the same matrix. Evidence tests the shared
// decision layer only, never live candidate acquisition or commit.
fn fixture_plan(row: &[Option<u32>], i: usize) -> Result<Plan, SimulationError> {
    let uid = |n: usize| Uuid::from_u128(n as u128);
    let mut ranked: Vec<_> = row
        .iter()
        .enumerate()
        .filter_map(|(j, c)| c.map(|sec| (j, sec)))
        .collect();
    ranked.sort_by_key(|&(j, sec)| (sec, j));
    let ranked: Vec<_> = ranked.into_iter().map(|(j,sec)| serde_json::json!({
        "session_id":uid(100+j),"session_revision":1,"fleet_id":uid(999),"driver_id":uid(200+j),"vehicle_id":uid(300+j),
        "coordinate":{"lon":46.67,"lat":24.7},"fix_recorded_at_ms":1800000000000_i64,"accuracy_m":4.0,"geodesic_distance_m":100.0,
        "quote":{"pickup_seconds":sec,"pickup_distance_m":f64::from(sec)*5.0,"passenger_seconds":300,"passenger_distance_m":1500.0,
                 "pickup_basis":"static_baseline","passenger_basis":"static_baseline"}
    })).collect();
    serde_json::from_value(serde_json::json!({
        "schema_version":1,"policy":POLICY,"trip_id":uid(i+1),
        "request":{"dispatch_id":uid(400+i),"expected_revision":1,"graph_sha256":"a".repeat(64),"radius_m":3000,"candidate_limit":12,"max_pickup_seconds":1800,"avoid_tolls":false},
        "evaluated_at_ms":1800000000000_i64,"traffic_status":"missing","traffic_as_of_ms":null,
        "considered":row.len(),"unreachable":row.iter().filter(|x|x.is_none()).count(),"above_pickup_limit":0,
        "disposition":if ranked.is_empty(){"no_feasible_route"}else{"ranked"},"ranked":ranked
    })).map_err(|_| SimulationError::Internal)
}
pub fn parity_cases() -> Result<Vec<ParityCase>, SimulationError> {
    let mut out = vec![];
    if QUEUE_POLICY != "saudi-batch-pickup-v1" {
        return Err(SimulationError::Internal);
    }
    for (name, costs, expected) in [
        (
            "cardinality",
            vec![vec![Some(10), Some(20)], vec![Some(11), None]],
            vec![Some(1), Some(0)],
        ),
        (
            "total_eta",
            vec![vec![Some(10), Some(12)], vec![Some(11), Some(100)]],
            vec![Some(1), Some(0)],
        ),
        (
            "oldest_tie",
            vec![vec![Some(30)], vec![Some(30)]],
            vec![Some(0), None],
        ),
        (
            "eta_before_age",
            vec![vec![Some(31)], vec![Some(30)]],
            vec![None, Some(0)],
        ),
        (
            "unreachable",
            vec![vec![None], vec![None]],
            vec![None, None],
        ),
    ] {
        let capacity = vec![1; costs[0].len()];
        let greedy = assign_zone(&costs, &capacity, false)?;
        let optimized = assign_zone(&costs, &capacity, true)?;
        let plans = costs
            .iter()
            .enumerate()
            .map(|(i, r)| fixture_plan(r, i))
            .collect::<Result<Vec<_>, _>>()?;
        let (core, evidence) =
            evaluate_batch(Uuid::from_u128(1000), &plans).map_err(|_| SimulationError::Internal)?;
        let mut core_assignment = vec![None; costs.len()];
        for m in &core.matched {
            core_assignment[(m.trip_id.as_u128() - 1) as usize] =
                Some((m.vehicle_id.as_u128() - 300) as usize);
        }
        let score = |v: &[Option<usize>]| -> (usize, u64) {
            (
                v.iter().flatten().count(),
                v.iter()
                    .enumerate()
                    .filter_map(|(i, c)| c.map(|j| u64::from(costs[i][j].unwrap())))
                    .sum(),
            )
        };
        let best = score(&optimized);
        let base = score(&greedy);
        if optimized != expected
            || core_assignment != optimized
            || best != (evidence.planned_matches, evidence.planned_pickup_seconds)
            || base != (evidence.greedy_matches, evidence.greedy_pickup_seconds)
        {
            return Err(SimulationError::Internal);
        }
        out.push(ParityCase {
            name,
            costs,
            capacity,
            greedy,
            optimized,
            core_matches: best.0,
            core_pickup_seconds: best.1,
            greedy_matches: base.0,
            greedy_pickup_seconds: base.1,
        });
    }
    Ok(out)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Outcome {
    pub offered_or_assigned: u64,
    pub completed: u64,
    pub completed_bps: u32,
    pub no_supply: u64,
    pub p95_pickup_seconds: Option<u32>,
    pub busy_bps: u32,
}
impl Outcome {
    fn values(&self) -> [Option<i64>; 6] {
        [
            Some(self.offered_or_assigned as i64),
            Some(self.completed as i64),
            Some(i64::from(self.completed_bps)),
            Some(self.no_supply as i64),
            self.p95_pickup_seconds.map(i64::from),
            Some(i64::from(self.busy_bps)),
        ]
    }
}
const METRICS: [(&str, bool); 6] = [
    ("offered_or_assigned", true),
    ("completed", true),
    ("completed_bps", true),
    ("no_supply", false),
    ("p95_pickup_seconds", false),
    ("busy_bps", true),
];
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SeedPair {
    pub seed: u64,
    pub scenario_sha256: String,
    pub workload_sha256: String,
    pub od_workload_sha256: String,
    pub baseline: Outcome,
    pub spector: Outcome,
    /// Hash of the actual full paired engine report; no raw trace retained.
    pub report_sha256: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commercial: Option<CommercialPair>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PairedStats {
    pub metric: &'static str,
    /// High busy share is not an unconditional commercial or service benefit.
    pub higher_is_better: bool,
    pub n: usize,
    pub improved: usize,
    pub tied: usize,
    pub worsened: usize,
    /// Units of 1/1000 of each metric. Null if no comparable observations.
    pub baseline_mean_milli: Option<i64>,
    pub spector_mean_milli: Option<i64>,
    pub mean_delta_milli: Option<i64>,
    pub sample_sd_milli: Option<i64>,
    pub ci95_low_milli: Option<i64>,
    pub ci95_high_milli: Option<i64>,
}
fn stats(pairs: &[SeedPair], index: usize) -> PairedStats {
    let (metric, higher_is_better) = METRICS[index];
    let data: Vec<_> = pairs
        .iter()
        .filter_map(|p| p.baseline.values()[index].zip(p.spector.values()[index]))
        .collect();
    let n = data.len();
    let d: Vec<i64> = data.iter().map(|(a, b)| b - a).collect();
    let improved = d
        .iter()
        .filter(|&&v| if higher_is_better { v > 0 } else { v < 0 })
        .count();
    let tied = d.iter().filter(|&&v| v == 0).count();
    let mut r = PairedStats {
        metric,
        higher_is_better,
        n,
        improved,
        tied,
        worsened: n - improved - tied,
        baseline_mean_milli: None,
        spector_mean_milli: None,
        mean_delta_milli: None,
        sample_sd_milli: None,
        ci95_low_milli: None,
        ci95_high_milli: None,
    };
    if n == 0 {
        return r;
    }
    let milli = |x: f64| (x * 1000.).round() as i64;
    let avg = |sum: i64| sum as f64 / n as f64;
    let mean = avg(d.iter().sum());
    r.baseline_mean_milli = Some(milli(avg(data.iter().map(|(a, _)| a).sum())));
    r.spector_mean_milli = Some(milli(avg(data.iter().map(|(_, b)| b).sum())));
    r.mean_delta_milli = Some(milli(mean));
    if n >= 2 {
        // Two-sided 95% Student t, df=n-1; bounded to at most 12 independent seed pairs.
        let t = [
            12.706205, 4.302653, 3.182446, 2.776445, 2.570582, 2.446912, 2.364624, 2.306004,
            2.262157, 2.228139, 2.200985,
        ][n - 2];
        let sd =
            (d.iter().map(|&v| (v as f64 - mean).powi(2)).sum::<f64>() / (n - 1) as f64).sqrt();
        let margin = t * sd / (n as f64).sqrt();
        r.sample_sd_milli = Some(milli(sd));
        r.ci95_low_milli = Some(milli(mean - margin));
        r.ci95_high_milli = Some(milli(mean + margin));
    }
    r
}
#[derive(Debug, Serialize)]
pub struct VariantResult {
    pub arm: Arm,
    pub requests_per_seed: u64,
    pub route_evidence: RouteEvidence,
    pub pairs: Vec<SeedPair>,
    pub stats: Vec<PairedStats>,
}
#[derive(Debug, Serialize)]
pub struct BenchmarkReport {
    pub report_kind: &'static str,
    pub schema_version: u32,
    pub engine_version: &'static str,
    pub runtime_mode: &'static str,
    pub synthetic: bool,
    pub mode: &'static str,
    pub scenario_sha256: String,
    pub experiment_sha256: String,
    pub plan: BenchmarkPlan,
    pub seed: u64,
    pub total_requests: u64,
    pub fleet_size: u32,
    pub time_zone: &'static str,
    pub baseline_version: &'static str,
    pub core_contract: &'static str,
    pub queue_policy: &'static str,
    pub operator_baseline_available: bool,
    pub twin_sha256: Option<String>,
    pub parity: Vec<ParityCase>,
    pub variants: Vec<VariantResult>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commercial: Option<CommercialSnapshot>,
}
fn fraction(n: u64, d: u64) -> u32 {
    (n * 10_000 / d) as u32
}
fn coarse(p: &StrategyReport, n: u64) -> Outcome {
    let m = &p.metrics;
    Outcome {
        offered_or_assigned: m.counts.assigned,
        completed: m.counts.completed_by_horizon,
        completed_bps: fraction(m.counts.completed_by_horizon, n),
        no_supply: m.counts.no_eligible_supply,
        p95_pickup_seconds: m.p95_pickup_seconds,
        busy_bps: m.utilization_bps,
    }
}
fn detailed(p: &crate::twin::TwinPolicy, s: &Scenario) -> Outcome {
    Outcome {
        offered_or_assigned: p.app.offered + p.street.offered,
        completed: p.app.completed + p.street.completed,
        completed_bps: fraction(p.app.completed + p.street.completed, s.total_requests()),
        no_supply: p.app.no_supply + p.street.no_supply,
        p95_pickup_seconds: p.p95_pickup_seconds,
        busy_bps: fraction(
            p.fleet_state_seconds[1..4].iter().sum(),
            u64::from(s.fleet_size()) * u64::from(s.horizon()),
        ),
    }
}
pub fn run_benchmark(
    base: &Scenario,
    plan: &BenchmarkPlan,
    twin: Option<&TwinConfig>,
    spatial: Option<(&SpatialNetwork, &SpatialPlan)>,
    control: &Control,
) -> Result<BenchmarkReport, SimulationError> {
    run_benchmark_commercial(base, plan, twin, spatial, None, control)
}
pub fn run_benchmark_commercial(
    base: &Scenario,
    plan: &BenchmarkPlan,
    twin: Option<&TwinConfig>,
    spatial: Option<(&SpatialNetwork, &SpatialPlan)>,
    commercial: Option<&CommercialPlan>,
    control: &Control,
) -> Result<BenchmarkReport, SimulationError> {
    let snapshot = commercial
        .map(|p| CommercialSnapshot::new(base, p))
        .transpose()?;
    let variants = plan.variants(base)?;
    let total_requests = plan.total_requests(base)?;
    let parity = parity_cases()?;
    control.check()?;
    if let Some(t) = twin {
        t.validate()?;
    }
    match (&base.routes, spatial) {
        (RouteInput::Assumed { .. }, None) => {}
        (RouteInput::PinnedGraph, Some((n, p))) => {
            for (_, s) in &variants {
                n.verify_scenario(s, p)?;
            }
        }
        _ => return Err(BAD),
    }
    let scenario_sha256 = base.fingerprint()?;
    let mut experiment_sha256 = fingerprint(&(
        CORE_CONTRACT,
        BASELINE_VERSION,
        base,
        plan,
        twin,
        spatial.map(|(_, p)| p),
    ))?;
    if let Some(snapshot) = &snapshot {
        experiment_sha256 = fingerprint(&(
            &experiment_sha256,
            &snapshot.plan_sha256,
            &snapshot.tariff_sha256,
            snapshot.version,
        ))?;
    }
    let mut results = Vec::with_capacity(variants.len());
    let mut processed = 0;
    for (arm, mut s) in variants {
        let mut pairs = Vec::with_capacity(plan.repetitions as usize);
        let mut evidence = None;
        for i in 0..u64::from(plan.repetitions) {
            control.check()?;
            s.seed = base.seed + i;
            control.set_offset(processed);
            let (pair, ev) = if let Some(c) = twin {
                let r = match spatial {
                    Some((n, p)) => run_twin_spatial(&s, c, n, p, control)?,
                    None => run_twin(&s, c, None, control)?,
                };
                let pair = SeedPair {
                    seed: s.seed,
                    scenario_sha256: r.scenario_sha256.clone(),
                    workload_sha256: r.workload_sha256.clone(),
                    od_workload_sha256: r.od_workload_sha256.clone(),
                    baseline: detailed(&r.baseline, &s),
                    spector: detailed(&r.spector, &s),
                    report_sha256: fingerprint(&r)?,
                    commercial: commercial
                        .map(|p| {
                            CommercialPair::value(
                                &r.baseline.horizon_ledger,
                                &r.spector.horizon_ledger,
                                p,
                            )
                        })
                        .transpose()?,
                };
                (pair, r.route_evidence)
            } else {
                let r = match spatial {
                    Some((n, p)) => run_spatial(&s, n, p, control)?,
                    None => run(&s, None, control)?,
                };
                let pair = SeedPair {
                    seed: s.seed,
                    scenario_sha256: r.scenario_sha256.clone(),
                    workload_sha256: r.workload_sha256.clone(),
                    od_workload_sha256: r.workload_sha256.clone(),
                    baseline: coarse(&r.baseline, s.total_requests()),
                    spector: coarse(&r.spector, s.total_requests()),
                    report_sha256: fingerprint(&r)?,
                    commercial: commercial
                        .map(|p| {
                            CommercialPair::value(
                                r.baseline
                                    .metrics
                                    .horizon_ledger
                                    .as_ref()
                                    .ok_or(SimulationError::Internal)?,
                                r.spector
                                    .metrics
                                    .horizon_ledger
                                    .as_ref()
                                    .ok_or(SimulationError::Internal)?,
                                p,
                            )
                        })
                        .transpose()?,
                };
                (pair, r.route_evidence)
            };
            if evidence.as_ref().is_some_and(|old| old != &ev) {
                return Err(SimulationError::Internal);
            }
            evidence = Some(ev);
            processed += s.total_requests();
            pairs.push(pair);
        }
        let stats = (0..METRICS.len()).map(|i| stats(&pairs, i)).collect();
        results.push(VariantResult {
            arm,
            requests_per_seed: s.total_requests(),
            route_evidence: evidence.ok_or(SimulationError::Internal)?,
            pairs,
            stats,
        });
    }
    control.set_offset(0);
    control.check()?;
    if processed != total_requests || control.processed() != total_requests {
        return Err(SimulationError::Internal);
    }
    Ok(BenchmarkReport {
        report_kind: "paired_benchmark",
        schema_version: 1,
        engine_version: env!("CARGO_PKG_VERSION"),
        runtime_mode: "sandbox",
        synthetic: true,
        mode: if twin.is_some() {
            "hybrid_twin"
        } else {
            "coarse"
        },
        scenario_sha256,
        experiment_sha256,
        plan: plan.clone(),
        seed: base.seed,
        total_requests,
        fleet_size: base.fleet_size(),
        time_zone: "Asia/Riyadh",
        baseline_version: BASELINE_VERSION,
        core_contract: CORE_CONTRACT,
        queue_policy: QUEUE_POLICY,
        operator_baseline_available: false,
        twin_sha256: twin.map(TwinConfig::fingerprint).transpose()?,
        parity,
        variants: results,
        commercial: snapshot,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> Scenario {
        let mut s: Scenario = serde_json::from_str(include_str!(
            "../../../labs/examples/simulation/riyadh-airport.json"
        ))
        .unwrap();
        for phase in &mut s.phases {
            phase.requests = 32;
        }
        for zone in &mut s.zones {
            zone.initial_vehicles = 8;
        }
        s
    }
    fn plan() -> BenchmarkPlan {
        BenchmarkPlan {
            version: 1,
            repetitions: 3,
            demand_bps: Some(15000),
            traffic_bps: None,
        }
    }
    #[test]
    fn core_queue_and_lab_matrix_parity() {
        let p = parity_cases().unwrap();
        assert_eq!(p.len(), 5);
        assert_eq!((p[0].greedy_matches, p[0].core_matches), (1, 2));
        assert_eq!(
            (p[1].greedy_pickup_seconds, p[1].core_pickup_seconds),
            (110, 23)
        );
    }
    #[test]
    fn deterministic_pairs_bounds_and_progress() {
        let s = sample();
        let p = plan();
        let c = Control::default();
        let a = run_benchmark(&s, &p, None, None, &c).unwrap();
        assert_eq!(c.processed(), p.total_requests(&s).unwrap());
        let b = run_benchmark(&s, &p, None, None, &Control::default()).unwrap();
        assert_eq!(
            serde_json::to_vec(&a).unwrap(),
            serde_json::to_vec(&b).unwrap()
        );
        assert_eq!(a.variants.len(), 2);
        for v in &a.variants {
            assert_eq!(v.pairs.len(), 3);
            assert_eq!(v.pairs[0].seed, s.seed);
            assert_ne!(v.pairs[0].workload_sha256, v.pairs[1].workload_sha256);
            for q in &v.stats {
                assert_eq!(q.n, q.improved + q.tied + q.worsened);
            }
        }
        let single = run(&s, None, &Control::default()).unwrap();
        assert_eq!(
            a.variants[0].pairs[0].report_sha256,
            fingerprint(&single).unwrap()
        );
        assert_eq!(
            a.variants[0].pairs[0].baseline,
            coarse(&single.baseline, s.total_requests())
        );
        let twin = TwinConfig::default();
        let t = run_benchmark(&s, &p, Some(&twin), None, &Control::default()).unwrap();
        for (a, b) in a.variants.iter().zip(t.variants.iter()) {
            for (x, y) in a.pairs.iter().zip(&b.pairs) {
                assert_eq!(x.od_workload_sha256, y.od_workload_sha256);
            }
        }
        let cancelled = Control::default();
        cancelled.cancel();
        assert!(matches!(
            run_benchmark(&s, &p, None, None, &cancelled),
            Err(SimulationError::Cancelled)
        ));
        let mut bad = p.clone();
        bad.repetitions = 2;
        assert!(bad.variants(&s).is_err());
        let mut bad_s = s.clone();
        bad_s.seed = 9_007_199_254_740_991;
        assert!(p.variants(&bad_s).is_err());
        let mut bad_s = s.clone();
        bad_s.phases[0].traffic_bps = 30_000;
        bad = p;
        bad.traffic_bps = Some(11000);
        assert!(bad.variants(&bad_s).is_err());
    }
    #[test]
    fn actual_pinned_network_benchmark_evidence() {
        // This is the exact matrix snapshot produced by LAB-04 native graph
        // build and pinned by SHA-256. No caller-supplied graph/network accepted.
        let n: SpatialNetwork = serde_json::from_str(include_str!(
            "../../../labs/docs/mobility-lab/lab-04-evidence/road-network.json"
        ))
        .unwrap();
        let req: serde_json::Value = serde_json::from_str(include_str!(
            "../../../labs/docs/mobility-lab/lab-04-evidence/qa-pinned-input.json"
        ))
        .unwrap();
        let s: Scenario = serde_json::from_value(req["scenario"].clone()).unwrap();
        let spatial: SpatialPlan = serde_json::from_value(req["spatial"].clone()).unwrap();
        let p = BenchmarkPlan {
            repetitions: 3,
            demand_bps: None,
            traffic_bps: Some(11000),
            version: 1,
        };
        let a = run_benchmark(&s, &p, None, Some((&n, &spatial)), &Control::default()).unwrap();
        assert_eq!(a.variants[0].pairs.len(), 3);
        assert!(matches!(
            &a.variants[0].route_evidence,
            RouteEvidence::PinnedRegional { .. }
        ));
        assert_ne!(a.variants[0].route_evidence, a.variants[1].route_evidence);
    }
    #[test]
    fn pinned_riyadh_controlled_two_vehicle_case() {
        // Illustrative, deliberately constructed batch: north and center
        // each have one free vehicle, requests are from center then south.
        // The real directed matrix is pinned; no actual fleet state claimed.
        let n: SpatialNetwork = serde_json::from_str(include_str!(
            "../../../labs/docs/mobility-lab/lab-04-evidence/road-network.json"
        ))
        .unwrap();
        let zone = |id| n.data.anchors.iter().position(|a| a.zone_id == id).unwrap();
        let mut costs = vec![];
        for from in [zone("center"), zone("south")] {
            let mut row = vec![];
            for supply in [zone("north"), zone("center")] {
                let cell = &n.data.pickup[supply][from];
                let leg = match cell {
                    SpatialCell::Reachable { leg, .. } => Some(*leg),
                    _ => None,
                };
                row.push(
                    leg.and_then(|l| l.scaled(8000))
                        .filter(|l| l.seconds <= 900)
                        .map(|l| l.seconds),
                );
            }
            costs.push(row);
        }
        assert_eq!(
            costs,
            vec![vec![Some(840), Some(287)], vec![None, Some(616)]]
        );
        let greedy = assign_zone(&costs, &[1, 1], false).unwrap();
        let best = assign_zone(&costs, &[1, 1], true).unwrap();
        let plans = costs
            .iter()
            .enumerate()
            .map(|(i, row)| fixture_plan(row, i).unwrap())
            .collect::<Vec<_>>();
        let (_, e) = evaluate_batch(Uuid::from_u128(1002), &plans).unwrap();
        assert_eq!(greedy, vec![Some(1), None]);
        assert_eq!(best, vec![Some(0), Some(1)]);
        assert_eq!(
            (
                e.greedy_matches,
                e.planned_matches,
                e.planned_pickup_seconds
            ),
            (1, 2, 1456)
        );
    }
    #[test]
    fn paired_ci_keeps_losses_and_undefined() {
        let dummy = |a, b, p95| SeedPair {
            seed: 0,
            scenario_sha256: String::new(),
            workload_sha256: String::new(),
            od_workload_sha256: String::new(),
            report_sha256: String::new(),
            commercial: None,
            baseline: Outcome {
                offered_or_assigned: 0,
                completed: a,
                completed_bps: 0,
                no_supply: 0,
                p95_pickup_seconds: p95,
                busy_bps: 0,
            },
            spector: Outcome {
                offered_or_assigned: 0,
                completed: b,
                completed_bps: 0,
                no_supply: 0,
                p95_pickup_seconds: None,
                busy_bps: 0,
            },
        };
        let ps = [
            dummy(3, 2, Some(1)),
            dummy(3, 3, None),
            dummy(3, 4, Some(1)),
        ];
        let v = stats(&ps, 1);
        assert_eq!((v.improved, v.tied, v.worsened), (1, 1, 1));
        assert_eq!(v.mean_delta_milli, Some(0));
        assert_eq!(v.sample_sd_milli, Some(1000));
        assert_eq!(
            (v.ci95_low_milli, v.ci95_high_milli),
            (Some(-2484), Some(2484))
        );
        let u = stats(&ps, 4);
        assert_eq!(u.n, 0);
        assert_eq!(u.mean_delta_milli, None);
    }
}
