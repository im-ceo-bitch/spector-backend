//! Before assignment, bind to a real duty session. This interface provides
//! a matrix input only. It has no cursor or passenger motion output.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Duty {
    pub tenant_id: Uuid,
    pub session_id: Uuid,
    pub session_revision: i64,
    pub vehicle_id: Uuid,
    pub started_at_ms: i64,
}

pub struct DutyTracker(Tracker);

impl EtaEngine {
    /// Recreate when the verified duty session changes. The server checks
    /// service eligibility and the lease in addition to the measurement.
    pub fn duty_tracker(
        &self,
        duty: Duty,
        permitted_reversals: &[(u32, u32)],
    ) -> Result<DutyTracker, TrackingError> {
        if duty.tenant_id.is_nil()
            || duty.session_id.is_nil()
            || duty.vehicle_id.is_nil()
            || duty.started_at_ms <= 0
            || duty.session_revision <= 0
        {
            return Err(TrackingError::Scope);
        }
        self.bind_tracker(Source::Duty(duty), permitted_reversals)
            .map(DutyTracker)
    }
}

impl DutyTracker {
    pub fn observe(
        &mut self,
        engine: &EtaEngine,
        sample: Sample<'_, Duty>,
    ) -> Result<Status, TrackingError> {
        self.0
            .step(
                engine,
                Source::Duty(sample.scope),
                sample.sequence,
                sample.location,
                sample.now_ms,
                None,
            )
            .map(|o| o.status())
    }

    /// After an authorized assignment, validate the first pickup measurement
    /// against the exact last duty observation. The server verifies that the
    /// lease was active and the two records are adjacent in the vehicle stream.
    /// Do not use a previous shift, a client-supplied ID or an HTTP poll count.
    pub fn assign(
        &self,
        engine: &EtaEngine,
        duty: Duty,
        last_sample_id: Uuid,
        first: Sample<'_>,
        permitted_reversals: &[(u32, u32)],
    ) -> Result<(Tracker, Observation), TrackingError> {
        if self.0.source != Source::Duty(duty)
            || first.scope.leg != live::Leg::Pickup
            || first.scope.tenant_id != duty.tenant_id
            || first.scope.vehicle_id != duty.vehicle_id
        {
            return Err(TrackingError::Scope);
        }
        let previous = self
            .0
            .last
            .as_ref()
            .filter(|o| o.cursor.sample_id == last_sample_id)
            .ok_or(TrackingError::Sequence)?;
        self.0.handoff(engine, previous, first, permitted_reversals)
    }

    /// Preserve the original fleet slot, including a missing match. Never
    /// infer availability from this projection. The matrix rechecks freshness.
    pub fn candidate(
        &self,
        duty: Duty,
        sample_id: Uuid,
        now_ms: i64,
    ) -> Result<fleet::Candidate<'_>, TrackingError> {
        let current = self
            .0
            .last
            .as_ref()
            .filter(|o| o.cursor().sample_id == sample_id)
            .ok_or(TrackingError::Sequence)?;
        if current.cursor.source != Source::Duty(duty) {
            return Err(TrackingError::Scope);
        }
        if now_ms < current.evaluated_at_ms {
            return Err(TrackingError::Sequence);
        }
        if now_ms - current.cursor.recorded_at_ms >= FRESH_MS {
            return Err(TrackingError::Observation(fleet::Status::StaleFix));
        }
        Ok(fleet::Candidate {
            vehicle_id: duty.vehicle_id,
            location: Some(current.location()),
            matched: current.matched_driver(),
        })
    }
}
