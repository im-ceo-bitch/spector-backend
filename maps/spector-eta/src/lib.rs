//! Road ETA, two-leg taxi planning and assignment-scoped live updates.
//! No dispatch, fare, calibrated historical forecast or guaranteed arrival.
use serde::{Deserialize, Serialize};
use spector_routing::{
    model::{
        DirectedJourney, DirectedPoint, JourneyPolicy, JourneyRequest, Route, RouteOptions,
        RouteRequest, SearchLimits,
    },
    RouteError, Router, SpeedOverlay,
};
use spector_telemetry::{Coordinate, Disposition, Location, FRESH_MS};
use spector_traffic::{SnapshotMeta, SnapshotSlice, SnapshotStatus, TrafficGraph};
use std::{collections::BTreeMap, sync::Arc};
use thiserror::Error;
use uuid::Uuid;

pub mod accuracy;
pub mod calibration;
pub mod fleet;
pub mod live;
pub mod matching;
pub mod service;
pub mod tracking;

pub const SCHEMA: u32 = 1;
pub const POLICY: &str = "saudi-eta-frozen-current-v1";
pub const REGIONAL_SCHEMA: u32 = 2;
pub const REGIONAL_POLICY: &str = "regional-eta-frozen-current-v2";
/// Bounded regional pilot; no untrusted request can raise the search budgets.
pub const LIMITS: SearchLimits = SearchLimits {
    max_expanded: 100_000,
    max_examined: 800_000,
    max_segments: 2_000,
};
pub const MAX_PICKUP_WAIT_SECONDS: u32 = 600;
pub const MAX_VEHICLE_ACCURACY_M: f64 = 25.;

#[derive(Debug, Error)]
pub enum EtaError {
    #[error("invalid ETA request: {0}")]
    Invalid(&'static str),
    #[error("vehicle has no sufficiently fresh, accurate, published location")]
    VehicleUnavailable,
    #[error("no route between the retained road candidates")]
    NoRoute,
    #[error("ETA computation budget exhausted")]
    Budget,
    #[error("invalid ETA graph, traffic generation, or internal calculation")]
    Internal,
}
/// Detailed V2 failures. Keep the original EtaError exhaustive for existing V1 consumers.
#[derive(Debug, Error)]
pub enum RouteEtaError {
    #[error("no eligible road near {0}")]
    NoSnap(&'static str),
    #[error(transparent)]
    Estimate(#[from] EtaError),
}

impl From<RouteError> for RouteEtaError {
    fn from(value: RouteError) -> Self {
        match value {
            RouteError::NoSnap(endpoint) => Self::NoSnap(endpoint),
            other => Self::Estimate(other.into()),
        }
    }
}

impl From<RouteEtaError> for EtaError {
    fn from(value: RouteEtaError) -> Self {
        match value {
            RouteEtaError::NoSnap(_) => Self::NoRoute,
            RouteEtaError::Estimate(err) => err,
        }
    }
}

impl From<RouteError> for EtaError {
    fn from(value: RouteError) -> Self {
        match value {
            RouteError::InvalidRequest(msg) => Self::Invalid(msg),
            RouteError::NoSnap(_) | RouteError::NoRoute => Self::NoRoute,
            RouteError::SearchBudget | RouteError::OutputBudget => Self::Budget,
            _ => Self::Internal,
        }
    }
}
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RouteEtaRequest {
    pub graph_sha256: String,
    pub origin: Coordinate,
    pub destination: Coordinate,
    #[serde(default)]
    pub avoid_tolls: bool,
}
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RideEtaRequest {
    pub graph_sha256: String,
    pub vehicle_id: Uuid,
    pub pickup: Coordinate,
    pub destination: Coordinate,
    #[serde(default)]
    pub avoid_tolls: bool,
    /// Explicit planning assumption supplied by the caller, not measured dwell.
    #[serde(default)]
    pub pickup_wait_seconds: u32,
}
/// Server-side projections for a freshly validated pair of stop selections.
/// The caller checks the original pins, roles, stop policies, access and any
/// tighter local offsets before constructing this context. No client DTO.
#[derive(Debug, Clone, Copy)]
pub struct DirectedStops<'a> {
    pub graph_sha256: &'a str,
    pub pickup: DirectedPoint,
    pub dropoff: DirectedPoint,
    pub priority: spector_routing::model::JourneyPriority,
    /// Explicit operator permissions on this graph. Pass an empty slice when absent.
    pub permitted_reversals: &'a [(u32, u32)],
}

/// A trusted directed match for a specific telemetry sample. Never construct
/// this from a passenger request, extrapolated position or ambiguous match.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MatchedDriver<'a> {
    pub graph_sha256: &'a str,
    pub vehicle_id: Uuid,
    pub sample_id: Uuid,
    pub recorded_at_ms: i64,
    pub point: DirectedPoint,
    /// Recent traversed directed edges in order, excluding the current edge.
    pub preceding_edges: &'a [u32],
}

#[derive(Debug, Clone, Serialize)]
pub struct EstimateContext {
    pub schema_version: u32,
    pub policy: &'static str,
    pub graph_sha256: String,
    /// Time when the graph-bound generation and (if applicable) the fix were evaluated.
    pub evaluated_at_ms: i64,
    pub snapshot_status: SnapshotStatus,
    pub traffic_snapshot: Option<SnapshotMeta>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EstimateBasis {
    NoRoadTravel,
    StaticBaseline,
    Mixed,
    FleetProbes,
}
#[derive(Debug, Clone, Serialize)]
pub struct Coverage {
    pub basis: EstimateBasis,
    pub observed_distance_m: f64,
    /// None for a zero-road-distance leg. A coverage ratio is not confidence.
    pub observed_distance_ratio: Option<f64>,
    pub observed_segments: usize,
    pub total_segments: usize,
}
#[derive(Debug, Clone, Serialize)]
pub struct LegEstimate {
    pub route: Route,
    /// Whole seconds rounded up; no off-road snap penalty or waiting time.
    pub driving_seconds: u64,
    pub baseline_driving_seconds: u64,
    pub estimated_departure_at_ms: i64,
    pub estimated_arrival_at_ms: i64,
    /// Difference between expected and static baseline time ON THIS SAME PATH.
    pub slowdown_seconds: f64,
    pub coverage: Coverage,
}
#[derive(Debug, Clone, Serialize)]
pub struct RouteEta {
    pub context: EstimateContext,
    pub leg: LegEstimate,
}
#[derive(Debug, Clone, Serialize)]
pub struct RideEta {
    pub context: EstimateContext,
    pub vehicle_id: Uuid,
    pub vehicle_fix_recorded_at_ms: i64,
    pub vehicle_fix_age_ms: i64,
    pub vehicle_fix_accuracy_m: f64,
    pub pickup: LegEstimate,
    pub passenger: LegEstimate,
    pub pickup_wait_seconds: u32,
    pub total_elapsed_seconds: u64,
}

/// A compact, route-pair-verified quote for dispatch. Geometry is deliberately
/// not retained in a candidate batch.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PickupQuote {
    pub pickup_seconds: u64,
    pub pickup_distance_m: f64,
    pub passenger_seconds: u64,
    pub passenger_distance_m: f64,
    pub pickup_basis: EstimateBasis,
    pub passenger_basis: EstimateBasis,
}
pub const MAX_DISPATCH_ORIGINS: usize = 12;
#[derive(Debug, Clone)]
pub struct PickupBatchRequest {
    pub graph_sha256: String,
    pub origins: Vec<Coordinate>,
    pub pickup: Coordinate,
    pub destination: Coordinate,
    pub avoid_tolls: bool,
}
#[derive(Debug, Clone)]
pub struct PickupBatch {
    pub context: EstimateContext,
    /// One cell per input slot. None means unavailable. The directed fleet
    /// result retains the reason separately for each vehicle.
    pub quotes: Vec<Option<PickupQuote>>,
}

/// Prepared once per verified graph. Arc ownership shares the road graph with
/// Block 09; it does not reload/fingerprint or rebuild spatial indexes per ETA.
pub struct EtaEngine {
    graph: Arc<TrafficGraph>,
    router: Router<'static>,
}
#[derive(Clone, Copy)]
enum EvaluationMode {
    Frozen,
    Live,
}

struct Evaluation {
    context: EstimateContext,
    overlay: Option<SpeedOverlay>,
}
impl EtaEngine {
    pub fn new(graph: Arc<TrafficGraph>) -> Result<Self, EtaError> {
        let router = Router::from_shared(graph.shared_graph())?;
        Self::from_prepared(graph, router)
    }
    pub fn from_prepared(
        graph: Arc<TrafficGraph>,
        router: Router<'static>,
    ) -> Result<Self, EtaError> {
        if !router.uses_graph(graph.graph()) || router.graph_sha256() != graph.sha() {
            return Err(EtaError::Internal);
        }
        Ok(Self { graph, router })
    }
    pub fn graph_sha(&self) -> &str {
        self.graph.sha()
    }

    pub fn validate_route(&self, request: &RouteEtaRequest) -> Result<(), EtaError> {
        self.validate_sha(&request.graph_sha256)?;
        self.validate_coordinate(request.origin)?;
        self.validate_coordinate(request.destination)
    }
    pub fn validate_ride(&self, request: &RideEtaRequest) -> Result<(), EtaError> {
        self.validate_sha(&request.graph_sha256)?;
        self.validate_coordinate(request.pickup)?;
        self.validate_coordinate(request.destination)?;
        if request.vehicle_id.is_nil() || request.pickup_wait_seconds > MAX_PICKUP_WAIT_SECONDS {
            return Err(EtaError::Invalid(
                "invalid vehicle ID or pickup wait above 600 seconds",
            ));
        }
        Ok(())
    }
    fn validate_coordinate(&self, c: Coordinate) -> Result<(), EtaError> {
        if !self.graph.graph().contains(c) {
            return Err(EtaError::Invalid(
                if self.graph.graph().region().is_legacy() {
                    "coordinate outside valid Saudi operational envelope"
                } else {
                    "coordinate outside pinned region coverage"
                },
            ));
        }
        Ok(())
    }
    fn validate_sha(&self, hash: &str) -> Result<(), EtaError> {
        if hash != self.graph_sha() {
            Err(EtaError::Invalid(
                "graph_sha256 must identify the active graph",
            ))
        } else {
            Ok(())
        }
    }
    fn evaluation(
        &self,
        generation: Option<SnapshotSlice>,
        now_ms: i64,
    ) -> Result<Evaluation, EtaError> {
        self.evaluate(generation, now_ms, EvaluationMode::Frozen)
    }

    // Share generation validation and the graph-bound overlay with the live
    // model. No changes to existing dispatch, pricing or preview speeds.
    fn evaluate(
        &self,
        generation: Option<SnapshotSlice>,
        now_ms: i64,
        mode: EvaluationMode,
    ) -> Result<Evaluation, EtaError> {
        if now_ms <= 0 {
            return Err(EtaError::Internal);
        }
        let mut overlay = None;
        let (snapshot_status, traffic_snapshot) = if let Some(s) = generation {
            self.graph
                .validate_meta(&s.meta)
                .map_err(|_| EtaError::Internal)?;
            if s.observations.len() != s.meta.observed_edges as usize {
                return Err(EtaError::Internal);
            }
            let status = if now_ms < s.meta.as_of_ms {
                SnapshotStatus::NotYetValid
            } else if now_ms >= s.meta.expires_at_ms {
                SnapshotStatus::Expired
            } else {
                SnapshotStatus::Fresh
            };
            let mut speeds = BTreeMap::new();
            let mut pair_count = 0u64;
            for (id, observation) in s.observations {
                observation
                    .validate(&s.meta)
                    .map_err(|_| EtaError::Internal)?;
                let edge = self.graph.graph().edge(id).ok_or(EtaError::Internal)?;
                pair_count += u64::from(observation.sample_pairs);
                if status == SnapshotStatus::Fresh {
                    let baseline = edge.baseline_speed_kmh;
                    let observed = observation.speed_kmh.min(baseline);
                    let speed = match mode {
                        EvaluationMode::Frozen => observed,
                        EvaluationMode::Live => {
                            live::effective_speed(observed, baseline, s.meta.expires_at_ms - now_ms)
                        }
                    };
                    speeds.insert(id, speed);
                }
            }
            if pair_count > u64::from(s.meta.eligible_pairs) {
                return Err(EtaError::Internal);
            }
            if !speeds.is_empty() {
                overlay = Some(
                    self.router
                        .speed_overlay(self.graph_sha(), speeds)
                        .map_err(|_| EtaError::Internal)?,
                );
            }
            (status, Some(s.meta))
        } else {
            (SnapshotStatus::Missing, None)
        };
        let (schema_version, policy) = match mode {
            EvaluationMode::Live => (live::SCHEMA, live::POLICY),
            EvaluationMode::Frozen if self.graph.graph().region().is_legacy() => (SCHEMA, POLICY),
            EvaluationMode::Frozen => (REGIONAL_SCHEMA, REGIONAL_POLICY),
        };
        Ok(Evaluation {
            context: EstimateContext {
                schema_version,
                policy,
                graph_sha256: self.graph_sha().to_owned(),
                evaluated_at_ms: now_ms,
                snapshot_status,
                traffic_snapshot,
            },
            overlay,
        })
    }

    pub fn route(
        &self,
        request: RouteEtaRequest,
        generation: Option<SnapshotSlice>,
        now_ms: i64,
    ) -> Result<RouteEta, EtaError> {
        self.route_detailed(request, generation, now_ms)
            .map_err(Into::into)
    }

    /// A failed snap is distinct from a disconnected graph. Use the same validated
    /// request, traffic generation and search as route(), without a second snap.
    pub fn route_detailed(
        &self,
        request: RouteEtaRequest,
        generation: Option<SnapshotSlice>,
        now_ms: i64,
    ) -> Result<RouteEta, RouteEtaError> {
        self.validate_route(&request)?;
        let evaluation = self.evaluation(generation, now_ms)?;
        let req = road_request(request.origin, request.destination, request.avoid_tolls);
        let route = match &evaluation.overlay {
            Some(o) => self.router.route_with_overlay(req, LIMITS, o)?,
            None => self.router.route_with_limits(req, LIMITS)?,
        };
        let leg = leg(route, evaluation.overlay.as_ref(), now_ms)?;
        Ok(RouteEta {
            context: evaluation.context,
            leg,
        })
    }

    /// Passenger preview before assignment. Retains passenger intent for fare
    /// evidence and the actual road endpoints for geometry and zone checks.
    pub fn directed_route(
        &self,
        request: RouteEtaRequest,
        stops: DirectedStops<'_>,
        generation: Option<SnapshotSlice>,
        now_ms: i64,
    ) -> Result<RouteEta, RouteEtaError> {
        self.validate_route(&request)?;
        let evaluation = self.evaluation(generation, now_ms)?;
        let journey = self.directed_legs(
            stops,
            None,
            request.origin,
            request.destination,
            request.avoid_tolls,
            &evaluation,
        )?;
        Ok(RouteEta {
            context: evaluation.context,
            leg: leg(journey.trip, evaluation.overlay.as_ref(), now_ms)?,
        })
    }

    fn directed_legs(
        &self,
        stops: DirectedStops<'_>,
        driver: Option<(MatchedDriver<'_>, Coordinate)>,
        pickup: Coordinate,
        dropoff: Coordinate,
        avoid_tolls: bool,
        evaluation: &Evaluation,
    ) -> Result<DirectedJourney, RouteEtaError> {
        self.validate_sha(stops.graph_sha256)?;
        let journey = self.router.directed_journey(
            JourneyRequest {
                graph_sha256: stops.graph_sha256,
                driver: driver.map(|(d, _)| d.point),
                pickup: stops.pickup,
                dropoff: stops.dropoff,
                preceding_edges: driver.map(|(d, _)| d.preceding_edges).unwrap_or_default(),
            },
            JourneyPolicy {
                avoid_tolls,
                permitted_reversals: stops.permitted_reversals,
                priority: stops.priority,
                ..JourneyPolicy::default()
            },
            LIMITS,
            evaluation.overlay.as_ref(),
        )?;
        // Enforces the router's final offsets to GPS (20 m) and the passenger
        // pins (500 m). Off-road gaps never contribute to driving metrics.
        Ok(journey.with_requested_points(driver.map(|(_, gps)| gps), pickup, dropoff)?)
    }

    /// Share a single traffic generation and prepared router across the batch.
    /// Route-pair snapping checks pickup continuity and passenger reachability.
    /// On a work-budget failure discard the entire batch, never rank a subset.
    pub fn pickup_batch(
        &self,
        request: PickupBatchRequest,
        generation: Option<SnapshotSlice>,
        now_ms: i64,
    ) -> Result<PickupBatch, EtaError> {
        self.pickup_batch_with_snap_guard(request, generation, now_ms, |_, _, _| true)
    }
    /// Existing route-pair computation with a trusted endpoint policy.
    /// The selected road snap itself must pass the guard; rejected pairs
    /// remain infeasible rather than inventing an off-road connector.
    pub fn pickup_batch_with_snap_guard(
        &self,
        request: PickupBatchRequest,
        generation: Option<SnapshotSlice>,
        now_ms: i64,
        guard: impl Fn(Coordinate, Coordinate, Coordinate) -> bool,
    ) -> Result<PickupBatch, EtaError> {
        self.validate_sha(&request.graph_sha256)?;
        self.validate_coordinate(request.pickup)?;
        self.validate_coordinate(request.destination)?;
        if request.origins.len() > MAX_DISPATCH_ORIGINS {
            return Err(EtaError::Invalid("dispatch origin limit exceeded"));
        }
        let evaluation = self.evaluation(generation, now_ms)?;
        let mut quotes = Vec::with_capacity(request.origins.len());
        let second = road_request(request.pickup, request.destination, request.avoid_tolls);
        for origin in request.origins {
            self.validate_coordinate(origin)?;
            let first = road_request(origin, request.pickup, request.avoid_tolls);
            match self
                .router
                .route_pair(first, second, LIMITS, evaluation.overlay.as_ref())
            {
                Ok((a, b)) => {
                    if !guard(
                        a.origin_snap.coordinate,
                        a.destination_snap.coordinate,
                        b.origin_snap.coordinate,
                    ) {
                        quotes.push(None);
                        continue;
                    }
                    let a = leg(a, evaluation.overlay.as_ref(), now_ms)?;
                    let b = leg(b, evaluation.overlay.as_ref(), a.estimated_arrival_at_ms)?;
                    quotes.push(Some(PickupQuote {
                        pickup_seconds: a.driving_seconds,
                        pickup_distance_m: a.route.distance_m,
                        passenger_seconds: b.driving_seconds,
                        passenger_distance_m: b.route.distance_m,
                        pickup_basis: a.coverage.basis,
                        passenger_basis: b.coverage.basis,
                    }));
                }
                Err(RouteError::NoSnap(_) | RouteError::NoRoute) => quotes.push(None),
                Err(error) => return Err(error.into()),
            }
        }
        Ok(PickupBatch {
            context: evaluation.context,
            quotes,
        })
    }

    pub fn ride(
        &self,
        request: RideEtaRequest,
        location: Option<Location>,
        generation: Option<SnapshotSlice>,
        now_ms: i64,
    ) -> Result<RideEta, EtaError> {
        self.ride_impl(request, None, location, generation, now_ms)
            .map_err(Into::into)
    }

    /// Continuous driver → pickup → drop-off on one traffic generation.
    /// Never retry with coordinate-only routing after a failed directed match.
    pub fn directed_ride(
        &self,
        request: RideEtaRequest,
        stops: DirectedStops<'_>,
        driver: MatchedDriver<'_>,
        location: Option<Location>,
        generation: Option<SnapshotSlice>,
        now_ms: i64,
    ) -> Result<RideEta, RouteEtaError> {
        self.ride_impl(request, Some((stops, driver)), location, generation, now_ms)
    }

    fn ride_impl(
        &self,
        request: RideEtaRequest,
        directed: Option<(DirectedStops<'_>, MatchedDriver<'_>)>,
        location: Option<Location>,
        generation: Option<SnapshotSlice>,
        now_ms: i64,
    ) -> Result<RideEta, RouteEtaError> {
        self.validate_ride(&request)?;
        let location = location.ok_or(EtaError::VehicleUnavailable)?;
        let r = &location.record;
        let age = self
            .fix_age(request.vehicle_id, &location, now_ms)
            .map_err(|_| EtaError::VehicleUnavailable)?;
        if let Some((_, driver)) = directed {
            if age >= FRESH_MS {
                return Err(EtaError::VehicleUnavailable.into());
            }
            self.validate_sha(driver.graph_sha256)?;
            fleet::validate_match(&location, driver).map_err(|_| EtaError::VehicleUnavailable)?;
        }
        let evaluation = self.evaluation(generation, now_ms)?;
        let (a, b) = if let Some((stops, driver)) = directed {
            let journey = self.directed_legs(
                stops,
                Some((driver, r.fix.coordinate)),
                request.pickup,
                request.destination,
                request.avoid_tolls,
                &evaluation,
            )?;
            (journey.approach.ok_or(EtaError::Internal)?, journey.trip)
        } else {
            let a = road_request(r.fix.coordinate, request.pickup, request.avoid_tolls);
            let b = road_request(request.pickup, request.destination, request.avoid_tolls);
            self.router
                .route_pair(a, b, LIMITS, evaluation.overlay.as_ref())?
        };
        let pickup = leg(a, evaluation.overlay.as_ref(), now_ms)?;
        let depart = arrival(
            pickup.estimated_arrival_at_ms,
            u64::from(request.pickup_wait_seconds),
        )?;
        let passenger = leg(b, evaluation.overlay.as_ref(), depart)?;
        let total_elapsed_seconds = pickup
            .driving_seconds
            .checked_add(u64::from(request.pickup_wait_seconds))
            .and_then(|n| n.checked_add(passenger.driving_seconds))
            .ok_or(EtaError::Internal)?;
        Ok(RideEta {
            context: evaluation.context,
            vehicle_id: request.vehicle_id,
            vehicle_fix_recorded_at_ms: r.fix.recorded_at_ms,
            vehicle_fix_age_ms: age,
            vehicle_fix_accuracy_m: r.fix.accuracy_m,
            pickup,
            passenger,
            pickup_wait_seconds: request.pickup_wait_seconds,
            total_elapsed_seconds,
        })
    }
}
fn road_request(origin: Coordinate, destination: Coordinate, avoid_tolls: bool) -> RouteRequest {
    RouteRequest {
        origin,
        destination,
        options: RouteOptions {
            avoid_tolls,
            snap_radius_m: 50.,
            snap_slack_m: Some(3.),
            ..RouteOptions::default()
        },
    }
}
fn seconds(value: f64) -> Result<u64, EtaError> {
    if !value.is_finite() || !(0.0..=(i64::MAX / 1000) as f64).contains(&value) {
        return Err(EtaError::Internal);
    }
    Ok(value.ceil() as u64)
}
fn arrival(depart: i64, seconds: u64) -> Result<i64, EtaError> {
    let ms = i64::try_from(seconds)
        .ok()
        .and_then(|v| v.checked_mul(1000))
        .ok_or(EtaError::Internal)?;
    depart.checked_add(ms).ok_or(EtaError::Internal)
}
fn basis(distance_m: f64, observed_segments: usize, total_segments: usize) -> EstimateBasis {
    if distance_m == 0.0 {
        EstimateBasis::NoRoadTravel
    } else if observed_segments == 0 {
        EstimateBasis::StaticBaseline
    } else if observed_segments == total_segments {
        EstimateBasis::FleetProbes
    } else {
        EstimateBasis::Mixed
    }
}
fn leg(route: Route, overlay: Option<&SpeedOverlay>, depart: i64) -> Result<LegEstimate, EtaError> {
    let mut observed_segments = 0;
    let mut observed_distance = 0.0;
    for s in &route.segments {
        if overlay.and_then(|o| o.speed(s.edge_id)).is_some() {
            observed_segments += 1;
            observed_distance += s.distance_m;
        }
    }
    let total_segments = route.segments.len();
    let ratio =
        (route.distance_m > 0.0).then(|| (observed_distance / route.distance_m).clamp(0.0, 1.0));
    let basis = basis(route.distance_m, observed_segments, total_segments);
    let driving_seconds = seconds(route.estimated_duration_s)?;
    let baseline_driving_seconds = seconds(route.baseline_duration_s)?;
    Ok(LegEstimate {
        coverage: Coverage {
            basis,
            observed_distance_m: observed_distance,
            observed_distance_ratio: ratio,
            observed_segments,
            total_segments,
        },
        estimated_departure_at_ms: depart,
        estimated_arrival_at_ms: arrival(depart, driving_seconds)?,
        slowdown_seconds: (route.estimated_duration_s - route.baseline_duration_s).max(0.0),
        driving_seconds,
        baseline_driving_seconds,
        route,
    })
}
