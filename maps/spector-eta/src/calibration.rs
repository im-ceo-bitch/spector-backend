//! MAPS-09 regional, internal ETA evidence. The operator supplies trusted,
//! authorized trip records and representative samples. No GPS upload endpoint,
//! quote changes, fare changes or automatic promotion of a predictor.
use crate::{
    matching::{MatchingGrant, MatchingSession},
    EtaEngine, EtaError, RouteEtaRequest,
};
use serde::Serialize;
use spector_telemetry::{Disposition, Record, TenantId};
use spector_traffic::{Snapshot, MAX_INPUT, WINDOW_MS};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

mod study;
pub use study::{evaluate, Gate, Metrics, Report, Sample, Scores};

/// The caller binds origin to an audited dataset. Never infer consent or
/// real-world provenance from an ID, simulated trace or client-provided flag.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Field,
    Synthetic,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Scope {
    tenant: TenantId,
    graph: String,
    region: String,
    profile: String,
    origin: Origin,
}

pub struct Trace<'a> {
    pub grant: MatchingGrant,
    pub scope: &'a Scope,
    pub records: &'a [Record],
}

/// A generation is opaque to prevent use outside its study. No raw fixes,
/// per-vehicle speeds or session identifiers are retained.
pub struct Window {
    scope: Scope,
    snapshot: Snapshot,
    expires: i64,
}

#[derive(Debug, Serialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Basis {
    NoProbes,
    InsufficientSupport,
    Future,
    Stale,
    Sparse,
    FrozenCurrent,
}
impl Basis {
    pub fn label(self) -> &'static str {
        match self {
            Self::NoProbes => "no_verified_probes",
            Self::InsufficientSupport => "insufficient_support",
            Self::Future => "future_generation",
            Self::Stale => "stale_generation",
            Self::Sparse => "sparse_route",
            Self::FrozenCurrent => "frozen_current",
        }
    }
}

/// Result on the same route for both predictors. Keep this immutable until
/// independent arrival confirmation. It is not a dispatch promise.
pub struct Forecast {
    scope: Scope,
    at: i64,
    local_day: i32,
    local_hour: u8,
    basis: Basis,
    coverage: f64,
    generation_age_ms: Option<i64>,
    baseline: u64,
    frozen: u64,
}
impl Forecast {
    pub fn basis(&self) -> Basis {
        self.basis
    }
    pub fn static_seconds(&self) -> u64 {
        self.baseline
    }
    pub fn preview_seconds(&self) -> u64 {
        self.frozen
    }
    pub fn coverage(&self) -> f64 {
        self.coverage
    }
    pub fn generation_age_ms(&self) -> Option<i64> {
        self.generation_age_ms
    }
    pub fn synthetic(&self) -> bool {
        self.scope.origin == Origin::Synthetic
    }
}

impl Window {
    /// Advance an in-memory study at a trusted UTC instant. Reject a replay,
    /// rollback or future generation without replacing the previous one. A
    /// genuinely newer empty window supersedes all earlier observations.
    pub fn advance(&mut self, next: Self, at: i64) -> Result<(), EtaError> {
        let end = next.snapshot.meta().as_of_ms;
        if next.scope != self.scope
            || end <= self.snapshot.meta().as_of_ms
            || end > at
            || at >= next.expires
        {
            return Err(EtaError::Invalid(
                "foreign, expired or non-monotonic generation",
            ));
        }
        *self = next;
        Ok(())
    }
}

impl EtaEngine {
    pub fn calibration_scope(&self, tenant: TenantId, origin: Origin) -> Result<Scope, EtaError> {
        let graph = self.graph.graph();
        if tenant.as_uuid().is_nil() || graph.region().policy().is_none() {
            return Err(EtaError::Invalid("regional calibration scope"));
        }
        Ok(Scope {
            tenant,
            graph: self.graph_sha().to_owned(),
            region: graph.artifact().source.region.clone(),
            profile: graph.artifact().profile.clone(),
            origin,
        })
    }
    fn check_scope(&self, scope: &Scope) -> Result<(), EtaError> {
        if &self.calibration_scope(scope.tenant, scope.origin)? != scope {
            return Err(EtaError::Invalid("ETA study scope changed"));
        }
        Ok(())
    }

    /// One complete, time-ordered trace per authorized vehicle in the five
    /// minute window. Compare two methods: retain same-edge movement only
    /// where both sequential matches confirm that same directed edge.
    pub fn matched_window(
        &self,
        scope: &Scope,
        at: i64,
        traces: &[Trace<'_>],
    ) -> Result<Window, EtaError> {
        self.check_scope(scope)?;
        if traces.len() > MAX_INPUT || at <= WINDOW_MS {
            return Err(EtaError::Invalid("invalid ETA window"));
        }
        let mut vehicles = BTreeSet::new();
        let mut sessions = BTreeSet::new();
        let mut matches = BTreeMap::new();
        let mut records = Vec::new();
        let mut expires = i64::MAX;
        for trace in traces {
            let g = trace.grant;
            if trace.scope != scope
                || g.tenant != scope.tenant
                || g.starts_at_ms > at
                || g.expires_at_ms <= at
                || !vehicles.insert(g.vehicle_id)
                || !sessions.insert(g.session_id)
                || trace.records.is_empty()
                || trace.records.len() > MAX_INPUT - records.len()
            {
                return Err(EtaError::Invalid("unauthorized or duplicate ETA trace"));
            }
            expires = expires.min(g.expires_at_ms);
            let mut session = MatchingSession::begin(&self.router, g, g.starts_at_ms)
                .map_err(|_| EtaError::Invalid("invalid ETA grant"))?;
            let mut last = (0, 0);
            for record in trace.records {
                let f = &record.fix;
                if record.vehicle_id != g.vehicle_id
                    || f.recorded_at_ms <= last.0
                    || record.received_at_ms < last.1
                    || !(at - WINDOW_MS..at).contains(&f.recorded_at_ms)
                    || f.recorded_at_ms < g.starts_at_ms
                    || !(f.recorded_at_ms..=at).contains(&record.received_at_ms)
                    || matches.contains_key(&f.sample_id)
                {
                    return Err(EtaError::Invalid(
                        "trace identity, ordering or time mismatch",
                    ));
                }
                last = (f.recorded_at_ms, record.received_at_ms);
                let edge = if record.disposition == Disposition::Published
                    && record.received_at_ms - f.recorded_at_ms <= 8_000
                {
                    let m = session
                        .accept(&self.router, Some(g), record, record.received_at_ms)
                        .map_err(|_| EtaError::Invalid("unauthorized ETA sample"))?;
                    m.point.filter(|_| m.confidence >= 0.75).map(|p| p.edge_id)
                } else {
                    session = MatchingSession::begin(&self.router, g, record.received_at_ms)
                        .map_err(|_| EtaError::Invalid("ETA session reset"))?;
                    None
                };
                matches.insert(f.sample_id, edge);
                records.push(record.clone());
            }
        }
        let snapshot = self
            .graph
            .build_supported(scope.tenant, at, records, |a, b, id| {
                matches[&a.fix.sample_id] == Some(id) && matches[&b.fix.sample_id] == Some(id)
            })
            .map_err(|_| EtaError::Invalid("invalid ETA window records"))?;
        Ok(Window {
            scope: scope.clone(),
            expires: expires.min(snapshot.meta().expires_at_ms),
            snapshot,
        })
    }

    /// A fresh window may influence the candidate only if it covers at
    /// least half of the reference road distance. No extrapolation to other
    /// edges. The threshold is a pilot safeguard, not evidence of accuracy.
    pub fn forecast(
        &self,
        scope: &Scope,
        req: RouteEtaRequest,
        window: Option<&Window>,
        at: i64,
    ) -> Result<Forecast, EtaError> {
        self.check_scope(scope)?;
        let (local_day, local_hour) = self
            .graph
            .graph()
            .region()
            .local_day_and_hour(at)
            .ok_or(EtaError::Invalid("invalid or unsupported ETA time"))?;
        if window.is_some_and(|w| &w.scope != scope || w.snapshot.tenant() != scope.tenant) {
            return Err(EtaError::Invalid("foreign ETA generation"));
        }
        let leg = self.route(req, None, at)?.leg;
        if leg.route.distance_m <= 0.0 || leg.baseline_driving_seconds == 0 {
            return Err(EtaError::NoRoute);
        }
        let mut result = Forecast {
            scope: scope.clone(),
            at,
            local_day,
            local_hour,
            basis: Basis::NoProbes,
            coverage: 0.,
            generation_age_ms: None,
            baseline: leg.baseline_driving_seconds,
            frozen: leg.baseline_driving_seconds,
        };
        if let Some(w) = window {
            let meta = w.snapshot.meta();
            result.basis = if at < meta.as_of_ms {
                Basis::Future
            } else if at >= w.expires {
                Basis::Stale
            } else if meta.input_records == 0 {
                Basis::NoProbes
            } else if w.snapshot.observations().is_empty() {
                Basis::InsufficientSupport
            } else {
                let mut observed = 0.;
                let mut total = 0.;
                for s in &leg.route.segments {
                    if let Some(o) = w.snapshot.observations().get(&s.edge_id) {
                        observed += s.distance_m;
                        total += s.distance_m * 3.6 / o.speed_kmh.min(s.baseline_speed_kmh);
                    } else {
                        total += s.baseline_duration_s
                    }
                }
                result.coverage = (observed / leg.route.distance_m).clamp(0., 1.);
                if result.coverage >= 0.50 {
                    result.frozen = crate::seconds(total)?;
                    result.generation_age_ms = Some(at - meta.as_of_ms);
                    Basis::FrozenCurrent
                } else {
                    Basis::Sparse
                }
            };
        }
        Ok(result)
    }
}
