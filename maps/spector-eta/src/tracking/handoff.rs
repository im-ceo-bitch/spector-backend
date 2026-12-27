//! Bounded continuity across two server-authorized stages of one vehicle.
//! Only the directed history needed for routing survives the change.
use super::*;

impl Tracker {
    /// Board an existing assignment. The server authenticates the transition,
    /// checks the latest cursor and ensures that no fixes were skipped between
    /// scopes. The first event has sequence 1 in the new scope. Retire the
    /// previous tracker and create a fresh live ETA session on commit.
    pub fn board(
        &self,
        engine: &EtaEngine,
        last_pickup: &Cursor,
        first: Sample<'_>,
        permitted_reversals: &[(u32, u32)],
    ) -> Result<(Self, Observation), TrackingError> {
        let Source::Assigned(old) = self.source else {
            return Err(TrackingError::Scope);
        };
        let new = first.scope;
        if old.leg != live::Leg::Pickup
            || new.leg != live::Leg::Dropoff
            || new.tenant_id != old.tenant_id
            || new.vehicle_id != old.vehicle_id
            || new.trip_id != old.trip_id
            || new.assignment_id != old.assignment_id
            || new.route_revision != old.route_revision
            || new.trip_revision <= old.trip_revision
        {
            return Err(TrackingError::Scope);
        }
        let previous = self
            .last
            .as_ref()
            .filter(|o| o.cursor() == last_pickup)
            .ok_or(TrackingError::Sequence)?;
        self.handoff(engine, previous, first, permitted_reversals)
    }

    pub(super) fn handoff(
        &self,
        engine: &EtaEngine,
        previous: &Observation,
        first: Sample<'_>,
        permitted_reversals: &[(u32, u32)],
    ) -> Result<(Self, Observation), TrackingError> {
        let boundary = first.scope.started_at_ms;
        let prior_time = previous.cursor.recorded_at_ms;
        if engine.graph_sha() != self.graph
            || self.reversals != permitted_reversals
            || boundary <= prior_time
            || boundary < previous.location.record.received_at_ms
        {
            return Err(TrackingError::Scope);
        }
        let fix = &first.location.record.fix;
        if first.sequence != 1
            || fix.sample_id == previous.cursor.sample_id
            || first.now_ms < previous.evaluated_at_ms
            || !fix
                .recorded_at_ms
                .checked_sub(prior_time)
                .is_some_and(valid_interval)
        {
            return Err(TrackingError::Sequence);
        }
        if first.now_ms - prior_time >= FRESH_MS {
            return Err(TrackingError::Observation(fleet::Status::StaleFix));
        }
        let projection = previous
            .matched
            .as_ref()
            .ok_or(TrackingError::Observation(fleet::Status::MissingMatch))?;
        let mut tracker = engine.tracker(first.scope, permitted_reversals)?;
        tracker.seeds.push(projection.clone());
        // No previous location, cursor or playback is stored in the new tracker.
        // The normal resolver checks the actual transition, including via turns.
        let observation = tracker.step(
            engine,
            Source::Assigned(first.scope),
            first.sequence,
            first.location,
            first.now_ms,
            Some(previous),
        )?;
        Ok((tracker, observation))
    }
}
