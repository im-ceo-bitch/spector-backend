//! Aggregate, cohort-scoped price-response evidence. No passenger identity,
//! offline hail inference, or automatic extrapolation beyond observed prices.
use super::*;

const PPM: u32 = 1_000_000;
const MAX_ELASTICITY_BPS: u32 = 40_000;
const MIN_SAMPLES: u32 = 500;
const MAX_SAMPLES: u32 = 10_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Range {
    pub low: u32,
    pub central: u32,
    pub high: u32,
}
impl Range {
    pub(super) fn valid(self, max: u32) -> bool {
        self.low <= self.central && self.central <= self.high && self.high <= max
    }
    pub(super) fn values(self) -> [u32; 3] {
        [self.low, self.central, self.high]
    }
}

/// Distinct, eligible quote exposures, not trips, taps, or repeated retries.
/// Price is the actual gross fare relative to the same reference SAR fare.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExposureArm {
    pub gross_ratio_bps: u32,
    pub exposures: u32,
    pub accepted: u32,
}
impl ExposureArm {
    fn valid(self) -> bool {
        (MIN_SAMPLES..=MAX_SAMPLES).contains(&self.exposures)
            && self.accepted >= 50
            && self.accepted <= self.exposures - 50
    }
    fn rate(self) -> f64 {
        f64::from(self.accepted) / f64::from(self.exposures)
    }
    // Wilson score interval, z=1.96. Not a simultaneous causal confidence
    // interval; conservative endpoint sensitivity bounds for shadow decisions.
    fn interval(self) -> (f64, f64) {
        wilson_interval(self.accepted, self.exposures)
    }
}
/// Caller validates counts (positive trials, successes <= trials).
pub(super) fn wilson_interval(successes: u32, trials: u32) -> (f64, f64) {
    let n = f64::from(trials);
    let p = f64::from(successes) / n;
    let z = 1.96_f64;
    let d = 1.0 + z * z / n;
    let c = (p + z * z / (2.0 * n)) / d;
    let h = z * ((p * (1.0 - p) / n + z * z / (4.0 * n * n)).sqrt()) / d;
    ((c - h).max(0.0), (c + h).min(1.0))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ElasticityAssumption {
    pub control_conversion_ppm: Range,
    /// Magnitude of own-price elasticity, separately for each direction.
    pub discount_elasticity_bps: Range,
    pub uplift_elasticity_bps: Range,
    pub min_gross_ratio_bps: u32,
    pub max_gross_ratio_bps: u32,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ElasticitySource {
    Synthetic {
        assumptions: ElasticityAssumption,
    },
    /// Operator attests randomized, comparable, disjoint arms; the engine
    /// checks counts and response, not the truth of the attestation.
    ControlledExperiment {
        experiment_ref: String,
        randomized_comparable_disjoint: bool,
        discount: ExposureArm,
        control: ExposureArm,
        uplift: ExposureArm,
    },
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ElasticityEvidence {
    pub scope: PricingScope,
    pub evidence_ref: String,
    pub observed_from_ms: i64,
    pub observed_until_ms: i64,
    pub valid_until_ms: i64,
    pub source: ElasticitySource,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ElasticityModel {
    pub calibrated: bool,
    pub control_conversion_ppm: Range,
    pub discount_elasticity_bps: Range,
    pub uplift_elasticity_bps: Range,
    pub min_gross_ratio_bps: u32,
    pub max_gross_ratio_bps: u32,
}
impl ElasticityModel {
    pub(super) fn conversion(&self, ratio: f64, baseline: u32, epsilon: u32) -> u32 {
        (f64::from(baseline) * ratio.powf(-f64::from(epsilon) / 10_000.0))
            .round()
            .clamp(0.0, f64::from(PPM)) as u32
    }
    pub(super) fn permits(&self, baseline: u64, candidate: u64) -> bool {
        u128::from(candidate) * 10_000
            >= u128::from(baseline) * u128::from(self.min_gross_ratio_bps)
            && u128::from(candidate) * 10_000
                <= u128::from(baseline) * u128::from(self.max_gross_ratio_bps)
    }
}
fn range_scaled(low: f64, central: f64, high: f64, scale: f64, max: u32) -> Option<Range> {
    if !low.is_finite()
        || !central.is_finite()
        || !high.is_finite()
        || low < 0.0
        || low > central
        || central > high
        || high * scale > f64::from(max)
    {
        return None;
    }
    Some(Range {
        low: (low * scale).floor() as u32,
        central: (central * scale).round() as u32,
        high: (high * scale).ceil() as u32,
    })
}
fn fit_pair(lower_price: ExposureArm, higher_price: ExposureArm) -> Option<Range> {
    let (l0, l1) = lower_price.interval();
    let (h0, h1) = higher_price.interval();
    // Demand direction must survive interval overlap; no fitting noise or
    // forcing implausible coefficients into a convenient allowed range.
    if l0 <= h1 {
        return None;
    }
    let log_price =
        (f64::from(higher_price.gross_ratio_bps) / f64::from(lower_price.gross_ratio_bps)).ln();
    range_scaled(
        (l0 / h1).ln() / log_price,
        (lower_price.rate() / higher_price.rate()).ln() / log_price,
        (l1 / h0).ln() / log_price,
        10_000.0,
        MAX_ELASTICITY_BPS,
    )
}

/// Returns no model for insufficient, inconsistent, stale or unapproved data.
pub fn estimate_elasticity(
    e: &ElasticityEvidence,
    mode: RuntimeMode,
    now: i64,
) -> Option<ElasticityModel> {
    if !e.scope.valid()
        || !opaque_ref(&e.evidence_ref)
        || !valid_window(e.observed_from_ms, e.observed_until_ms, 90 * DAY_MS)
        || e.observed_until_ms > now
        || now >= e.valid_until_ms
        || !valid_window(e.observed_until_ms, e.valid_until_ms, 30 * DAY_MS)
    {
        return None;
    }
    match &e.source {
        ElasticitySource::Synthetic { assumptions: a } if mode == RuntimeMode::Sandbox => {
            if !a.control_conversion_ppm.valid(PPM)
                || a.control_conversion_ppm.low == 0
                || !a.discount_elasticity_bps.valid(MAX_ELASTICITY_BPS)
                || !a.uplift_elasticity_bps.valid(MAX_ELASTICITY_BPS)
                || !(5_000..=10_000).contains(&a.min_gross_ratio_bps)
                || !(10_000..=20_000).contains(&a.max_gross_ratio_bps)
            {
                return None;
            }
            Some(ElasticityModel {
                calibrated: false,
                control_conversion_ppm: a.control_conversion_ppm,
                discount_elasticity_bps: a.discount_elasticity_bps,
                uplift_elasticity_bps: a.uplift_elasticity_bps,
                min_gross_ratio_bps: a.min_gross_ratio_bps,
                max_gross_ratio_bps: a.max_gross_ratio_bps,
            })
        }
        ElasticitySource::ControlledExperiment {
            experiment_ref,
            randomized_comparable_disjoint,
            discount,
            control,
            uplift,
        } if mode == RuntimeMode::Production => {
            if !*randomized_comparable_disjoint
                || !opaque_ref(experiment_ref)
                || ![discount, control, uplift].iter().all(|a| a.valid())
                || !(5_000..=9_500).contains(&discount.gross_ratio_bps)
                || control.gross_ratio_bps != 10_000
                || !(10_500..=20_000).contains(&uplift.gross_ratio_bps)
            {
                return None;
            }
            let (low, high) = control.interval();
            Some(ElasticityModel {
                calibrated: true,
                control_conversion_ppm: range_scaled(low, control.rate(), high, 1_000_000.0, PPM)?,
                discount_elasticity_bps: fit_pair(*discount, *control)?,
                uplift_elasticity_bps: fit_pair(*control, *uplift)?,
                min_gross_ratio_bps: discount.gross_ratio_bps,
                max_gross_ratio_bps: uplift.gross_ratio_bps,
            })
        }
        _ => None,
    }
}
