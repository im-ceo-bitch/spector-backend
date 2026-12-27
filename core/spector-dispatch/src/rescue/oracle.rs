//! Independent small-instance checks. Enumerate physical vehicle choices
//! directly, including keeping incumbents; no optimizer or penalty encoding
//! is used to obtain either reference objective.
use super::*;
use std::cmp::Reverse;

type Row = Vec<Option<u32>>;
type Choices = Vec<Option<usize>>;

fn enumerate(
    rows: &[Row],
    used: &mut [bool],
    choices: &mut Choices,
    visit: &mut impl FnMut(&[Option<usize>]),
) {
    let Some((row, tail)) = rows.split_first() else {
        visit(choices);
        return;
    };
    choices.push(None);
    enumerate(tail, used, choices, visit);
    choices.pop();
    for (vehicle, edge) in row.iter().enumerate() {
        if edge.is_some() && !used[vehicle] {
            used[vehicle] = true;
            choices.push(Some(vehicle));
            enumerate(tail, used, choices, visit);
            choices.pop();
            used[vehicle] = false;
        }
    }
}

// The live queue prefers more matches, then shorter total pickup, then
// earlier rows. Equal objectives need not imply identical vehicle choices.
fn baseline_score(
    waiting: &[Row],
    choices: &[Option<usize>],
) -> (usize, Reverse<u32>, Reverse<usize>) {
    let mut matches = 0;
    let mut seconds = 0;
    let mut age_rank = 0;
    for (i, vehicle) in choices.iter().enumerate() {
        if let Some(j) = vehicle {
            matches += 1;
            seconds += waiting[i][*j].unwrap();
            age_rank += i;
        }
    }
    (matches, Reverse(seconds), Reverse(age_rank))
}

fn values(rows: &[Row], choices: &[Option<usize>]) -> Vec<Option<u32>> {
    assert_eq!(rows.len(), choices.len());
    rows.iter()
        .zip(choices)
        .map(|(row, pick)| pick.map(|j| row[j].expect("allocated an impossible edge")))
        .collect()
}

fn preserves(before: &[Option<u32>], after: &[Option<u32>]) -> bool {
    before.iter().zip(after).all(|(old, new)| match (old, new) {
        (None, None) => true,
        (Some(limit), Some(eta)) => eta <= limit,
        _ => false,
    })
}

fn exclusive(choices: impl Iterator<Item = usize>, width: usize) {
    let mut seen = vec![false; width];
    for j in choices {
        assert!(!seen[j], "vehicle {j} assigned twice");
        seen[j] = true;
    }
}

fn check(waiting: &[Row], gains: &[Row]) -> Allocation {
    let actual = allocate(waiting, gains).unwrap();
    let width = gains[0].len();
    // Compatibility with the exact dispatch baseline, including tie cases.
    assert_eq!(
        actual.baseline,
        crate::minimum_pickup_assignment(waiting).unwrap()
    );
    exclusive(actual.baseline.iter().flatten().copied(), width);
    exclusive(
        actual
            .protected
            .iter()
            .chain(&actual.replacements)
            .flatten()
            .copied(),
        width,
    );
    let before = values(waiting, &actual.baseline);
    let after = values(waiting, &actual.protected);
    assert!(
        preserves(&before, &after),
        "waiting={waiting:?}, before={before:?}, after={after:?}"
    );
    let saved: u32 = values(gains, &actual.replacements)
        .into_iter()
        .flatten()
        .sum();

    let mut optimum = None;
    let mut best_gain = None;
    let combined = [waiting, gains].concat();
    enumerate(
        &combined,
        &mut vec![false; width],
        &mut vec![],
        &mut |picks| {
            let (ordinary, replacements) = picks.split_at(waiting.len());
            let score = baseline_score(waiting, ordinary);
            optimum = optimum.max(Some(score));
            // Freeze individual protections to the *actual* pre-rescue plan.
            // Do not pick a different, equally optimal baseline to justify harm.
            if preserves(&before, &values(waiting, ordinary)) {
                let gain: u32 = values(gains, replacements).into_iter().flatten().sum();
                best_gain = best_gain.max(Some(gain));
            }
        },
    );
    assert_eq!(
        Some(baseline_score(waiting, &actual.baseline)),
        optimum,
        "waiting={waiting:?}"
    );
    assert_eq!(
        Some(saved),
        best_gain,
        "waiting={waiting:?}, gains={gains:?}, before={before:?}"
    );
    actual
}

#[test]
fn every_two_vehicle_contention_pattern() {
    // Exhaust all 256 presence matrices for two waiting and two rescue rows.
    // Repeat with equal costs to exercise ambiguous baselines and ties.
    for mask in 0..256 {
        for weights in [
            [1, 2, 2, 1, 1800, 121, 120, 120],
            [30, 30, 30, 30, 120, 120, 120, 120],
        ] {
            let rows: Vec<Row> = (0..4)
                .map(|i| {
                    (0..2)
                        .map(|j| {
                            let k = 2 * i + j;
                            (mask & (1 << k) != 0).then_some(weights[k])
                        })
                        .collect()
                })
                .collect();
            check(&rows[..2], &rows[2..]);
        }
    }
}

#[test]
fn seeded_mixed_batches_match_exact_optima() {
    let mut state = 0x08_02_12_20_u32;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state as usize
    };
    for _ in 0..1024 {
        let n = next() % 5;
        let m = 1 + next() % 4;
        let width = 1 + next() % 6;
        let rows: Vec<Row> = (0..n + m)
            .map(|i| {
                (0..width)
                    .map(|_| {
                        let pool = if i < n {
                            [1, 60, 60, 120, 1800]
                        } else {
                            [120, 121, 240, 900, 1800]
                        };
                        (!next().is_multiple_of(3)).then(|| pool[next() % pool.len()])
                    })
                    .collect()
            })
            .collect();
        check(&rows[..n], &rows[n..]);
    }
}

#[test]
fn cannot_exchange_riders_or_worsen_one_eta_even_by_one_second() {
    let result = check(
        &[
            vec![Some(20), Some(21)],
            vec![Some(20), None],
            vec![None, Some(1)],
        ],
        &[vec![Some(1800), Some(1800)]],
    );
    assert_eq!(result.baseline, vec![Some(0), None, Some(1)]);
    assert_eq!(result.replacements, vec![None]);
    let result = check(&[vec![Some(20), Some(21)]], &[vec![Some(1800), None]]);
    assert_eq!(result.replacements, vec![None]);
}

#[test]
fn gain_dominates_number_of_swaps_and_local_greedy() {
    let result = check(&[], &[vec![Some(1800), Some(120)], vec![Some(120), None]]);
    assert_eq!(result.replacements, vec![Some(0), None]);
    let result = check(&[], &[vec![Some(900), Some(899)], vec![Some(800), None]]);
    assert_eq!(result.replacements, vec![Some(1), Some(0)]);
}

#[test]
fn equal_eta_chain_can_free_a_vehicle_for_rescue() {
    let waiting = [
        vec![Some(40), Some(40), None],
        vec![None, Some(40), Some(40)],
    ];
    // Force an already-used endpoint, regardless of the solver's tie-break.
    let baseline = crate::minimum_pickup_assignment(&waiting).unwrap();
    let end = if baseline[0] == Some(0) { 0 } else { 2 };
    let mut gain = vec![None; 3];
    gain[end] = Some(120);
    let result = check(&waiting, &[gain]);
    assert_eq!(result.replacements, vec![Some(end)]);
}

#[test]
fn full_batch_keeps_ordinary_coverage_at_maximum_width() {
    // Disjoint sets of twelve options yield a closed-form optimum at the
    // upper bound. Each rescue also competes for one protected vehicle.
    let width = 384;
    let mut waiting = vec![vec![None; width]; 16];
    let mut gains = vec![vec![None; width]; 16];
    for i in 0..16 {
        for j in 0..12 {
            waiting[i][12 * i + j] = Some(1 + j as u32);
            gains[i][192 + 12 * i + j] = Some(120 + j as u32);
        }
        gains[i][192 + 12 * i] = None;
        gains[i][12 * i] = Some(1800);
    }
    let result = allocate(&waiting, &gains).unwrap();
    let expected: Choices = (0..16).map(|i| Some(i * 12)).collect();
    assert_eq!(result.baseline, expected);
    assert_eq!(result.protected, expected);
    let best: Choices = (0..16).map(|i| Some(192 + 12 * i + 11)).collect();
    assert_eq!(result.replacements, best);
}
