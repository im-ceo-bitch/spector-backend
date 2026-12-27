//! One server-owned session per active assignment, route revision and leg.
//! Current road conditions, no invented GPS positions, dwell or arrival events.
//! The caller authenticates the owner, validates both selected stops, supplies
//! immutable observations, serializes updates and rechecks ownership at publish.
use super::*;
use spector_routing::fleet::{MAX_DRIVER_OFFSET_M, MAX_HISTORY, MAX_REVERSALS};
use spector_telemetry::Record;
use spector_traffic::TTL_MS;

mod filter;
pub use crate::accuracy::Leg;
pub use filter::Decision;

pub const SCHEMA: u32 = 3;
pub const POLICY: &str = "directed-live-eta-v3";
/// Also cap by the caller's operational timeouts. Never renew a cached result.
pub const REFRESH_MS: i64 = 5_000;

/// Current conditions only. Retain observed excess seconds per metre during
/// the first half of the generation lifetime, then decay linearly to zero.
/// The same speed participates in both path selection and travel time.
fn delay_weight(remaining_ms: i64) -> f64 {
    (remaining_ms as f64 / (TTL_MS / 2) as f64).clamp(0., 1.)
}

pub(super) fn effective_speed(observed: f64, baseline: f64, remaining_ms: i64) -> f64 {
    let w = delay_weight(remaining_ms);
    if w >= 1. || observed >= baseline {
        return observed.min(baseline);
    }
    (1. / (w / observed + (1. - w) / baseline)).clamp(observed, baseline)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scope {
    pub tenant_id: Uuid,
    pub trip_id: Uuid,
    pub assignment_id: Uuid,
    pub vehicle_id: Uuid,
    pub trip_revision: i64,
    /// Server-issued. Rotate on any selected stop, plan or access policy change.
    pub route_revision: u64,
    /// Earliest measurement permitted for this assignment and leg.
    pub started_at_ms: i64,
    pub leg: Leg,
}

impl Scope {
    pub(crate) fn validate(self) -> Result<(), LiveError> {
        if [
            self.tenant_id,
            self.trip_id,
            self.assignment_id,
            self.vehicle_id,
        ]
        .iter()
        .any(Uuid::is_nil)
            || self.trip_revision <= 0
            || self.route_revision == 0
            || self.started_at_ms <= 0
        {
            return Err(LiveError::Scope);
        }
        Ok(())
    }
}

/// A single authorized read. Never take matches or graph permissions from a phone.
pub struct Update<'a> {
    pub scope: Scope,
    pub now_ms: i64,
    pub location: &'a Location,
    pub driver: MatchedDriver<'a>,
    /// Full authorized immutable generation. None means known absence, not I/O failure.
    pub generation: Option<SnapshotSlice>,
}

#[derive(Debug, Error)]
pub enum LiveError {
    #[error("wrong assignment, leg or revision")]
    Scope,
    #[error("late or conflicting measurement, clock or traffic generation")]
    OutOfOrder,
    #[error("invalid or unusable vehicle observation: {0:?}")]
    Observation(fleet::Status),
    #[error("route rejected by operator")]
    Rejected,
    #[error(transparent)]
    Routing(#[from] RouteEtaError),
}

impl From<EtaError> for LiveError {
    fn from(value: EtaError) -> Self {
        Self::Routing(value.into())
    }
}

/// Quality at evaluation time. Uses age and reported GPS error only.
/// Neither category certifies a match or measures forecast accuracy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FixQuality {
    RecentPrecise,
    Limited,
}

/// Internal audit and route result. No automatic serialization of identifiers,
/// location, geometry or the unfiltered prediction into passenger responses.
#[derive(Debug)]
pub struct Estimate {
    pub scope: Scope,
    pub sample_id: Uuid,
    pub recorded_at_ms: i64,
    pub received_at_ms: i64,
    pub accuracy_m: f64,
    pub fix_quality: FixQuality,
    pub context: EstimateContext,
    /// Weight on observed excess travel time. Not a confidence probability.
    pub delay_weight: f64,
    /// Current distance and road duration, anchored to the fix, not the poll.
    pub raw: LegEstimate,
    pub decision: Decision,
    pub passenger_arrival_at_ms: Option<i64>,
    /// Exclusive boundary from measurement, traffic and any filter dependencies.
    pub valid_until_ms: i64,
    /// Exclusive cache deadline. Re-evaluate instead of extending a cached view.
    pub refresh_at_ms: i64,
}

impl Estimate {
    /// Call after async work, together with a check of the latest graph,
    /// traffic generation, publication authority and current session revision.
    pub fn passenger_at(&self, scope: Scope, sample_id: Uuid, now_ms: i64) -> Option<i64> {
        self.passenger_arrival_at_ms.filter(|&at| {
            scope == self.scope
                && sample_id == self.sample_id
                && (self.context.evaluated_at_ms..self.refresh_at_ms).contains(&now_ms)
                && now_ms < at
        })
    }
}

/// Retain only the last immutable observation and bounded filter state.
/// Do not share this state between trips or carry it into a replacement session.
pub struct Session {
    scope: Scope,
    request: RouteEtaRequest,
    pickup: DirectedPoint,
    dropoff: DirectedPoint,
    priority: spector_routing::model::JourneyPriority,
    reversals: Vec<(u32, u32)>,
    last_fix: Option<Seen>,
    evaluated_at_ms: i64,
    traffic_watermark: i64,
    filter: filter::Filter,
}

struct Seen {
    record: Record,
    point: DirectedPoint,
    preceding_edges: Vec<u32>,
}

impl EtaEngine {
    /// Pin the same directed stops and journey policy used for the assignment.
    pub fn live_session(
        &self,
        scope: Scope,
        request: RouteEtaRequest,
        stops: DirectedStops<'_>,
    ) -> Result<Session, LiveError> {
        scope.validate()?;
        self.validate_route(&request)?;
        self.validate_sha(stops.graph_sha256)?;
        if stops.permitted_reversals.len() > MAX_REVERSALS {
            return Err(EtaError::Invalid("too many permitted reversals").into());
        }
        Ok(Session {
            scope,
            request,
            pickup: stops.pickup,
            dropoff: stops.dropoff,
            priority: stops.priority,
            reversals: stops.permitted_reversals.to_vec(),
            last_fix: None,
            evaluated_at_ms: 0,
            traffic_watermark: 0,
            filter: Default::default(),
        })
    }
}

impl Session {
    /// Guard sees the actual projected road path and, before boarding, its
    /// legal continuation. On failure publish no ETA. No partial state writes.
    pub fn update(
        &mut self,
        engine: &EtaEngine,
        input: Update<'_>,
        guard: impl FnOnce(&Route, Option<&Route>) -> bool,
    ) -> Result<Estimate, LiveError> {
        self.update_from_stream(engine, input, guard, None)
    }

    pub(super) fn update_from_stream(
        &mut self,
        engine: &EtaEngine,
        input: Update<'_>,
        guard: impl FnOnce(&Route, Option<&Route>) -> bool,
        continuity: Option<(i64, &[(u32, u32)])>,
    ) -> Result<Estimate, LiveError> {
        if continuity.is_some_and(|(_, permissions)| permissions != self.reversals) {
            return Err(LiveError::Scope);
        }
        let Update {
            scope,
            now_ms,
            location,
            driver,
            generation,
        } = input;
        let record = &location.record;
        let fix = &record.fix;
        if scope != self.scope
            || fix.recorded_at_ms < scope.started_at_ms
            || record.received_at_ms < scope.started_at_ms
        {
            return Err(LiveError::Scope);
        }
        engine.validate_sha(&self.request.graph_sha256)?;
        engine.validate_sha(driver.graph_sha256)?;
        let age = engine
            .fix_age(scope.vehicle_id, location, now_ms)
            .map_err(LiveError::Observation)?;
        fleet::validate_match(location, driver).map_err(LiveError::Observation)?;
        if age >= FRESH_MS {
            return Err(LiveError::Observation(fleet::Status::StaleFix));
        }
        if driver.preceding_edges.len() > MAX_HISTORY {
            return Err(EtaError::Invalid("live history too long").into());
        }
        if now_ms < self.evaluated_at_ms {
            return Err(LiveError::OutOfOrder);
        }
        if let Some(last) = &self.last_fix {
            let prev = &last.record.fix;
            if fix.sample_id == prev.sample_id {
                if record != &last.record
                    || driver.point != last.point
                    || driver.preceding_edges != last.preceding_edges
                {
                    return Err(LiveError::OutOfOrder);
                }
            } else if fix.recorded_at_ms <= prev.recorded_at_ms {
                return Err(LiveError::OutOfOrder);
            }
        }

        let eval = engine.evaluate(generation, now_ms, EvaluationMode::Live)?;
        let mut until = fix
            .recorded_at_ms
            .checked_add(FRESH_MS)
            .ok_or(EtaError::Internal)?;
        let mut weight = 0.;
        let mut watermark = self.traffic_watermark;
        if let Some(meta) = &eval.context.traffic_snapshot {
            if meta.as_of_ms < watermark {
                return Err(LiveError::OutOfOrder);
            }
            if meta.as_of_ms <= now_ms {
                watermark = meta.as_of_ms;
                if now_ms < meta.expires_at_ms {
                    until = until.min(meta.expires_at_ms);
                    weight = delay_weight(meta.expires_at_ms - now_ms);
                }
            } else {
                // A future generation must not prevent a current one replacing it.
                until = until.min(meta.as_of_ms);
            }
        }
        let journey = self.remaining(engine, driver, fix.coordinate, &eval)?;
        let route = match journey.approach {
            Some(approach) => {
                if !guard(&approach, Some(&journey.trip)) {
                    return Err(LiveError::Rejected);
                }
                approach
            }
            None => {
                if !guard(&journey.trip, None) {
                    return Err(LiveError::Rejected);
                }
                journey.trip
            }
        };
        let raw = leg(route, eval.overlay.as_ref(), fix.recorded_at_ms)?;
        let fix_quality = if age <= 10_000 && fix.accuracy_m <= 15. {
            FixQuality::RecentPrecise
        } else {
            FixQuality::Limited
        };
        // Do not confirm an earlier ETA jump across a missing observation,
        // a broken match, or a tracker restart. Keep ordering watermarks.
        if let (Some((since, _)), Some(last)) = (continuity, &self.last_fix) {
            if last.record.fix.recorded_at_ms < since {
                self.filter = Default::default();
            }
        }
        let outcome = self.filter.apply(filter::Signal {
            now_ms,
            recorded_at_ms: fix.recorded_at_ms,
            accurate: fix_quality == FixQuality::RecentPrecise,
            new_fix: self
                .last_fix
                .as_ref()
                .is_none_or(|last| last.record.fix.sample_id != fix.sample_id),
            arrival_ms: raw.estimated_arrival_at_ms,
            distance_m: raw.route.distance_m,
            path: raw.route.segments.iter().map(|s| s.edge_id).collect(),
            basis: raw.coverage.basis,
            valid_until_ms: until,
        });
        self.last_fix = Some(Seen {
            record: record.clone(),
            point: driver.point,
            preceding_edges: driver.preceding_edges.to_vec(),
        });
        self.traffic_watermark = watermark;
        self.evaluated_at_ms = now_ms;
        Ok(Estimate {
            scope,
            sample_id: fix.sample_id,
            recorded_at_ms: fix.recorded_at_ms,
            received_at_ms: record.received_at_ms,
            accuracy_m: fix.accuracy_m,
            fix_quality,
            context: eval.context,
            delay_weight: weight,
            raw,
            decision: outcome.decision,
            passenger_arrival_at_ms: outcome.arrival,
            valid_until_ms: outcome.until,
            refresh_at_ms: outcome.until.min(now_ms.saturating_add(REFRESH_MS)),
        })
    }

    fn remaining(
        &self,
        engine: &EtaEngine,
        driver: MatchedDriver<'_>,
        gps: Coordinate,
        eval: &Evaluation,
    ) -> Result<DirectedJourney, LiveError> {
        let r = &self.request;
        if self.scope.leg == Leg::Pickup {
            return Ok(engine.directed_legs(
                DirectedStops {
                    graph_sha256: &r.graph_sha256,
                    pickup: self.pickup,
                    dropoff: self.dropoff,
                    priority: self.priority,
                    permitted_reversals: &self.reversals,
                },
                Some((driver, gps)),
                r.origin,
                r.destination,
                r.avoid_tolls,
                eval,
            )?);
        }
        // Already aboard. Start on the measured edge with its actual turn
        // history. Returning to the old pickup would add a fictitious detour.
        let journey = engine
            .router
            .directed_journey(
                JourneyRequest {
                    graph_sha256: &r.graph_sha256,
                    driver: None,
                    pickup: driver.point,
                    dropoff: self.dropoff,
                    preceding_edges: driver.preceding_edges,
                },
                JourneyPolicy {
                    avoid_tolls: r.avoid_tolls,
                    permitted_reversals: &self.reversals,
                    priority: self.priority,
                    ..JourneyPolicy::default()
                },
                LIMITS,
                eval.overlay.as_ref(),
            )
            .and_then(|j| j.with_requested_points(None, gps, r.destination))
            .map_err(RouteEtaError::from)?;
        if journey.trip.origin_snap.distance_m > MAX_DRIVER_OFFSET_M {
            return Err(LiveError::Observation(fleet::Status::DriverOffsetExceeded));
        }
        Ok(journey)
    }
}
