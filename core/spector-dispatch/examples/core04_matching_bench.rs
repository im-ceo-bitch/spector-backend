//! Deterministic synthetic solver evaluation, not server or fleet throughput.
//! Matrix costs are simulated directed ETA evidence, not measured KSA roads.
use spector_dispatch::*;
use spector_eta::{EstimateBasis, PickupQuote};
use spector_telemetry::Coordinate;
use spector_traffic::SnapshotStatus;
use std::time::Instant;
use uuid::Uuid;

const WINDOWS: usize = 1000;
const ROWS: usize = 16;
const COLS: usize = 16;
const NOW: i64 = 1_800_000_000_000;
fn id(x: usize) -> Uuid {
    Uuid::from_u128(x as u128 + 1)
}
fn random(state: &mut u64) -> u32 {
    // Fixed seed LCG for reproducible synthetic fixtures, not cryptography.
    *state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
    (*state >> 32) as u32
}
fn candidate(j: usize, seconds: u32) -> RankedCandidate {
    RankedCandidate {
        session_id: id(100 + j),
        session_revision: 1,
        fleet_id: id(1),
        driver_id: id(200 + j),
        vehicle_id: id(300 + j),
        coordinate: Coordinate {
            lon: 46.67,
            lat: 24.7,
        },
        fix_recorded_at_ms: NOW - 50,
        accuracy_m: 3.,
        geodesic_distance_m: 100.,
        quote: PickupQuote {
            pickup_seconds: u64::from(seconds),
            pickup_distance_m: f64::from(seconds) * 5.,
            passenger_seconds: 300,
            passenger_distance_m: 1500.,
            pickup_basis: EstimateBasis::StaticBaseline,
            passenger_basis: EstimateBasis::StaticBaseline,
        },
    }
}
fn score(costs: &[Vec<Option<u32>>], assignment: &[Option<usize>]) -> (usize, u64) {
    let mut matched = 0;
    let mut sum = 0;
    for (i, j) in assignment.iter().enumerate() {
        if let Some(j) = j {
            matched += 1;
            sum += u64::from(costs[i][*j].expect("infeasible assignment"))
        }
    }
    (matched, sum)
}
fn main() {
    let mut seed = 42;
    let mut samples = Vec::with_capacity(WINDOWS);
    let (mut opt, mut greedy, mut eq_windows, mut eq_opt_eta, mut eq_greedy_eta, mut improved) =
        (0, 0, 0, 0, 0, 0);
    for window in 0..WINDOWS {
        let mut costs = Vec::with_capacity(ROWS);
        let mut plans = Vec::with_capacity(ROWS);
        for i in 0..ROWS {
            let mut row = vec![None; COLS];
            let mut ranked = Vec::new();
            for (j, cost) in row.iter_mut().enumerate() {
                // Sparse eligibility plus regular asymmetric and constrained demand.
                if random(&mut seed) % 100 < 35 && ranked.len() < 12 {
                    let sec = 10 + random(&mut seed) % 590;
                    *cost = Some(sec);
                    ranked.push(candidate(j, sec));
                }
            }
            ranked.sort_by_key(|c| (c.quote.pickup_seconds, c.vehicle_id));
            let considered = ranked.len();
            let trip_id = id(1000 + window * ROWS + i);
            plans.push(Plan {
                schema_version: SCHEMA,
                policy: POLICY.into(),
                trip_id,
                request: DispatchRequest {
                    dispatch_id: id(100000 + window * ROWS + i),
                    expected_revision: 1,
                    graph_sha256: "a".repeat(64),
                    radius_m: 3000,
                    candidate_limit: 12,
                    max_pickup_seconds: 900,
                    avoid_tolls: false,
                },
                evaluated_at_ms: NOW,
                traffic_status: SnapshotStatus::Missing,
                traffic_as_of_ms: None,
                route_evaluation: None,
                considered,
                unreachable: 0,
                above_pickup_limit: 0,
                disposition: if ranked.is_empty() {
                    Disposition::NoEligibleSupply
                } else {
                    Disposition::Ranked
                },
                ranked,
            });
            costs.push(row);
        }
        let batch_id = id(window + 200000);
        let begin = Instant::now();
        let (optimal, evidence) = evaluate_batch(batch_id, &plans).unwrap();
        samples.push(begin.elapsed().as_micros());
        // Simulator consumes exactly this primitive. Verify the objective
        // against the runtime projection (unused columns are harmless).
        let expected = score(&costs, &minimum_pickup_assignment(&costs).unwrap());
        assert_eq!(
            expected,
            (optimal.matched.len(), optimal.total_pickup_seconds)
        );
        assert_eq!(evaluate_batch(batch_id, &plans).unwrap().0, optimal);
        assert!(evidence.planned_matches >= evidence.greedy_matches);
        opt += evidence.planned_matches;
        greedy += evidence.greedy_matches;
        if evidence.planned_matches > evidence.greedy_matches {
            improved += 1;
        }
        if evidence.planned_matches == evidence.greedy_matches {
            eq_windows += 1;
            eq_opt_eta += evidence.planned_pickup_seconds;
            eq_greedy_eta += evidence.greedy_pickup_seconds;
            assert!(evidence.planned_pickup_seconds <= evidence.greedy_pickup_seconds);
        }
    }
    samples.sort_unstable();
    println!(
        "windows={WINDOWS} trips={} candidate_columns={COLS} seed=42",
        WINDOWS * ROWS
    );
    println!(
        "optimal_matches={opt} greedy_matches={greedy} cardinality_improved_windows={improved}"
    );
    println!("equal_cardinality_windows={eq_windows} optimal_eta_seconds={eq_opt_eta} greedy_eta_seconds={eq_greedy_eta}");
    println!(
        "solver_wrapper_debug_us p50={} p95={} p99={} max={}",
        samples[WINDOWS / 2],
        samples[WINDOWS * 95 / 100],
        samples[WINDOWS * 99 / 100],
        samples[WINDOWS - 1]
    );
    println!("runtime_vs_simulation_primitive_objective_parity={WINDOWS}/{WINDOWS} deterministic_replay={WINDOWS}/{WINDOWS}");
}
