//! Offline paired replay for one confirmed assignment and one arrival event.
//! Core separately measures operational delays and calibrates dispatch promises.
//! All timestamps are UTC Unix milliseconds.
use crate::EtaError;
use serde::Serialize;
use uuid::Uuid;

/// Per stream. Split longer experiments by assignment, never truncate to fit.
pub const MAX_PREDICTIONS: usize = 16_384;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Leg {
    Pickup,
    Dropoff,
}

#[derive(Clone, Copy, Debug)]
pub struct Arrival {
    /// Unique to this assignment revision, including across vehicle changes.
    pub assignment_id: Uuid,
    pub leg: Leg,
    /// Independently confirmed arrival. Never infer this from an ETA reaching zero.
    pub actual_at_ms: i64,
}

#[derive(Clone, Copy, Debug)]
pub struct Prediction {
    pub assignment_id: Uuid,
    pub leg: Leg,
    pub evaluated_at_ms: i64,
    /// Latest time any input became available to the predictor, including
    /// receipt time of delayed fixes and publication time of traffic data.
    pub latest_input_at_ms: i64,
    /// Use None for an unavailable forecast at a scheduled evaluation.
    pub arrival_at_ms: Option<i64>,
}

#[derive(Debug, Serialize)]
pub struct Metrics {
    pub mae_ms: f64,
    /// Mean of predicted minus actual. Positive means a late prediction.
    pub bias_ms: f64,
    /// Nearest-rank percentile of absolute errors.
    pub p95_abs_ms: u64,
    /// Changes to the absolute arrival timestamp at or above the threshold.
    pub shifts: usize,
}

#[derive(Debug, Serialize)]
pub struct Comparison {
    /// Union of evaluation timestamps, including explicit missing forecasts.
    pub samples: usize,
    pub baseline_missing: usize,
    pub candidate_missing: usize,
    pub matched: usize,
    /// Adjacent pairs of timestamps with both forecasts at both instants.
    pub comparable_shifts: usize,
    /// Both metrics objects are absent when there are no matched predictions.
    pub baseline: Option<Metrics>,
    pub candidate: Option<Metrics>,
}

/// Give each exact timestamp with two forecasts one vote. Never interpolate,
/// match across time or carry a prediction across a missing evaluation.
/// Record unavailable ticks explicitly when both systems skip a scheduled time.
/// The caller supplies a single authorized replay, its evaluation schedule,
/// genuine data availability times and the independently verified outcome.
pub fn compare(
    actual: Arrival,
    baseline: &[Prediction],
    candidate: &[Prediction],
    shift_threshold_ms: u64,
) -> Result<Comparison, EtaError> {
    if actual.assignment_id.is_nil() || actual.actual_at_ms <= 0 || shift_threshold_ms == 0 {
        return Err(EtaError::Invalid("invalid replay event or shift threshold"));
    }
    for stream in [baseline, candidate] {
        if stream.len() > MAX_PREDICTIONS {
            return Err(EtaError::Invalid("too many predictions in ETA replay"));
        }
        let mut previous = 0;
        for p in stream {
            if p.assignment_id != actual.assignment_id
                || p.leg != actual.leg
                || p.evaluated_at_ms <= previous
                || p.evaluated_at_ms >= actual.actual_at_ms
                || !(1..=p.evaluated_at_ms).contains(&p.latest_input_at_ms)
                || p.arrival_at_ms.is_some_and(|at| at < p.evaluated_at_ms)
            {
                return Err(EtaError::Invalid("inconsistent or non-causal ETA replay"));
            }
            previous = p.evaluated_at_ms;
        }
    }

    let mut left = baseline.iter().peekable();
    let mut right = candidate.iter().peekable();
    let mut a = Errors::default();
    let mut b = Errors::default();
    let mut samples = 0;
    let mut baseline_missing = 0;
    let mut candidate_missing = 0;
    let mut comparable_shifts = 0;
    let mut last = None;
    while let Some(at) = [left.peek(), right.peek()]
        .into_iter()
        .flatten()
        .map(|p| p.evaluated_at_ms)
        .min()
    {
        samples += 1;
        let x = left
            .next_if(|p| p.evaluated_at_ms == at)
            .and_then(|p| p.arrival_at_ms);
        let y = right
            .next_if(|p| p.evaluated_at_ms == at)
            .and_then(|p| p.arrival_at_ms);
        baseline_missing += usize::from(x.is_none());
        candidate_missing += usize::from(y.is_none());
        if let (Some(x), Some(y)) = (x, y) {
            if let Some((px, py)) = last {
                comparable_shifts += 1;
                a.shifts += usize::from(x.abs_diff(px) >= shift_threshold_ms);
                b.shifts += usize::from(y.abs_diff(py) >= shift_threshold_ms);
            }
            a.record(x - actual.actual_at_ms);
            b.record(y - actual.actual_at_ms);
            last = Some((x, y));
        } else {
            last = None;
        }
    }
    Ok(Comparison {
        samples,
        baseline_missing,
        candidate_missing,
        matched: a.absolute.len(),
        comparable_shifts,
        baseline: a.finish(),
        candidate: b.finish(),
    })
}

#[derive(Default)]
struct Errors {
    signed_sum: i128,
    absolute: Vec<u64>,
    shifts: usize,
}
impl Errors {
    fn record(&mut self, error: i64) {
        self.signed_sum += i128::from(error);
        self.absolute.push(error.unsigned_abs());
    }

    fn finish(mut self) -> Option<Metrics> {
        let n = self.absolute.len();
        if n == 0 {
            return None;
        }
        let rank = (n * 95).div_ceil(100);
        let total: u128 = self.absolute.iter().copied().map(u128::from).sum();
        Some(Metrics {
            mae_ms: total as f64 / n as f64,
            bias_ms: self.signed_sum as f64 / n as f64,
            p95_abs_ms: *self.absolute.select_nth_unstable(rank - 1).1,
            shifts: self.shifts,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EVENT: Arrival = Arrival {
        assignment_id: Uuid::from_u128(1),
        leg: Leg::Pickup,
        actual_at_ms: 1_000_000,
    };

    fn tick(t: i64, error: i64) -> Prediction {
        Prediction {
            assignment_id: EVENT.assignment_id,
            leg: EVENT.leg,
            evaluated_at_ms: t,
            latest_input_at_ms: t,
            arrival_at_ms: Some(EVENT.actual_at_ms + error),
        }
    }

    #[test]
    fn absolute_arrival_does_not_jump_during_a_countdown() {
        let old = [tick(1, 30_000), tick(100_001, -30_000)];
        let new = [tick(1, -1_000), tick(100_001, -1_000)];
        let r = compare(EVENT, &old, &new, 60_000).unwrap();
        assert_eq!((r.matched, r.comparable_shifts), (2, 1));
        let old = r.baseline.unwrap();
        let new = r.candidate.unwrap();
        assert_eq!((old.mae_ms, old.bias_ms, old.shifts), (30_000., 0., 1));
        assert_eq!((new.mae_ms, new.bias_ms, new.shifts), (1_000., -1_000., 0));
    }

    #[test]
    fn exact_timestamp_join_counts_missing_and_breaks_shift_chains() {
        let missing = Prediction {
            arrival_at_ms: None,
            ..tick(4, 0)
        };
        let old = [tick(1, 8), tick(2, 100), missing, tick(5, -2)];
        let new = [tick(1, -1), tick(3, 900), tick(4, 42), tick(5, 3)];
        let r = compare(EVENT, &old, &new, 1).unwrap();
        assert_eq!((r.samples, r.matched, r.comparable_shifts), (5, 2, 0));
        assert_eq!((r.baseline_missing, r.candidate_missing), (2, 1));
        assert_eq!(r.baseline.unwrap().mae_ms, 5.);
        assert_eq!(r.candidate.unwrap().bias_ms, 1.);
        let r = compare(EVENT, &old, &[], 1).unwrap();
        assert_eq!((r.samples, r.candidate_missing, r.matched), (4, 4, 0));
        assert!(r.baseline.is_none() && r.candidate.is_none());
    }

    #[test]
    fn nearest_rank_and_wide_sums() {
        let mut stream: Vec<_> = (1..=20).map(|t| tick(t, -t)).collect();
        let r = compare(EVENT, &stream, &stream, 1).unwrap();
        assert_eq!(r.baseline.unwrap().p95_abs_ms, 19);
        for p in &mut stream {
            p.arrival_at_ms = Some(i64::MAX);
        }
        let r = compare(EVENT, &stream, &stream, 1).unwrap();
        let m = r.baseline.unwrap();
        let delta = (i64::MAX - EVENT.actual_at_ms) as u64;
        assert_eq!(m.p95_abs_ms, delta);
        assert!((m.bias_ms - delta as f64).abs() <= f64::EPSILON * m.bias_ms);
    }

    #[test]
    fn rejects_leakage_duplicates_bad_order_mixed_events_and_excess_work() {
        let p = tick(10, 0);
        for bad in [
            Prediction {
                latest_input_at_ms: 11,
                ..p
            },
            Prediction {
                arrival_at_ms: Some(9),
                ..p
            },
            Prediction {
                leg: Leg::Dropoff,
                ..p
            },
            Prediction {
                assignment_id: Uuid::from_u128(2),
                ..p
            },
            tick(EVENT.actual_at_ms, 0),
        ] {
            assert!(compare(EVENT, &[], &[bad], 1).is_err());
        }
        assert!(compare(EVENT, &[p, p], &[], 1).is_err());
        assert!(compare(EVENT, &[p, tick(9, 0)], &[], 1).is_err());
        assert!(compare(EVENT, &[p], &[p], 0).is_err());
        let stream: Vec<_> = (1..=MAX_PREDICTIONS + 1)
            .map(|t| tick(t as i64, 0))
            .collect();
        assert!(compare(EVENT, &stream, &[], 1).is_err());
    }
}
