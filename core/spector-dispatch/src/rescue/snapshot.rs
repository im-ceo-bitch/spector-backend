//! Read-only checks at the Fleet / Maps boundary. Reject inconsistent
//! evidence instead of silently weakening the ordinary queue baseline.
use super::*;
use spector_fleet::{
    census_candidates, CandidateResult, HYBRID_SCHEMA, MAX_SEATS, SIGNAL_LEASE_MS,
};

impl Supply {
    fn validate(&self, stamp: Stamp, now: i64) -> Result<(), DispatchError> {
        let s = &self.fleet.session;
        let v = &self.availability;
        s.identity.validate()?;
        if self.stamp != stamp
            || v.schema_version != HYBRID_SCHEMA
            || v.identity != s.identity
            || v.session_revision != s.revision
            || s.revision < 1
            || v.evaluated_at_ms != stamp.at_ms
            || v.session_lease_until_ms != s.lease_until_ms
            || !valid_utc_ms(s.opened_at_ms)
            || s.updated_at_ms < s.opened_at_ms
            || s.updated_at_ms > stamp.at_ms
            || s.closed_at_ms.is_some()
            || s.close_reason.is_some()
            || !valid_utc_ms(s.lease_until_ms)
            || !s.is_available(now)
            || v.reason != AvailabilityReason::Available
            || !v.eligible_for_digital
            || v.digital_trip_id.is_some()
            || v.airport_ticket_id.is_some()
            || !(1..=MAX_SEATS).contains(&self.fleet.passenger_seats)
            || self.fleet.recorded_at_ms < s.opened_at_ms
            || self.fleet.received_at_ms < self.fleet.recorded_at_ms
            || self.fleet.received_at_ms > stamp.at_ms
        {
            return Err(DispatchError::SupplyChanged);
        }
        // None is unmanaged legacy supply; never assume a street-hail car is free.
        let ext = v.external.as_ref().ok_or(DispatchError::SupplyChanged)?;
        if ext.schema_version != HYBRID_SCHEMA
            || ext.revision < 1
            || (ext.source == ChannelSource::Synthetic) != (stamp.mode == RuntimeMode::Sandbox)
            || !valid_utc_ms(ext.observed_at_ms)
            || ext.received_at_ms < ext.observed_at_ms
            || ext.observed_at_ms + SIGNAL_LEASE_MS != ext.signal_until_ms
            || ext.block_reason(s.identity, stamp.at_ms).is_some()
            || ext.block_reason(s.identity, now).is_some()
        {
            return Err(DispatchError::SupplyChanged);
        }
        Ok(())
    }
}

/// Mirror the ordinary queue: an earlier refusal must not spend a slot
/// in the limited routing budget. Recompute from the joint supply pool
/// during evaluation to catch a missing competitor even for complete=true.
pub(super) fn shortlist<'a>(
    trip: &Trip,
    request: &DispatchRequest,
    offered: &[Uuid],
    at: i64,
    pool: impl Iterator<Item = &'a Supply>,
) -> Result<CandidateResult, DispatchError> {
    let query = trip.request.eligibility_query(f64::from(request.radius_m));
    let mut eligible = census_candidates(query, at, pool.map(|s| s.fleet.clone()).collect())?;
    eligible
        .candidates
        .retain(|c| !offered.contains(&c.driver_id));
    eligible
        .candidates
        .truncate(request.candidate_limit as usize);
    Ok(eligible)
}

impl Row {
    fn check(&self, stamp: Stamp, now: i64) -> Result<(), DispatchError> {
        let t = &self.trip;
        let c = &self.control;
        let r = &self.route_request;
        t.request.validate()?;
        c.validate(t)?;
        self.request.validate()?;
        let n = self.sessions.len();
        if self.stamp != stamp
            || self.request.expected_revision != t.revision
            || !valid_utc_ms(t.created_at_ms)
            || t.created_at_ms > t.updated_at_ms
            || t.updated_at_ms > stamp.at_ms
            || !(t.created_at_ms..=stamp.at_ms).contains(&self.enqueued_at_ms)
            || !valid_utc_ms(c.request_deadline_ms)
            || c.due_at_ms.is_some_and(|d| !valid_utc_ms(d))
            || t.terminal_reason.is_some()
            || c.assignment_attempts > MAX_ASSIGNMENT_ATTEMPTS
            || c.assignment_attempts as usize != self.offered_drivers.len()
            || self.offered_drivers.iter().any(Uuid::is_nil)
            || self.routes.context.evaluated_at_ms != stamp.at_ms
            || n > self.request.candidate_limit as usize
            || n != self.routes.quotes.len()
            || r.origins.len() != n
            || r.graph_sha256 != self.request.graph_sha256
            || r.pickup != t.request.pickup
            || r.destination != t.request.dropoff
            || r.avoid_tolls != self.request.avoid_tolls
        {
            return Err(DispatchError::Conflict);
        }
        match (t.state, t.assignment, &self.pickup) {
            (TripState::Requested, None, None)
                if c.request_deadline_ms > now
                    && c.assignment_attempts < MAX_ASSIGNMENT_ATTEMPTS
                    && c.review_reason.is_none() => {}
            (TripState::Accepted, Some(a), Some(x))
                if self.offered_drivers.last() == Some(&a.driver_id)
                    && x.fixes.len() <= 256
                    && !x.original.quote_id.is_nil()
                    && (0..=100_000_000).contains(&x.original.total_halalas)
                    && x.fixes.last().is_none_or(|f| f.at_ms <= stamp.at_ms) => {}
            _ => return Err(DispatchError::Conflict),
        }
        Ok(())
    }

    fn make_plan(
        &self,
        available: &BTreeMap<Uuid, &Supply>,
        now: i64,
    ) -> Result<Plan, DispatchError> {
        let mut seen = BTreeSet::new();
        let mut costs = BTreeMap::new();

        for ((id, origin), quote) in self
            .sessions
            .iter()
            .zip(&self.route_request.origins)
            .zip(&self.routes.quotes)
        {
            let supply = available.get(id).ok_or(DispatchError::SupplyChanged)?;
            if !seen.insert(*id) || supply.fleet.coordinate != *origin {
                return Err(DispatchError::Conflict);
            }
            if self
                .offered_drivers
                .contains(&supply.fleet.session.identity.driver_id)
            {
                continue;
            }
            if let Some(q) = quote {
                if ([q.pickup_basis, q.passenger_basis]
                    .iter()
                    .any(|b| matches!(b, EstimateBasis::Mixed | EstimateBasis::FleetProbes))
                    && self
                        .routes
                        .context
                        .traffic_snapshot
                        .as_ref()
                        .is_none_or(|m| m.observed_edges == 0))
                    || q.pickup_seconds > 86400
                    || q.passenger_seconds > 86400
                    || (q.pickup_seconds == 0) != (q.pickup_basis == EstimateBasis::NoRoadTravel)
                    || (q.pickup_distance_m == 0.)
                        != (q.pickup_basis == EstimateBasis::NoRoadTravel)
                    || (q.passenger_seconds == 0)
                        != (q.passenger_basis == EstimateBasis::NoRoadTravel)
                    || (q.passenger_distance_m == 0.)
                        != (q.passenger_basis == EstimateBasis::NoRoadTravel)
                {
                    return Err(DispatchError::Invalid("inconsistent rescue route"));
                }
            }

            costs.insert(*id, quote.clone());
        }
        let candidates = shortlist(
            &self.trip,
            &self.request,
            &self.offered_drivers,
            self.stamp.at_ms,
            available.values().copied(),
        )?;
        if candidates
            .candidates
            .iter()
            .any(|c| now - c.fix_recorded_at_ms > spector_telemetry::FRESH_MS)
        {
            return Err(DispatchError::SupplyChanged);
        }
        // Census sorts by distance. Rebind route costs by session, never by new index.
        let quotes = candidates
            .candidates
            .iter()
            .map(|c| costs.remove(&c.session_id).ok_or(DispatchError::Conflict))
            .collect::<Result<Vec<_>, _>>()?;
        let batch = PickupBatch {
            context: self.routes.context.clone(),
            quotes,
        };
        let plan = if self.pickup.is_some() {
            rank_checked(&self.trip, self.request.clone(), candidates, batch)?
        } else {
            rank(&self.trip, self.request.clone(), candidates, batch)?
        };
        plan.validate_eta_commit(now)?;
        Ok(plan)
    }
}

pub(super) struct Checked<'a> {
    pub ordered: Vec<(&'a Row, Plan)>,
    pub vehicles: Vec<Uuid>,
}

impl Snapshot {
    pub(super) fn check(&self, now: i64) -> Result<Checked<'_>, DispatchError> {
        let stamp = self.stamp;
        if !self.complete
            || self.rows.is_empty()
            || self.rows.len() > MAX_BATCH_TRIPS
            || self.rows.iter().filter(|r| r.pickup.is_none()).count()
                > crate::QUEUE_MAX_BATCH as usize
            || self.supply.len() > MAX_BATCH_TRIPS * MAX_DISPATCH_ORIGINS
            || stamp.tenant.as_uuid().is_nil()
            || stamp.graph == [0; 32]
            || stamp.snapshot_id.is_nil()
            || !valid_utc_ms(stamp.at_ms)
            || !valid_utc_ms(now)
            || !(0..=PLAN_TTL_MS).contains(&(now - stamp.at_ms))
        {
            return Err(DispatchError::Invalid(
                "incomplete, expired or invalid rescue snapshot",
            ));
        }
        let graph = stamp
            .graph
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        let mut sessions = BTreeMap::new();
        let mut drivers = BTreeSet::new();
        let mut vehicles = BTreeSet::new();
        let mut orders = BTreeSet::new();
        let mut dispatches = BTreeSet::new();
        let mut claims = BTreeSet::new();
        for s in &self.supply {
            s.validate(stamp, now)?;
            let i = s.fleet.session.identity;
            if sessions.insert(i.id, s).is_some()
                || !drivers.insert(i.driver_id)
                || !vehicles.insert(i.vehicle_id)
            {
                return Err(DispatchError::Conflict);
            }
        }
        let sorted = vehicles.iter().copied().collect();
        let meta = &self.rows[0].routes.context.traffic_snapshot;
        if let Some(m) = meta {
            m.validate(&graph, m.graph_edges)
                .map_err(|_| DispatchError::Invalid("traffic metadata"))?;
        }
        let mut ordered = Vec::new();
        for row in &self.rows {
            row.check(stamp, now)?;
            if !orders.insert(row.trip.request.id)
                || !dispatches.insert(row.request.dispatch_id)
                || row.request.graph_sha256 != graph
                || row.routes.context.traffic_snapshot != *meta
            {
                return Err(DispatchError::Conflict);
            }
            if let Some(a) = row.trip.assignment {
                if sessions.contains_key(&a.session_id)
                    || !claims.insert(a.session_id)
                    || !drivers.insert(a.driver_id)
                    || !vehicles.insert(a.vehicle_id)
                {
                    return Err(DispatchError::SupplyChanged);
                }
            }
            ordered.push((row, row.make_plan(&sessions, now)?));
        }
        ordered.sort_by_key(|(r, _)| (r.pickup.is_some(), r.enqueued_at_ms, r.trip.request.id));
        Ok(Checked {
            ordered,
            vehicles: sorted,
        })
    }
}
