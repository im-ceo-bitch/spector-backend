//! Offline departure ETA evaluation. The operator chooses the split and
//! outcome source before evaluation. Each forecast is fixed at departure.
//! Training uses local time, vehicle-balanced medians and no holdout inputs.
use super::*;
use spector_traffic::MIN_VEHICLES;

pub struct Sample {
    pub forecast: Forecast,
    /// Opaque, study-scoped keys. A route family groups repeated commutes.
    pub trip: Uuid,
    pub vehicle: Uuid,
    pub route_family: Uuid,
    pub actual_arrival_ms: i64,
    /// When the independent arrival confirmation became available.
    pub confirmed_ms: i64,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Gate {
    NoOutcomes,
    Synthetic,
    InsufficientEvidence,
    NoGain,
    ReviewRequired,
}

#[derive(Debug, Serialize)]
pub struct Metrics {
    pub mae_s: f64,
    pub bias_s: f64,
    pub p95_absolute_s: f64,
    pub median_relative_error: f64,
}
#[derive(Debug, Serialize)]
pub struct Scores {
    pub trips: usize,
    pub vehicles: usize,
    pub days: usize,
    pub route_families: usize,
    pub mean_route_coverage: f64,
    pub mean_used_generation_age_ms: Option<f64>,
    pub history_supported: usize,
    pub frozen_supported: usize,
    pub static_baseline: Metrics,
    /// Unavailable windows fall back to static and still count in the score.
    pub frozen_current: Metrics,
    pub local_time_prior: Metrics,
    /// Observed holdout fraction within the training 10th–90th percentile
    /// envelope. No distributional confidence or probability is implied.
    pub empirical_interval_coverage: Option<f64>,
}
#[derive(Debug, Serialize)]
pub struct Report {
    pub policy: &'static str,
    pub graph_sha256: String,
    pub region: String,
    pub profile: String,
    pub synthetic: bool,
    pub training: usize,
    pub holdout: usize,
    pub supported_buckets: usize,
    pub short: Option<Scores>,
    pub ten_to_forty_five_minutes: Option<Scores>,
    pub long: Option<Scores>,
    pub gate: Gate,
}

fn rank(v: &mut [f64], p: usize) -> f64 {
    let i = (p * v.len()).div_ceil(100) - 1;
    *v.select_nth_unstable_by(i, f64::total_cmp).1
}
#[derive(Default)]
struct Errors {
    absolute: Vec<f64>,
    relative: Vec<f64>,
    sum: f64,
    signed: f64,
}
impl Errors {
    fn add(&mut self, predicted: f64, actual: f64) {
        let d = predicted - actual;
        self.sum += d.abs();
        self.signed += d;
        self.absolute.push(d.abs());
        self.relative.push(d.abs() / actual);
    }
    fn finish(mut self) -> Metrics {
        let n = self.absolute.len() as f64;
        Metrics {
            mae_s: self.sum / n,
            bias_s: self.signed / n,
            p95_absolute_s: rank(&mut self.absolute, 95),
            median_relative_error: rank(&mut self.relative, 50),
        }
    }
}
#[derive(Default)]
struct ScoresBuilder {
    clusters: Clusters,
    coverage: f64,
    age: i64,
    frozen: Errors,
    baseline: Errors,
    prior: Errors,
    supported: usize,
    windows: usize,
    within: usize,
}
impl ScoresBuilder {
    fn finish(self) -> Option<Scores> {
        if self.clusters.vehicles.len() < MIN_VEHICLES {
            return None;
        }
        let trips = self.frozen.absolute.len();
        Some(Scores {
            trips,
            vehicles: self.clusters.vehicles.len(),
            history_supported: self.supported,
            days: self.clusters.days.len(),
            route_families: self.clusters.routes.len(),
            mean_route_coverage: self.coverage / trips as f64,
            mean_used_generation_age_ms: (self.windows > 0)
                .then(|| self.age as f64 / self.windows as f64),
            frozen_supported: self.windows,
            static_baseline: self.baseline.finish(),
            frozen_current: self.frozen.finish(),
            local_time_prior: self.prior.finish(),
            empirical_interval_coverage: (self.supported > 0)
                .then(|| self.within as f64 / self.supported as f64),
        })
    }
}
fn duration_bin(seconds: f64) -> usize {
    if seconds < 600. {
        0
    } else if seconds <= 2700. {
        1
    } else {
        2
    }
}

#[derive(Default)]
struct Group {
    per_vehicle: BTreeMap<Uuid, Vec<f64>>,
    days: BTreeSet<i32>,
}
impl Group {
    fn prior(self) -> Option<(f64, f64, f64)> {
        if self.per_vehicle.len() < MIN_VEHICLES || self.days.len() < 3 {
            return None;
        }
        let mut ratios = self
            .per_vehicle
            .into_values()
            .map(|mut v| rank(&mut v, 50))
            .collect::<Vec<_>>();
        Some((
            rank(&mut ratios, 10),
            rank(&mut ratios, 50),
            rank(&mut ratios, 90),
        ))
    }
}
#[derive(Default)]
struct Clusters {
    days: BTreeSet<i32>,
    vehicles: BTreeSet<Uuid>,
    routes: BTreeSet<Uuid>,
}
impl Clusters {
    fn insert(&mut self, s: &Sample) {
        self.days.insert(s.forecast.local_day);
        self.vehicles.insert(s.vehicle);
        self.routes.insert(s.route_family);
    }
}

/// Strict retrospective comparison. One point per completed trip. The caller
/// must supply all authorized outcomes for the preselected evaluation cohort.
/// No synthetic run can authorize rollout. No predictor is returned or installed.
pub fn evaluate(
    scope: &Scope,
    training: &[Sample],
    holdout: &[Sample],
    cutoff_ms: i64,
    as_of_ms: i64,
) -> Result<Report, EtaError> {
    if cutoff_ms <= 0
        || as_of_ms <= cutoff_ms
        || training.len().saturating_add(holdout.len()) > 100_000
    {
        return Err(EtaError::Invalid("invalid calibration schedule or budget"));
    }
    let mut seen = BTreeSet::new();
    let mut groups = BTreeMap::new();
    let mut train = Clusters::default();
    let mut scores: [ScoresBuilder; 3] = Default::default();
    let validate = |s: &Sample| {
        let f = &s.forecast;
        if f.scope != *scope
            || s.trip.is_nil()
            || s.vehicle.is_nil()
            || s.route_family.is_nil()
            || s.actual_arrival_ms <= f.at
            || s.confirmed_ms < s.actual_arrival_ms
            || s.confirmed_ms > as_of_ms
        {
            return Err(EtaError::Invalid("foreign or unconfirmed trip"));
        }
        let actual = (s.actual_arrival_ms - f.at) as f64 / 1000.;
        let key = (f.local_hour / 4, duration_bin(f.baseline as f64));
        Ok((actual, key))
    };
    for s in training {
        let (actual, key) = validate(s)?;
        if s.confirmed_ms >= cutoff_ms || !seen.insert(s.trip) {
            return Err(EtaError::Invalid("training leakage"));
        }
        train.insert(s);
        let group: &mut Group = groups.entry(key).or_default();
        group.days.insert(s.forecast.local_day);
        group
            .per_vehicle
            .entry(s.vehicle)
            .or_default()
            .push(actual / s.forecast.baseline as f64);
    }
    let priors = groups
        .into_iter()
        .filter_map(|(k, v)| Some((k, v.prior()?)))
        .collect::<BTreeMap<_, _>>();
    for s in holdout {
        let (actual, key) = validate(s)?;
        let f = &s.forecast;
        if f.at < cutoff_ms
            || !seen.insert(s.trip)
            || train.days.contains(&f.local_day)
            || train.vehicles.contains(&s.vehicle)
            || train.routes.contains(&s.route_family)
        {
            return Err(EtaError::Invalid("overlapping ETA holdout"));
        }
        let stat = f.baseline as f64;
        let score = &mut scores[duration_bin(actual)];
        score.clusters.insert(s);
        score.coverage += f.coverage;
        score.age += f.generation_age_ms.unwrap_or_default();
        score.windows += usize::from(f.basis == Basis::FrozenCurrent);
        score.baseline.add(stat, actual);
        score.frozen.add(f.frozen as f64, actual);
        let estimate = if let Some(&(lo, med, hi)) = priors.get(&key) {
            score.supported += 1;
            score.within += usize::from((stat * lo..=stat * hi).contains(&actual));
            med * stat
        } else {
            stat
        };
        score.prior.add(estimate, actual);
    }
    let [short, medium, long] = scores.map(ScoresBuilder::finish);
    let gate = if scope.origin == Origin::Synthetic {
        Gate::Synthetic
    } else if holdout.is_empty() {
        Gate::NoOutcomes
    } else if let Some(m) = medium.as_ref() {
        if m.trips < 200
            || m.vehicles < 10
            || m.history_supported * 10 < m.trips * 9
            || m.frozen_supported * 10 < m.trips * 9
            || m.days < 7
            || m.route_families < 20
        {
            Gate::InsufficientEvidence
        } else if m.local_time_prior.mae_s > 240.
            || m.local_time_prior.median_relative_error > 0.15
            || m.local_time_prior.mae_s >= m.static_baseline.mae_s
            || m.frozen_current.mae_s <= 0.
            || m.local_time_prior.mae_s > 0.9 * m.frozen_current.mae_s
        {
            Gate::NoGain
        } else {
            Gate::ReviewRequired
        }
    } else {
        Gate::InsufficientEvidence
    };
    Ok(Report {
        policy: "regional-departure-holdout-v1",
        region: scope.region.clone(),
        graph_sha256: scope.graph.clone(),
        profile: scope.profile.clone(),
        synthetic: scope.origin == Origin::Synthetic,
        training: training.len(),
        holdout: holdout.len(),
        supported_buckets: priors.len(),
        short,
        ten_to_forty_five_minutes: medium,
        long,
        gate,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: i64 = 86_400_000;
    const START: i64 = 1_798_480_800_000;

    fn synthetic() -> Scope {
        Scope {
            tenant: TenantId::new(Uuid::new_v4()).unwrap(),
            region: "synthetic".into(),
            profile: "fixture".into(),
            graph: "synthetic".into(),
            origin: Origin::Synthetic,
        }
    }
    fn sample(scope: &Scope, day: i32) -> Sample {
        let at = START + i64::from(day) * DAY;
        Sample {
            forecast: Forecast {
                scope: scope.clone(),
                at,
                local_day: day,
                local_hour: 20,
                basis: Basis::FrozenCurrent,
                coverage: 0.75,
                baseline: 600,
                frozen: 660,
                generation_age_ms: Some(15_000),
            },
            trip: Uuid::new_v4(),
            vehicle: Uuid::new_v4(),
            route_family: Uuid::new_v4(),
            actual_arrival_ms: at + 900_000,
            confirmed_ms: at + 900_001,
        }
    }

    #[test]
    fn vehicle_balanced_training_and_inclusive_scoring() {
        let scope = synthetic();
        let mut train: Vec<_> = (0..3).map(|i| sample(&scope, i)).collect();
        // Repeated long trips from one vehicle must not dominate the prior.
        for _ in 0..8 {
            let mut outlier = sample(&scope, 0);
            outlier.vehicle = train[0].vehicle;
            outlier.actual_arrival_ms += 1_000_000;
            outlier.confirmed_ms += 1_000_000;
            train.push(outlier);
        }
        let mut test: Vec<_> = (3..6).map(|i| sample(&scope, i)).collect();
        let run = |t: &[Sample], h: &[Sample]| {
            evaluate(&scope, t, h, START + 3 * DAY, START + 7 * DAY).unwrap()
        };
        let result = run(&train, &test);
        assert_eq!(result.gate, Gate::Synthetic);
        assert_eq!(result.supported_buckets, 1);
        let m = result.ten_to_forty_five_minutes.unwrap();
        assert_eq!(m.static_baseline.mae_s, 300.);
        assert_eq!(m.frozen_current.mae_s, 240.);
        assert_eq!(m.local_time_prior.mae_s, 0.);
        assert_eq!(m.empirical_interval_coverage, Some(1.));
        assert_eq!(m.mean_route_coverage, 0.75);
        assert_eq!(m.mean_used_generation_age_ms, Some(15_000.));
        assert!(run(&train, &test[..2]).ten_to_forty_five_minutes.is_none());
        let small = run(&train[..2], &test).ten_to_forty_five_minutes.unwrap();
        assert_eq!(small.history_supported, 0);
        assert_eq!(small.empirical_interval_coverage, None);
        assert_eq!(small.local_time_prior.mae_s, 300.);
        // Missing coverage and a new local bin both use static. The holdout
        // denominator must still include this trip.
        test[0].forecast.local_hour = 6;
        test[0].forecast.frozen = 600;
        test[0].forecast.basis = Basis::NoProbes;
        test[0].forecast.coverage = 0.;
        test[0].forecast.generation_age_ms = None;
        let m = run(&train, &test).ten_to_forty_five_minutes.unwrap();
        assert_eq!(
            (m.trips, m.history_supported, m.frozen_supported),
            (3, 2, 2)
        );
        assert_eq!(m.frozen_current.mae_s, 260.);
        assert_eq!(m.local_time_prior.mae_s, 100.);
        assert_eq!(m.local_time_prior.p95_absolute_s, 300.);
        assert_eq!(m.local_time_prior.bias_s, -100.);
    }

    #[test]
    fn identities_scope_and_time_must_be_disjoint() {
        let scope = synthetic();
        let train = sample(&scope, 0);
        let rejects = |s: Sample| {
            assert!(evaluate(
                &scope,
                std::slice::from_ref(&train),
                &[s],
                START + DAY,
                START + 3 * DAY
            )
            .is_err())
        };
        let next = || sample(&scope, 1);
        rejects(Sample {
            trip: train.trip,
            ..next()
        });
        rejects(Sample {
            vehicle: train.vehicle,
            ..next()
        });
        rejects(Sample {
            route_family: train.route_family,
            ..next()
        });
        rejects(Sample {
            confirmed_ms: START + 4 * DAY,
            ..next()
        });
        rejects(Sample {
            confirmed_ms: START + DAY,
            ..next()
        });
        rejects(Sample {
            trip: Uuid::nil(),
            ..next()
        });
        rejects(sample(&scope, 0));
        rejects(sample(&synthetic(), 1));
        let mut same_day = next();
        same_day.forecast.local_day = train.forecast.local_day;
        rejects(same_day);
        assert!(evaluate(&scope, &[next()], &[], START + DAY, START + 3 * DAY).is_err());
        let mut empty = scope;
        empty.origin = Origin::Field;
        assert_eq!(
            evaluate(&empty, &[], &[], START, START + DAY).unwrap().gate,
            Gate::NoOutcomes
        );
    }
}
