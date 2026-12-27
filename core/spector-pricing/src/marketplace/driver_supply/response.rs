//! One disjoint, opt-in driver opportunity cohort, measured at a specified
//! per-completion driver net-proxy amount. Not a prediction of individual pay.
use super::*;

const PPM: u32 = 1_000_000;
const MAX_SIGNAL: u32 = 1_000_000;
const MAX_ARMS: usize = 5;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SupplyCohort {
    pub scope: PricingScope,
    pub pricing_policy_id: String,
    pub pricing_policy_version: u32,
    pub incentive_policy_id: String,
    pub incentive_policy_version: u32,
    /// Stable eligible-driver population definition; not a driver's identity.
    pub opportunity_cohort_id: String,
    pub kind: SupplyKind,
    pub origin_zone_id: String,
}
impl SupplyCohort {
    pub(super) fn valid(&self) -> bool {
        self.scope.valid()
            && self.pricing_policy_version > 0
            && self.incentive_policy_version > 0
            && [
                &self.pricing_policy_id,
                &self.incentive_policy_id,
                &self.opportunity_cohort_id,
                &self.origin_zone_id,
            ]
            .into_iter()
            .all(|v| opaque_ref(v))
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SupplyKind {
    /// Opt-in, contactable, newly available drivers (not every offline driver).
    Activation,
    /// Outside the already counted balance pool, with verified donor surplus.
    Reposition,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResponsePoint {
    /// Driver share + conditional completion bonus - allocated trip and entry cost.
    pub net_proxy_halalas: u32,
    pub ready_at_probe_ppm: Range,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SupplyExperimentArm {
    pub net_proxy_halalas: u32,
    /// Unique eligible, opt-in driver/vehicle pairs exposed to a comparable offer.
    pub exposed: u32,
    /// Verified eligible, available at the approved probe in the next 300 s.
    pub ready_at_probe: u32,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum SupplyResponseSource {
    Synthetic {
        points: Vec<ResponsePoint>,
    },
    ControlledExperiment {
        experiment_ref: String,
        randomized_comparable_disjoint: bool,
        /// Attests no simultaneous unisolated offer, different payout terms,
        /// donor conditions, or other intervention across experiment arms.
        isolated_offer_effect: bool,
        arms: Vec<SupplyExperimentArm>,
    },
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SupplyResponseEvidence {
    pub cohort: SupplyCohort,
    pub evidence_ref: String,
    pub horizon_seconds: u32,
    pub observed_from_ms: i64,
    pub observed_until_ms: i64,
    pub valid_until_ms: i64,
    pub source: SupplyResponseSource,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SupplyResponseModel {
    pub calibrated: bool,
    pub points: Vec<ResponsePoint>,
}
fn valid_points(p: &[ResponsePoint], calibrated: bool) -> bool {
    (3..=MAX_ARMS).contains(&p.len())
        && p.iter()
            .all(|x| x.net_proxy_halalas <= MAX_SIGNAL && x.ready_at_probe_ppm.valid(PPM))
        && p.windows(2).all(|w| {
            let (a, b) = (w[0], w[1]);
            b.net_proxy_halalas >= a.net_proxy_halalas + 50
                && a.ready_at_probe_ppm.low <= b.ready_at_probe_ppm.low
                && a.ready_at_probe_ppm.central <= b.ready_at_probe_ppm.central
                && a.ready_at_probe_ppm.high <= b.ready_at_probe_ppm.high
                && (!calibrated || a.ready_at_probe_ppm.high < b.ready_at_probe_ppm.low)
        })
}

/// No extrapolation. Central interpolation is a structural assumption.
/// For a non-anchor signal, the enclosing endpoints bound a monotone response
/// conservatively rather than pretending interpolated confidence intervals.
impl SupplyResponseModel {
    pub fn response_at(&self, net_proxy_halalas: u32) -> Option<Range> {
        if !valid_points(&self.points, self.calibrated) {
            return None;
        }
        if let Some(p) = self
            .points
            .iter()
            .find(|x| x.net_proxy_halalas == net_proxy_halalas)
        {
            return Some(p.ready_at_probe_ppm);
        }
        let (a, b) = self.points.windows(2).find_map(|w| {
            (w[0].net_proxy_halalas < net_proxy_halalas
                && net_proxy_halalas < w[1].net_proxy_halalas)
                .then_some((w[0], w[1]))
        })?;
        let step = u64::from(net_proxy_halalas - a.net_proxy_halalas);
        let width = u64::from(b.net_proxy_halalas - a.net_proxy_halalas);
        let delta = u64::from(b.ready_at_probe_ppm.central - a.ready_at_probe_ppm.central);
        Some(Range {
            low: a.ready_at_probe_ppm.low,
            central: a.ready_at_probe_ppm.central + ((step * delta + width / 2) / width) as u32,
            high: b.ready_at_probe_ppm.high,
        })
    }
}

pub fn estimate_supply_response(
    e: &SupplyResponseEvidence,
    mode: RuntimeMode,
    now: i64,
) -> Option<SupplyResponseModel> {
    if !e.cohort.valid()
        || !opaque_ref(&e.evidence_ref)
        || e.horizon_seconds != 300
        || !valid_window(e.observed_from_ms, e.observed_until_ms, 90 * DAY_MS)
        || e.observed_until_ms > now
        || now >= e.valid_until_ms
        || !valid_window(e.observed_until_ms, e.valid_until_ms, 30 * DAY_MS)
    {
        return None;
    }
    match &e.source {
        SupplyResponseSource::Synthetic { points }
            if mode == RuntimeMode::Sandbox && valid_points(points, false) =>
        {
            Some(SupplyResponseModel {
                calibrated: false,
                points: points.clone(),
            })
        }
        SupplyResponseSource::ControlledExperiment {
            experiment_ref,
            randomized_comparable_disjoint,
            isolated_offer_effect,
            arms,
        } if mode == RuntimeMode::Production => {
            if !opaque_ref(experiment_ref)
                || !*randomized_comparable_disjoint
                || !*isolated_offer_effect
                || !(3..=MAX_ARMS).contains(&arms.len())
            {
                return None;
            }
            let mut points = Vec::with_capacity(arms.len());
            for a in arms {
                if !(500..=10_000_000).contains(&a.exposed)
                    || a.ready_at_probe < 50
                    || a.ready_at_probe > a.exposed - 50
                {
                    return None;
                }
                let (l, h) = elasticity::wilson_interval(a.ready_at_probe, a.exposed);
                let point = ResponsePoint {
                    net_proxy_halalas: a.net_proxy_halalas,
                    ready_at_probe_ppm: Range {
                        low: (l * f64::from(PPM)).floor() as u32,
                        central: ((u64::from(a.ready_at_probe) * u64::from(PPM)
                            + u64::from(a.exposed) / 2)
                            / u64::from(a.exposed)) as u32,
                        high: (h * f64::from(PPM)).ceil() as u32,
                    },
                };
                points.push(point);
            }
            valid_points(&points, true).then_some(SupplyResponseModel {
                calibrated: true,
                points,
            })
        }
        _ => None,
    }
}
