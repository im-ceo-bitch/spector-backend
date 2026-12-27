//! Stabilize the absolute arrival instant. A clock ticking down is not a shift.
//! Pilot thresholds in this versioned policy are not fitted operator statistics.
use super::EstimateBasis;
use serde::Serialize;

const MIN_SHIFT_MS: i64 = 30_000;
const MAX_SHIFT_MS: i64 = 60_000;
const CONFIRM_AFTER_MS: i64 = 2_000;
const CONFIRM_WITHIN_MS: i64 = 15_000;
const AGREEMENT_MS: u64 = 15_000;
const NEAR_MS: i64 = 15_000;
const MAX_LAG_MS: i64 = 8_000;
const TIME_CONSTANT_MS: f64 = 6_000.;

#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Initial,
    Updated,
    Smoothed,
    Replanned,
    AwaitingConfirmation,
    ConfirmedChange,
    NearTarget,
    /// No positive travel time remains at evaluation. Not an arrival event.
    NoCountdown,
}

pub(super) struct Signal {
    pub now_ms: i64,
    pub recorded_at_ms: i64,
    pub accurate: bool,
    pub new_fix: bool,
    pub arrival_ms: i64,
    pub distance_m: f64,
    pub path: Vec<u32>,
    pub basis: EstimateBasis,
    pub valid_until_ms: i64,
}

#[derive(Clone, Copy)]
pub(super) struct Outcome {
    pub decision: Decision,
    pub arrival: Option<i64>,
    pub until: i64,
}

struct Anchor {
    fix: i64,
    raw: i64,
    published: i64,
    until: i64,
    path: Vec<u32>,
    basis: EstimateBasis,
    decision: Decision,
}

struct Pending {
    fix: i64,
    arrival: i64,
    until: i64,
}

#[derive(Default)]
pub(super) struct Filter {
    anchor: Option<Anchor>,
    pending: Option<Pending>,
}

impl Filter {
    pub(super) fn apply(&mut self, s: Signal) -> Outcome {
        let raw = s.arrival_ms;
        let until = s.valid_until_ms;
        let remaining = raw - s.now_ms;
        if remaining <= 0 || s.distance_m <= 0. {
            *self = Self::default();
            return Outcome {
                decision: Decision::NoCountdown,
                arrival: None,
                until,
            };
        }
        // Do not keep an old minutes-away estimate over a good, nearby fix.
        if s.new_fix && s.accurate && raw - s.recorded_at_ms <= NEAR_MS && s.distance_m <= 75. {
            return self.accept(s, raw, Decision::NearTarget, until);
        }
        let Some(old) = &self.anchor else {
            return self.accept(s, raw, Decision::Initial, until);
        };
        let dt = s.recorded_at_ms - old.fix;
        if s.new_fix && s.now_ms - old.fix >= spector_telemetry::FRESH_MS {
            return self.accept(s, raw, Decision::Initial, until);
        }
        // Driving through the next edge on the same route is not a detour.
        let same_path = old.path.ends_with(&s.path);
        let related = same_path && old.basis == s.basis && old.until > s.now_ms;
        if dt == 0 && related && raw == old.raw && old.published > s.now_ms {
            return self.accept(s, old.published, old.decision, old.until.min(until));
        }
        let shift = ((old.published - s.now_ms) / 5).clamp(MIN_SHIFT_MS, MAX_SHIFT_MS);
        if raw.abs_diff(old.published) >= shift as u64 {
            // A repeated GET is never another independent GPS observation.
            // Keep the first consistent sample through sub-second updates.
            let pending = self.pending.as_ref().filter(|p| {
                p.until > s.now_ms
                    && s.recorded_at_ms - p.fix <= CONFIRM_WITHIN_MS
                    && p.arrival.abs_diff(raw) <= AGREEMENT_MS
            });
            if s.new_fix
                && s.accurate
                && pending.is_some_and(|p| s.recorded_at_ms - p.fix >= CONFIRM_AFTER_MS)
            {
                return self.accept(s, raw, Decision::ConfirmedChange, until);
            }
            if pending.is_none() || !s.accurate {
                self.pending = s.accurate.then_some(Pending {
                    fix: s.recorded_at_ms,
                    arrival: raw,
                    until,
                });
            }
            return Outcome {
                decision: Decision::AwaitingConfirmation,
                arrival: None,
                until,
            };
        }
        if !same_path {
            return self.accept(s, raw, Decision::Replanned, until);
        }
        // Blend independent fixes only on an unchanged route and with live
        // inputs. Never extend either contributing estimate beyond its expiry.
        // Rounding each road leg already introduces up to one second of
        // variation. Do not create sub-second lag for a change of that size.
        if related
            && dt > 0
            && remaining > NEAR_MS
            && old.published > s.now_ms
            && s.accurate
            && raw.abs_diff(old.published) > 1_000
        {
            let keep = (-(dt as f64) / TIME_CONSTANT_MS).exp();
            let limit = MAX_LAG_MS.min(remaining / 10);
            let adjustment =
                (((old.published - raw) as f64 * keep).round() as i64).clamp(-limit, limit);
            if adjustment != 0 {
                return self.accept(
                    s,
                    raw + adjustment,
                    Decision::Smoothed,
                    until.min(old.until),
                );
            }
        }
        self.accept(s, raw, Decision::Updated, until)
    }

    fn accept(&mut self, s: Signal, at: i64, decision: Decision, until: i64) -> Outcome {
        self.anchor = Some(Anchor {
            fix: s.recorded_at_ms,
            raw: s.arrival_ms,
            published: at,
            until,
            path: s.path,
            basis: s.basis,
            decision,
        });
        self.pending = None;
        Outcome {
            decision,
            arrival: Some(at),
            until,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(t: i64, arrival: i64) -> Signal {
        Signal {
            now_ms: t + 100,
            recorded_at_ms: t,
            accurate: true,
            new_fix: true,
            arrival_ms: arrival,
            distance_m: 200.,
            path: vec![1, 2, 3],
            basis: EstimateBasis::FleetProbes,
            valid_until_ms: t + 30_000,
        }
    }

    #[test]
    fn polling_does_not_make_the_same_measurement_imminent() {
        let mut f = Filter::default();
        f.apply(sample(1_000, 421_000));
        let near = |now_ms, new_fix, arrival_ms| Signal {
            now_ms,
            new_fix,
            arrival_ms,
            distance_m: 60.,
            ..sample(5_000, 25_000)
        };
        assert_eq!(
            f.apply(near(5_100, true, 25_000)).decision,
            Decision::AwaitingConfirmation
        );
        assert_eq!(f.apply(near(11_000, false, 25_000)).arrival, None);
        assert_eq!(f.apply(near(12_000, false, 17_000)).arrival, None);
        let measured = Signal {
            distance_m: 58.,
            ..sample(13_000, 23_000)
        };
        assert_eq!(f.apply(measured).decision, Decision::NearTarget);
    }

    #[test]
    fn confirmation_requires_independent_consistent_and_timely_evidence() {
        let mut f = Filter::default();
        f.apply(sample(1_000, 421_000));
        for t in [3000, 3150, 3450, 4800] {
            assert_eq!(f.apply(sample(t, 61_000)).arrival, None);
        }
        assert_eq!(
            f.apply(sample(5_000, 61_000)).decision,
            Decision::ConfirmedChange
        );
        assert_eq!(f.apply(sample(8_000, 220_000)).arrival, None);
        assert_eq!(f.apply(sample(10_000, 310_000)).arrival, None);
        assert_eq!(
            f.apply(Signal {
                accurate: false,
                ..sample(13_000, 310_000)
            })
            .arrival,
            None
        );
        assert_eq!(f.apply(sample(15_000, 310_000)).arrival, None);
        assert_eq!(f.apply(sample(31_000, 310_000)).arrival, None);
        assert_eq!(
            f.apply(sample(34_000, 310_000)).decision,
            Decision::ConfirmedChange
        );
    }

    #[test]
    fn no_blending_across_a_different_road_or_expired_evidence() {
        let mut f = Filter::default();
        f.apply(sample(1_000, 180_000));
        let suffix = Signal {
            path: vec![2, 3],
            ..sample(6_000, 190_000)
        };
        assert_eq!(f.apply(suffix).decision, Decision::Smoothed);
        let detour = Signal {
            path: vec![4, 3],
            ..sample(9_000, 200_000)
        };
        let changed = f.apply(detour);
        assert_eq!(changed.decision, Decision::Replanned);
        assert_eq!(changed.arrival, Some(200_000));
        let missing = Signal {
            basis: EstimateBasis::StaticBaseline,
            path: vec![3],
            ..sample(12_000, 190_000)
        };
        assert_eq!(f.apply(missing).arrival, Some(190_000));
        let mut g = Filter::default();
        g.apply(Signal {
            valid_until_ms: 3_000,
            ..sample(1_000, 180_000)
        });
        assert_eq!(g.apply(sample(3_000, 190_000)).arrival, Some(190_000));
        let delayed = Signal {
            now_ms: 33_000,
            ..sample(28_000, 80_000)
        };
        assert_eq!(g.apply(delayed).decision, Decision::Initial);
    }

    #[test]
    fn moderate_alternating_noise_and_a_real_delay_have_distinct_costs() {
        // One test of filter behaviour under known inputs, not a fleet KPI.
        let mut f = Filter::default();
        let mut raw_error = 0;
        let mut display_error = 0;
        for tick in 0..12 {
            let t = 1_000 + tick * 4_000;
            let raw = 180_000 + if tick % 2 == 0 { 8000 } else { -8000 };
            let shown = f.apply(sample(t, raw)).arrival.unwrap();
            raw_error += (raw - 180_000).abs();
            display_error += (shown - 180_000).abs();
            assert!(shown.abs_diff(raw) <= 8000);
        }
        assert!(display_error < raw_error);
        let real = f.apply(sample(49_000, 200_000)).arrival.unwrap();
        assert!((192_000..200_000).contains(&real));
        println!("Synthetic alternating ±8s, 12 ticks, mean absolute error {:.3}s → {:.3}s. Next real +20s delay understated by {:.3}s.",
        raw_error as f64/12000.,display_error as f64/12000.,(200000-real) as f64/1000.);
    }
}
