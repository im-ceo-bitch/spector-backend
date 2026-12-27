//! Enterprise adapter inside Maps. The central service owns identity,
//! eligibility, policy, ordering, the final lock and any business decision.
//! A re-read must come from that authority, never from the passenger.
use super::*;
use fleet::{Candidate, Order, RoadPoints, Row};
use spector_routing::model::{JourneyPriority, StopPair};
use tracking::Duty;

/// Rotate route_revision whenever selections, graph, rules or plan change.
/// order_id is the trusted order key in this window, not a passenger token.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Version {
    pub tenant_id: Uuid,
    pub order_id: Uuid,
    pub order_revision: i64,
    pub route_revision: u64,
    pub policy_revision: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rules<'a> {
    pub avoid_tolls: bool,
    pub permitted_reversals: &'a [(u32, u32)],
}

/// One operator-approved pair of stops, assembled without independent copies
/// of pin/road choice in the preview, matrix, ride and live paths.
pub struct Plan<'a> {
    version: Version,
    pair: StopPair<'a>,
    rules: Rules<'a>,
    request: RouteEtaRequest,
}

impl EtaEngine {
    /// Pass the output of SelectedStops::pair from a fresh policy-filtered
    /// validation. The operator must explicitly authorize the pair, including
    /// both pins, the two actual stops and any required local confirmation.
    pub fn bind_plan<'a>(
        &self,
        version: Version,
        pair: StopPair<'a>,
        rules: Rules<'a>,
        authorize: impl FnOnce(Version, StopPair<'_>) -> bool,
    ) -> Result<Plan<'a>, EtaError> {
        self.validate_sha(pair.graph_sha256)?;
        if version.tenant_id.is_nil()
            || version.order_id.is_nil()
            || version.order_revision <= 0
            || version.policy_revision == 0
            || version.route_revision == 0
            || pair.pickup.selection_id == pair.dropoff.selection_id
        {
            return Err(EtaError::Invalid("invalid plan version or selection"));
        }
        for stop in [pair.pickup, pair.dropoff] {
            self.validate_coordinate(stop.requested)?;
            self.validate_coordinate(stop.road.coordinate)?;
            if stop.selection_id.len() != 64
                || !stop
                    .selection_id
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                || self.graph.graph().edge(stop.road.edge_id).is_none()
                || stop.requested.distance_m(stop.road.coordinate)
                    > spector_routing::fleet::MAX_STOP_OFFSET_M
            {
                return Err(EtaError::Invalid("invalid selected stop"));
            }
        }
        self.router
            .validate_trace_reversals(rules.permitted_reversals)?;
        if !authorize(version, pair) {
            return Err(EtaError::Invalid("operator rejected stops"));
        }
        Ok(Plan {
            version,
            pair,
            rules,
            request: RouteEtaRequest {
                graph_sha256: pair.graph_sha256.into(),
                origin: pair.pickup.requested,
                destination: pair.dropoff.requested,
                avoid_tolls: rules.avoid_tolls,
            },
        })
    }
}

impl Plan<'_> {
    pub fn version(&self) -> Version {
        self.version
    }

    pub fn request(&self) -> RouteEtaRequest {
        self.request.clone()
    }

    pub fn stops(&self) -> DirectedStops<'_> {
        DirectedStops {
            graph_sha256: self.pair.graph_sha256,
            pickup: self.pair.pickup.road,
            dropoff: self.pair.dropoff.road,
            priority: JourneyPriority::PickupFirst,
            permitted_reversals: self.rules.permitted_reversals,
        }
    }

    pub fn ride_request(&self, vehicle_id: Uuid, pickup_wait_seconds: u32) -> RideEtaRequest {
        RideEtaRequest {
            graph_sha256: self.request.graph_sha256.clone(),
            vehicle_id,
            pickup: self.request.origin,
            destination: self.request.destination,
            avoid_tolls: self.rules.avoid_tolls,
            pickup_wait_seconds,
        }
    }

    /// Use only when order_id is the actual trip ID. Re-bind after boarding
    /// or any other change to the selected order revision.
    pub fn live_session(
        &self,
        engine: &EtaEngine,
        scope: live::Scope,
    ) -> Result<live::Session, live::LiveError> {
        if scope.tenant_id != self.version.tenant_id
            || scope.trip_id != self.version.order_id
            || scope.trip_revision != self.version.order_revision
            || scope.route_revision != self.version.route_revision
        {
            return Err(live::LiveError::Scope);
        }
        engine.live_session(scope, self.request(), self.stops())
    }
}

/// The order of these leases is exactly that expected by the ranker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lease {
    pub duty: Duty,
    pub until_ms: i64,
}

#[derive(Clone, Copy)]
pub struct Input<'a> {
    pub plan: &'a Plan<'a>,
    pub leases: &'a [Lease],
    pub candidates: &'a [Candidate<'a>],
}

/// A read from one authorized tenant and graph. A missing generation is
/// distinct from a storage failure. Never reuse a generation timestamp.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Read<'a> {
    pub tenant_id: Uuid,
    pub graph_sha256: &'a str,
    pub traffic_as_of_ms: Option<i64>,
    pub now_ms: i64,
}

/// Hold the original immutable snapshot through the recheck. Rows cannot
/// be taken out or reordered before the new input has been compared.
pub struct Window<'a> {
    read: Read<'a>,
    inputs: &'a [Input<'a>],
    estimate: fleet::FleetEstimate,
    expires_at_ms: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum Recheck {
    #[error("read belongs to another tenant, graph or traffic generation")]
    Context,
    #[error("decision expired or clock moved backwards")]
    Expired,
    #[error("order, policy or selected stops changed")]
    Order,
    #[error("lease, fleet order, GPS or directed history changed")]
    Supply,
}

impl EtaEngine {
    /// Prepare a short-lived immutable window. The earlier of the caller's
    /// deadline and any input deadline is binding, including for sparse rows.
    /// Apply the operator filter again to the final, reprojected positions.
    pub fn prepare_window<'a>(
        &self,
        read: Read<'a>,
        inputs: &'a [Input<'a>],
        generation: Option<SnapshotSlice>,
        deadline_ms: i64,
        guard: impl Fn(RoadPoints) -> bool,
    ) -> Result<Window<'a>, RouteEtaError> {
        self.validate_sha(read.graph_sha256)?;
        if read.tenant_id.is_nil()
            || deadline_ms <= read.now_ms
            || inputs.is_empty()
            || inputs.len() > fleet::MAX_ORDERS
            || read.traffic_as_of_ms != generation.as_ref().map(|g| g.meta.as_of_ms)
        {
            return Err(EtaError::Invalid("inconsistent window read").into());
        }
        let mut expires = deadline_ms;
        if let Some(g) = &generation {
            for boundary in [g.meta.as_of_ms, g.meta.expires_at_ms] {
                if boundary > read.now_ms {
                    expires = expires.min(boundary);
                }
            }
        }
        let mut orders = Vec::with_capacity(inputs.len());
        let mut leases = BTreeMap::new();
        for row in inputs {
            let plan = row.plan;
            if plan.version.tenant_id != read.tenant_id
                || row.leases.len() != row.candidates.len()
                || row.candidates.len() > MAX_DISPATCH_ORIGINS
            {
                return Err(EtaError::Invalid("mixed owner or invalid lease count").into());
            }
            for (l, c) in row.leases.iter().zip(row.candidates) {
                let d = l.duty;
                if d.tenant_id != read.tenant_id
                    || d.vehicle_id != c.vehicle_id
                    || d.session_id.is_nil()
                    || d.session_revision <= 0
                    || !(1..=read.now_ms).contains(&d.started_at_ms)
                    || l.until_ms <= read.now_ms
                    || leases.insert(d.vehicle_id, l).is_some_and(|old| old != l)
                    || c.location.is_some_and(|v| {
                        v.record.fix.recorded_at_ms < d.started_at_ms
                            || v.record.received_at_ms < d.started_at_ms
                            || v.record.vehicle_id != d.vehicle_id
                    })
                {
                    return Err(EtaError::Invalid("inconsistent duty or lease").into());
                }
                expires = expires.min(l.until_ms);
            }
            orders.push(Order {
                order_id: plan.version.order_id,
                request: &plan.request,
                stops: plan.stops(),
                candidates: row.candidates,
            });
        }
        let estimate = self.directed_fleet(&orders, generation, read.now_ms, guard)?;
        for (row, input) in estimate.rows.iter().zip(inputs) {
            for (slot, candidate) in row.slots.iter().zip(input.candidates) {
                if slot.status == fleet::Status::Quoted {
                    let loc = candidate.location.ok_or(EtaError::Internal)?;
                    expires = expires.min(loc.record.fix.recorded_at_ms.saturating_add(FRESH_MS));
                }
            }
        }
        Ok(Window {
            read,
            inputs,
            estimate,
            expires_at_ms: expires,
        })
    }
}

impl Window<'_> {
    pub fn expires_at_ms(&self) -> i64 {
        self.expires_at_ms
    }

    /// Repeat with fresh, independently authorized input under the assignment
    /// lock. Any difference invalidates the whole window, including None slots.
    /// Selection/ranking, exclusivity, airport FIFO and persistence stay in Core.
    pub fn checked_rows(&self, read: Read<'_>, inputs: &[Input<'_>]) -> Result<&[Row], Recheck> {
        if read.tenant_id != self.read.tenant_id
            || read.graph_sha256 != self.read.graph_sha256
            || read.traffic_as_of_ms != self.read.traffic_as_of_ms
        {
            return Err(Recheck::Context);
        }
        if !(self.read.now_ms..self.expires_at_ms).contains(&read.now_ms) {
            return Err(Recheck::Expired);
        }
        if inputs.len() != self.inputs.len() {
            return Err(Recheck::Order);
        }
        for (old, new) in self.inputs.iter().zip(inputs) {
            if old.plan.version != new.plan.version
                || old.plan.pair != new.plan.pair
                || old.plan.rules != new.plan.rules
            {
                return Err(Recheck::Order);
            }
            if old.leases != new.leases
                || old.candidates.len() != new.candidates.len()
                || old.candidates.iter().zip(new.candidates).any(|(a, b)| {
                    a.vehicle_id != b.vehicle_id
                        || a.matched != b.matched
                        || a.location.map(|v| &v.record) != b.location.map(|v| &v.record)
                })
            {
                return Err(Recheck::Supply);
            }
        }
        Ok(&self.estimate.rows)
    }
}
