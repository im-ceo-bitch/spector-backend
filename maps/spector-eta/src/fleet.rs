//! Trusted, request-local dispatch estimates. A caller supplies one authorized
//! tenant and region, one complete traffic generation and a consistent fleet
//! snapshot. No client-provided matches, eligibility, clocks or traffic.
//! The caller owns selection validation, service eligibility, final ranking,
//! lease/traffic expiry checks at commit and any stricter service-zone rules.
use super::*;
use spector_routing::{
    fleet::{
        FleetCell, FleetDriver, FleetLeg, FleetLimits, FleetOrder, FleetStats, MAX_DRIVER_OFFSET_M,
        MAX_HISTORY, MAX_STOP_OFFSET_M,
    },
    model::JourneyPriority,
};
use std::collections::BTreeSet;

pub const MAX_ORDERS: usize = 16;

/// One slot of an operator's eligible vehicle list. Retain the slot even
/// when no reliable fix or directed match is available for the vehicle.
#[derive(Debug, Clone, Copy)]
pub struct Candidate<'a> {
    pub vehicle_id: Uuid,
    pub location: Option<&'a Location>,
    pub matched: Option<MatchedDriver<'a>>,
}

#[derive(Debug, Clone, Copy)]
pub struct Order<'a> {
    pub order_id: Uuid,
    /// Original passenger marks and toll policy.
    pub request: &'a RouteEtaRequest,
    /// Validated projections for these marks. Requires PickupFirst.
    pub stops: DirectedStops<'a>,
    pub candidates: &'a [Candidate<'a>],
}

/// Projected positions for an operator check. The same directed road point
/// is used for arrival at pickup and departure with the passenger.
#[derive(Debug, Clone, Copy)]
pub struct RoadPoints {
    pub order_id: Uuid,
    pub vehicle_id: Uuid,
    pub origin: DirectedPoint,
    pub pickup: DirectedPoint,
    pub dropoff: DirectedPoint,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Quoted,
    MissingLocation,
    VehicleMismatch,
    NotPublished,
    InvalidFix,
    LowAccuracy,
    FutureFix,
    StaleFix,
    InvalidReceipt,
    MissingMatch,
    SampleMismatch,
    NoDriverSnap,
    DriverOffsetExceeded,
    Unreachable,
    PolicyRejected,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Slot {
    pub vehicle_id: Uuid,
    pub sample_id: Option<Uuid>,
    pub status: Status,
}

#[derive(Debug)]
pub struct Row {
    pub order_id: Uuid,
    /// Same index as batch.quotes and the original candidate list.
    pub slots: Vec<Slot>,
    pub batch: PickupBatch,
}

#[derive(Debug)]
pub struct FleetEstimate {
    pub rows: Vec<Row>,
    /// Router work after telemetry validation and before final GPS-offset
    /// and policy checks. Count Status::Quoted to measure usable costs.
    pub stats: FleetStats,
}

impl EtaEngine {
    /// Evaluate a sparse window in input order. Neither rank nor truncate it.
    /// Any context or work-limit error discards the entire window. The guard
    /// must be a pure check, since later errors can still invalidate the result.
    pub fn directed_fleet(
        &self,
        orders: &[Order<'_>],
        generation: Option<SnapshotSlice>,
        now_ms: i64,
        guard: impl Fn(RoadPoints) -> bool,
    ) -> Result<FleetEstimate, RouteEtaError> {
        self.validate_window(orders)?;
        let evaluation = self.evaluation(generation, now_ms)?;
        let mut drivers = Vec::with_capacity(orders.len());
        let mut eligibility = Vec::with_capacity(orders.len());
        for order in orders {
            let mut active = Vec::new();
            let mut slots = Vec::with_capacity(order.candidates.len());
            for c in order.candidates {
                slots.push(self.checked_driver(*c, now_ms).map(|(matched, gps)| {
                    active.push(FleetDriver {
                        point: matched.point,
                        preceding_edges: matched.preceding_edges,
                    });
                    (matched.point.edge_id, gps)
                }));
            }
            drivers.push(active);
            eligibility.push(slots);
        }
        let work: Vec<_> = orders
            .iter()
            .zip(&drivers)
            .map(|(o, drivers)| FleetOrder {
                pickup: o.stops.pickup,
                dropoff: o.stops.dropoff,
                drivers,
                policy: JourneyPolicy {
                    priority: JourneyPriority::PickupFirst,
                    avoid_tolls: o.request.avoid_tolls,
                    permitted_reversals: o.stops.permitted_reversals,
                    ..JourneyPolicy::default()
                },
            })
            .collect();
        let matrix = self.router.fleet_matrix(
            self.graph_sha(),
            &work,
            FleetLimits {
                per_search: LIMITS,
                ..FleetLimits::default()
            },
            evaluation.overlay.as_ref(),
        )?;
        if matrix.rows.len() != orders.len() {
            return Err(EtaError::Internal.into());
        }
        let mut rows = Vec::with_capacity(orders.len());
        for ((order, entries), row) in orders.iter().zip(eligibility).zip(matrix.rows) {
            if !within(order.request.origin, row.pickup, MAX_STOP_OFFSET_M)
                || !within(order.request.destination, row.dropoff, MAX_STOP_OFFSET_M)
            {
                return Err(EtaError::Invalid("fleet stop too far from passenger mark").into());
            }
            let mut cells = row.cells.into_iter();
            let mut slots = Vec::with_capacity(entries.len());
            let mut quotes = Vec::with_capacity(entries.len());
            for (c, entry) in order.candidates.iter().zip(entries) {
                let mut quote = None;
                let status = match entry {
                    Err(reason) => reason,
                    Ok((edge_id, gps)) => match cells.next().ok_or(EtaError::Internal)? {
                        FleetCell::NoDriverSnap => Status::NoDriverSnap,
                        FleetCell::Unreachable => Status::Unreachable,
                        FleetCell::Reachable {
                            origin,
                            approach,
                            trip,
                        } => {
                            let points = RoadPoints {
                                order_id: order.order_id,
                                vehicle_id: c.vehicle_id,
                                origin: DirectedPoint {
                                    coordinate: origin,
                                    edge_id,
                                },
                                pickup: DirectedPoint {
                                    coordinate: row.pickup,
                                    ..order.stops.pickup
                                },
                                dropoff: DirectedPoint {
                                    coordinate: row.dropoff,
                                    ..order.stops.dropoff
                                },
                            };
                            if !within(gps, origin, MAX_DRIVER_OFFSET_M) {
                                Status::DriverOffsetExceeded
                            } else if !guard(points) {
                                Status::PolicyRejected
                            } else {
                                quote = Some(pickup_quote(approach, trip, now_ms)?);
                                Status::Quoted
                            }
                        }
                    },
                };
                slots.push(Slot {
                    vehicle_id: c.vehicle_id,
                    sample_id: c
                        .location
                        .filter(|l| l.record.vehicle_id == c.vehicle_id)
                        .map(|l| l.record.fix.sample_id),
                    status,
                });
                quotes.push(quote);
            }
            if cells.next().is_some() {
                return Err(EtaError::Internal.into());
            }
            rows.push(Row {
                order_id: order.order_id,
                slots,
                batch: PickupBatch {
                    context: evaluation.context.clone(),
                    quotes,
                },
            });
        }
        Ok(FleetEstimate {
            rows,
            stats: matrix.stats,
        })
    }

    fn validate_window(&self, orders: &[Order<'_>]) -> Result<(), EtaError> {
        if !(1..=MAX_ORDERS).contains(&orders.len()) {
            return Err(EtaError::Invalid("expected 1..16 fleet orders"));
        }
        let mut seen = BTreeSet::new();
        let mut supply = BTreeMap::new();
        for order in orders {
            if order.order_id.is_nil()
                || !seen.insert(order.order_id)
                || order.candidates.len() > MAX_DISPATCH_ORIGINS
                || order.stops.priority != JourneyPriority::PickupFirst
            {
                return Err(EtaError::Invalid(
                    "invalid fleet order, candidate limit or priority",
                ));
            }
            self.validate_route(order.request)?;
            self.validate_sha(order.stops.graph_sha256)?;
            let mut vehicles = BTreeSet::new();
            for c in order.candidates {
                if c.vehicle_id.is_nil() || !vehicles.insert(c.vehicle_id) {
                    return Err(EtaError::Invalid(
                        "invalid or duplicate vehicle in fleet order",
                    ));
                }
                if let Some(m) = c.matched {
                    self.validate_sha(m.graph_sha256)?;
                    if m.preceding_edges.len() > MAX_HISTORY {
                        return Err(EtaError::Invalid("fleet driver history too long"));
                    }
                }
                // Location.age_ms and freshness are derived at read time.
                // Compare the immutable record and directed history instead.
                let observation = (c.location.map(|l| &l.record), c.matched);
                if supply
                    .insert(c.vehicle_id, observation)
                    .is_some_and(|prev| prev != observation)
                {
                    return Err(EtaError::Invalid(
                        "inconsistent vehicle snapshot across orders",
                    ));
                }
            }
        }
        Ok(())
    }

    fn checked_driver<'a>(
        &self,
        c: Candidate<'a>,
        now_ms: i64,
    ) -> Result<(MatchedDriver<'a>, Coordinate), Status> {
        let location = c.location.ok_or(Status::MissingLocation)?;
        if self.fix_age(c.vehicle_id, location, now_ms)? >= FRESH_MS {
            return Err(Status::StaleFix);
        }
        let matched = c.matched.ok_or(Status::MissingMatch)?;
        validate_match(location, matched)?;
        Ok((matched, location.record.fix.coordinate))
    }

    pub(super) fn fix_age(
        &self,
        vehicle_id: Uuid,
        location: &Location,
        now_ms: i64,
    ) -> Result<i64, Status> {
        let r = &location.record;
        if r.vehicle_id != vehicle_id {
            return Err(Status::VehicleMismatch);
        }
        if r.disposition != Disposition::Published {
            return Err(Status::NotPublished);
        }
        if r.fix.validate_in(self.graph.graph().region()).is_err() {
            return Err(Status::InvalidFix);
        }
        if r.fix.accuracy_m > MAX_VEHICLE_ACCURACY_M {
            return Err(Status::LowAccuracy);
        }
        let age = now_ms
            .checked_sub(r.fix.recorded_at_ms)
            .ok_or(Status::InvalidFix)?;
        if age < 0 {
            return Err(Status::FutureFix);
        }
        if age > FRESH_MS {
            return Err(Status::StaleFix);
        }
        if r.received_at_ms > now_ms || r.received_at_ms <= 0 {
            return Err(Status::InvalidReceipt);
        }
        Ok(age)
    }
}

pub(super) fn validate_match(location: &Location, driver: MatchedDriver<'_>) -> Result<(), Status> {
    let r = &location.record;
    if r.fix.validate_time(r.received_at_ms).is_err() {
        return Err(Status::InvalidReceipt);
    }
    if driver.vehicle_id != r.vehicle_id {
        return Err(Status::VehicleMismatch);
    }
    if driver.sample_id != r.fix.sample_id || driver.recorded_at_ms != r.fix.recorded_at_ms {
        return Err(Status::SampleMismatch);
    }
    Ok(())
}

fn within(a: Coordinate, b: Coordinate, max: f64) -> bool {
    (0.0..=max).contains(&a.distance_m(b))
}

fn pickup_quote(a: FleetLeg, b: FleetLeg, now_ms: i64) -> Result<PickupQuote, EtaError> {
    let pickup_seconds = seconds(a.estimated_duration_s)?;
    let passenger_seconds = seconds(b.estimated_duration_s)?;
    arrival(arrival(now_ms, pickup_seconds)?, passenger_seconds)?;
    Ok(PickupQuote {
        pickup_seconds,
        passenger_seconds,
        pickup_distance_m: a.distance_m,
        passenger_distance_m: b.distance_m,
        pickup_basis: basis(a.distance_m, a.observed_segments, a.segment_count),
        passenger_basis: basis(b.distance_m, b.observed_segments, b.segment_count),
    })
}
