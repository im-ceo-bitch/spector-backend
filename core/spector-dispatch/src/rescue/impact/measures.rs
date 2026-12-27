//! Aggregate only. No order, driver, session or payment identifiers in the output.
use super::{BTreeSet, Design, Enrollment, Role, RuntimeMode, Settlement, Study, TripState, Uuid};

#[derive(Default)]
pub(super) struct Facts {
    pub screened: bool,
    pub in_queue: bool,
    pub uncertain: bool,
    pub fare_blocked: bool,
    pub contended: bool,
    pub first_gain_s: Option<u32>,
    pub recommended_revisions: usize,
    pub matched: bool,
    pub kept_replacement: bool,
    pub state: Option<TripState>,
    pub rider_cancelled: bool,
    pub wait_ms: Option<i64>,
    pub boarding_ms: Option<i64>,
    pub statement: Option<Settlement>,
}

#[derive(Default)]
struct Durations(Vec<i64>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timing {
    pub samples: usize,
    pub total_ms: i128,
    pub p95_ms: i64,
}

impl Durations {
    fn finish(mut self) -> Option<Timing> {
        let n = self.0.len();
        if n == 0 {
            return None;
        }
        self.0.sort_unstable();
        Some(Timing {
            samples: n,
            total_ms: self.0.iter().map(|v| i128::from(*v)).sum(),
            p95_ms: self.0[(95 * n).div_ceil(100) - 1],
        })
    }
}

/// Available only with one final statement for every order, including losses.
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Money {
    pub before_cost_halalas: i128,
    pub rescue_cost_halalas: i128,
    pub net_halalas: i128,
    pub driver_net_halalas: i128,
    pub empty_m: i128,
}

/// Each count except recommended_revisions counts distinct orders. Reasons
/// can overlap as conditions change. Timing uses observed events only.
#[derive(Default, Debug, Clone, PartialEq, Eq)]
pub struct Metrics {
    pub enrolled: usize,
    pub blocks: usize,
    pub without_observation: usize,
    pub screened: usize,
    pub seen_in_queue: usize,
    pub uncertain: usize,
    pub fare_blocked: usize,
    pub contended: usize,
    pub recommended: usize,
    pub recommended_revisions: usize,
    /// Sum of the first projection per order. Never treated as observed time.
    pub first_projected_gain_s: u64,
    /// Time-bounded match to a logged offer followed by actual acceptance.
    /// Standard operations can independently make a matching choice.
    pub matched_acceptances: usize,
    /// A later driver may have finished the trip.
    pub completed_after_match: usize,
    /// The matched assignment remained in force until completion.
    pub completed_by_matched_driver: usize,
    pub completed: usize,
    pub cancelled: usize,
    pub rider_cancelled: usize,
    pub aborted: usize,
    pub missing_journal: usize,
    pub still_open: usize,
    pub statements: usize,
    pub first_arrival: Option<Timing>,
    pub ride_start: Option<Timing>,
    pub money: Option<Money>,
}

#[derive(Default)]
struct Accumulator {
    metrics: Metrics,
    blocks: BTreeSet<Uuid>,
    first: Durations,
    boarded: Durations,
    money: Money,
}

impl Accumulator {
    fn add(&mut self, e: &Enrollment, f: &Facts) {
        let x = &mut self.metrics;
        x.enrolled += 1;
        self.blocks.insert(e.block_id);
        x.without_observation += usize::from(!f.screened && !f.in_queue);
        x.screened += usize::from(f.screened);
        x.seen_in_queue += usize::from(f.in_queue);
        x.uncertain += usize::from(f.uncertain);
        x.fare_blocked += usize::from(f.fare_blocked);
        x.contended += usize::from(f.contended);
        x.recommended_revisions += f.recommended_revisions;
        if let Some(gain) = f.first_gain_s {
            x.recommended += 1;
            x.first_projected_gain_s += u64::from(gain);
        }
        x.matched_acceptances += usize::from(f.matched);
        match f.state {
            Some(TripState::Completed) => {
                x.completed += 1;
                x.completed_after_match += usize::from(f.matched);
                x.completed_by_matched_driver += usize::from(f.kept_replacement);
            }
            Some(TripState::Cancelled) => {
                x.cancelled += 1;
                x.rider_cancelled += usize::from(f.rider_cancelled);
            }
            Some(TripState::Aborted) => x.aborted += 1,
            None => x.missing_journal += 1,
            _ => x.still_open += 1,
        }
        if let Some(ms) = f.wait_ms {
            self.first.0.push(ms);
        }
        if let Some(ms) = f.boarding_ms {
            self.boarded.0.push(ms);
        }
        if let Some(s) = f.statement {
            x.statements += 1;
            self.money.before_cost_halalas += i128::from(s.margin_before_cost_halalas);
            self.money.rescue_cost_halalas += i128::from(s.rescue_cost_halalas);
            self.money.driver_net_halalas += i128::from(s.driver_net_halalas);
            self.money.empty_m += i128::from(s.empty_m);
        }
    }

    fn finish(mut self) -> Metrics {
        let x = &mut self.metrics;
        x.blocks = self.blocks.len();
        x.first_arrival = self.first.finish();
        x.ride_start = self.boarded.finish();
        if x.enrolled > 0 && x.statements == x.enrolled {
            self.money.net_halalas =
                self.money.before_cost_halalas - self.money.rescue_cost_halalas;
            x.money = Some(self.money);
        }
        self.metrics
    }
}

#[derive(Default)]
pub(super) struct Group {
    all: Accumulator,
    accepted: Accumulator,
    waiting: Accumulator,
}

impl Group {
    pub(super) fn add(&mut self, e: &Enrollment, f: &Facts) {
        self.all.add(e, f);
        match e.role {
            Role::Accepted => self.accepted.add(e, f),
            Role::Waiting => self.waiting.add(e, f),
        }
    }
    fn finish(self) -> ArmReport {
        ArmReport {
            all: self.all.finish(),
            accepted: self.accepted.finish(),
            waiting: self.waiting.finish(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArmReport {
    pub all: Metrics,
    /// The two strata are frozen at entry, even if a waiting rider is later reviewed.
    pub accepted: Metrics,
    pub waiting: Metrics,
}

/// Exact difference of two means. Conversion is only for presentation.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Delta {
    pub numerator: i128,
    pub denominator: u64,
}
impl Delta {
    pub fn as_f64(self) -> f64 {
        self.numerator as f64 / self.denominator as f64
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Withheld {
    ObservationOnly,
    FollowUpInProgress,
    MissingArm,
    SmallGroup,
    InsufficientBlocks,
    MissingJournal,
    UnresolvedAtCutoff,
    NoAssistedRecommendations,
    NoControlObservations,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comparison {
    /// Coverage difference exposes asymmetric decision logging.
    pub observed_share_delta_bp: Delta,
    pub completion_delta_bp: Delta,
    pub cancellation_delta_bp: Delta,
    pub rider_cancellation_delta_bp: Delta,
    pub aborted_trip_delta_bp: Delta,
    pub net_per_order_halalas: Option<Delta>,
    pub cost_per_order_halalas: Option<Delta>,
    pub driver_net_per_order_halalas: Option<Delta>,
    pub empty_m_per_order: Option<Delta>,
}

fn compare(a: &Metrics, b: &Metrics, minimum: usize) -> Result<Comparison, Withheld> {
    for (test, reason) in [
        (a.enrolled == 0 || b.enrolled == 0, Withheld::MissingArm),
        (a.enrolled.min(b.enrolled) < minimum, Withheld::SmallGroup),
        (a.blocks.min(b.blocks) < 2, Withheld::InsufficientBlocks),
        (
            a.missing_journal + b.missing_journal > 0,
            Withheld::MissingJournal,
        ),
        (
            a.still_open + b.still_open > 0,
            Withheld::UnresolvedAtCutoff,
        ),
    ] {
        if test {
            return Err(reason);
        }
    }
    // MAX_ORDERS bounds each count by 50,000. Even a sum of u64::MAX
    // statements multiplied by the opposite count remains within i128.
    let delta = |x: i128, y: i128| Delta {
        numerator: y * a.enrolled as i128 - x * b.enrolled as i128,
        denominator: a.enrolled as u64 * b.enrolled as u64,
    };
    let rate = |x: usize, y: usize| delta(x as i128 * 10_000, y as i128 * 10_000);
    let cash = |field: fn(&Money) -> i128| {
        a.money
            .as_ref()
            .zip(b.money.as_ref())
            .map(|(x, y)| delta(field(x), field(y)))
    };
    Ok(Comparison {
        observed_share_delta_bp: rate(
            a.enrolled - a.without_observation,
            b.enrolled - b.without_observation,
        ),
        completion_delta_bp: rate(a.completed, b.completed),
        cancellation_delta_bp: rate(a.cancelled, b.cancelled),
        rider_cancellation_delta_bp: rate(a.rider_cancelled, b.rider_cancelled),
        aborted_trip_delta_bp: rate(a.aborted, b.aborted),
        net_per_order_halalas: cash(|m| m.net_halalas),
        cost_per_order_halalas: cash(|m| m.rescue_cost_halalas),
        driver_net_per_order_halalas: cash(|m| m.driver_net_halalas),
        empty_m_per_order: cash(|m| m.empty_m),
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub policy: &'static str,
    pub mode: RuntimeMode,
    pub design: Design,
    pub as_of_ms: i64,
    pub standard: ArmReport,
    pub assisted: ArmReport,
    /// Assisted minus standard, across all enrolled orders regardless of uptake.
    pub comparison: Result<Comparison, Withheld>,
    /// Nonzero values flag a difference in the composition of the arms.
    /// Interpret pooled results alongside both pre-enrolment strata.
    pub accepted_share_delta_bp: Option<Delta>,
    pub accepted_comparison: Result<Comparison, Withheld>,
    /// Guardrail for the ordinary queue. Absence of evidence is not clearance.
    pub waiting_comparison: Result<Comparison, Withheld>,
}

impl Report {
    pub(super) fn build(s: &Study, standard: Group, assisted: Group, now: i64) -> Self {
        let standard = standard.finish();
        let assisted = assisted.finish();
        let comparison = if s.design == Design::Shadow {
            Err(Withheld::ObservationOnly)
        } else if now < s.closes_at_ms + s.follow_up_ms {
            Err(Withheld::FollowUpInProgress)
        } else {
            compare(&standard.all, &assisted.all, s.min_per_arm).and_then(|c| {
                if standard.all.enrolled == standard.all.without_observation {
                    Err(Withheld::NoControlObservations)
                } else if assisted.all.recommended == 0 {
                    Err(Withheld::NoAssistedRecommendations)
                } else {
                    Ok(c)
                }
            })
        };
        let accepted_share_delta_bp = comparison.as_ref().ok().map(|_| Delta {
            numerator: 10_000
                * (assisted.accepted.enrolled as i128 * standard.all.enrolled as i128
                    - standard.accepted.enrolled as i128 * assisted.all.enrolled as i128),
            denominator: assisted.all.enrolled as u64 * standard.all.enrolled as u64,
        });
        let accepted_comparison = match &comparison {
            Ok(_) => compare(&standard.accepted, &assisted.accepted, s.min_per_arm),
            Err(why) => Err(*why),
        };
        let waiting_comparison = match &comparison {
            Ok(_) => compare(&standard.waiting, &assisted.waiting, s.min_per_arm),
            Err(why) => Err(*why),
        };
        Self {
            policy: super::IMPACT_POLICY,
            mode: s.scope.mode,
            design: s.design,
            as_of_ms: now,
            standard,
            assisted,
            comparison,
            accepted_share_delta_bp,
            accepted_comparison,
            waiting_comparison,
        }
    }
}
