//! Operator-approved airport queues and directed regional trip planning.
//! Spatial and routing evidence reuse the existing fleet, dispatch and ETA engines.
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use spector_core::{RuntimeMode, TenantId};
use spector_dispatch::{DispatchError, DispatchRequest, Plan};
use spector_eta::{EtaError, RouteEta, RouteEtaRequest};
use spector_fleet::{Candidate, CandidateQuery, CandidateResult, FleetError, ServiceClass};
use spector_telemetry::Coordinate;
use spector_trip::{Trip, TripError, TripState};
use thiserror::Error;
use uuid::Uuid;

pub const SCHEMA: u32 = 1;
pub const MAX_QUEUE_CAPACITY: u32 = 500;
const MAX_POLICY_MS: i64 = 366 * 24 * 60 * 60 * 1000;

#[derive(Debug, Error)]
pub enum MobilityError {
    #[error("{0}")]
    Invalid(&'static str),
    #[error("mobility policy, ticket or trip not found")]
    NotFound,
    #[error("policy, ticket, trip revision or operation ID conflict")]
    Conflict,
    #[error("policy inactive or not approved for this deployment")]
    Inactive,
    #[error("queue capacity reached")]
    Full,
    #[error("queue head, vehicle availability or GPS changed; retry or resolve head")]
    SupplyChanged,
    #[error("no eligible road route within policy limits")]
    NoRoute,
    #[error("mobility storage or compute unavailable")]
    Unavailable,
    #[error("mobility invariant violated")]
    Internal,
}
impl From<TripError> for MobilityError {
    fn from(e: TripError) -> Self {
        match e {
            TripError::Invalid(s) => Self::Invalid(s),
            TripError::NotFound => Self::NotFound,
            TripError::Conflict | TripError::IllegalTransition => Self::Conflict,
            TripError::SupplyUnavailable => Self::SupplyChanged,
            TripError::Unavailable => Self::Unavailable,
            TripError::Internal => Self::Internal,
        }
    }
}
impl From<FleetError> for MobilityError {
    fn from(e: FleetError) -> Self {
        match e {
            FleetError::Invalid(s) => Self::Invalid(s),
            FleetError::NotFound
            | FleetError::Conflict
            | FleetError::Inactive
            | FleetError::Disabled => Self::SupplyChanged,
            FleetError::Unavailable | FleetError::Budget => Self::Unavailable,
            FleetError::Internal => Self::Internal,
        }
    }
}
impl From<DispatchError> for MobilityError {
    fn from(e: DispatchError) -> Self {
        match e {
            DispatchError::Invalid(s) => Self::Invalid(s),
            DispatchError::NotFound => Self::NotFound,
            DispatchError::Conflict => Self::Conflict,
            DispatchError::SupplyChanged => Self::SupplyChanged,
            DispatchError::Unavailable => Self::Unavailable,
            DispatchError::Internal => Self::Internal,
        }
    }
}
impl From<EtaError> for MobilityError {
    fn from(e: EtaError) -> Self {
        match e {
            EtaError::Invalid(s) => Self::Invalid(s),
            EtaError::NoRoute => Self::NoRoute,
            EtaError::VehicleUnavailable => Self::SupplyChanged,
            EtaError::Budget => Self::Unavailable,
            EtaError::Internal => Self::Internal,
        }
    }
}
fn token(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 80
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.:-".contains(&b))
}
fn label(s: &str) -> bool {
    !s.trim().is_empty() && s.len() <= 160 && !s.chars().any(char::is_control)
}
pub fn valid_id(id: Uuid) -> Result<(), MobilityError> {
    if id.is_nil() {
        Err(MobilityError::Invalid("nil identifier"))
    } else {
        Ok(())
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Synthetic,
    OperatorApproved,
}
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Zone {
    pub center: Coordinate,
    pub radius_m: u32,
}
impl Zone {
    fn validate(&self, max: u32) -> Result<(), MobilityError> {
        if self.center.validate().is_err()
            || !self.center.in_saudi_envelope()
            || !(10..=max).contains(&self.radius_m)
        {
            return Err(MobilityError::Invalid(
                "invalid Saudi zone center or radius",
            ));
        }
        Ok(())
    }
    pub fn contains(&self, p: Coordinate) -> bool {
        p.validate().is_ok()
            && p.in_saudi_envelope()
            && self.center.distance_m(p) <= f64::from(self.radius_m)
    }
    /// Admission requires the entire stated GPS accuracy radius to fit in the
    /// operator-approved staging circle. This is not certified positioning.
    pub fn admits_fix(&self, p: Coordinate, accuracy: f64) -> bool {
        self.contains(p)
            && accuracy.is_finite()
            && accuracy > 0.
            && self.center.distance_m(p) + accuracy <= f64::from(self.radius_m)
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AirportQueue {
    pub airport_iata: String,
    pub terminal: String,
    pub pickup: Zone,
    pub staging: Zone,
    pub fleet_ids: Vec<Uuid>,
    pub service_class: ServiceClass,
    pub capacity: u32,
    pub ticket_ttl_seconds: u32,
    pub max_pickup_radius_m: u32,
    pub max_pickup_seconds: u32,
    pub avoid_tolls: bool,
}
impl AirportQueue {
    fn validate(&self) -> Result<(), MobilityError> {
        self.pickup.validate(5000)?;
        self.staging.validate(5000)?;
        if self.airport_iata.len() != 3
            || !self.airport_iata.bytes().all(|b| b.is_ascii_uppercase())
            || !label(&self.terminal)
            || !(1..=32).contains(&self.fleet_ids.len())
            || self
                .fleet_ids
                .iter()
                .enumerate()
                .any(|(i, id)| id.is_nil() || self.fleet_ids[..i].contains(id))
            || !(1..=MAX_QUEUE_CAPACITY).contains(&self.capacity)
            || !(60..=3600).contains(&self.ticket_ttl_seconds)
            || !(1..=10000).contains(&self.max_pickup_radius_m)
            || !(1..=1800).contains(&self.max_pickup_seconds)
            || self.pickup.center.distance_m(self.staging.center)
                + f64::from(self.pickup.radius_m)
                + f64::from(self.staging.radius_m)
                > f64::from(self.max_pickup_radius_m)
        {
            return Err(MobilityError::Invalid(
                "invalid airport, fleet allowlist, staging distance, capacity or queue limit",
            ));
        }
        Ok(())
    }
    pub fn staging_query(&self) -> CandidateQuery {
        CandidateQuery {
            lon: self.staging.center.lon,
            lat: self.staging.center.lat,
            radius_m: f64::from(self.staging.radius_m),
            fleet_id: None,
            provider_kind: None,
            service_class: Some(self.service_class),
            min_seats: 1,
            require_wheelchair_accessible: false,
            limit: 1,
        }
    }
    pub fn admits(&self, c: &Candidate) -> bool {
        self.fleet_ids.contains(&c.fleet_id)
            && c.service_class == self.service_class
            && self.staging.admits_fix(c.coordinate, c.accuracy_m)
    }
    pub fn admits_road_pair(
        &self,
        staging: Coordinate,
        pickup_arrival: Coordinate,
        pickup_departure: Coordinate,
    ) -> bool {
        self.staging.contains(staging)
            && self.pickup.contains(pickup_arrival)
            && self.pickup.contains(pickup_departure)
    }
    pub fn validate_trip(&self, trip: &Trip) -> Result<(), MobilityError> {
        if trip.state != TripState::Requested {
            return Err(MobilityError::Conflict);
        }
        if trip.request.service_class != self.service_class
            || !self.pickup.contains(trip.request.pickup)
        {
            return Err(MobilityError::Invalid(
                "trip pickup or service class outside airport policy",
            ));
        }
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegionalCorridor {
    pub origin_label: String,
    pub destination_label: String,
    pub origin: Zone,
    pub destination: Zone,
    pub service_classes: Vec<ServiceClass>,
    pub max_distance_m: u32,
    pub max_driving_seconds: u32,
    pub avoid_tolls: bool,
}
impl RegionalCorridor {
    fn validate(&self) -> Result<(), MobilityError> {
        self.origin.validate(50_000)?;
        self.destination.validate(50_000)?;
        if !label(&self.origin_label)
            || !label(&self.destination_label)
            || self.origin_label == self.destination_label
            || self.origin.center.distance_m(self.destination.center)
                <= f64::from(self.origin.radius_m) + f64::from(self.destination.radius_m)
            || !(1..=5).contains(&self.service_classes.len())
            || self
                .service_classes
                .iter()
                .enumerate()
                .any(|(i, c)| self.service_classes[..i].contains(c))
            || !(1000..=2_000_000).contains(&self.max_distance_m)
            || !(60..=86_400).contains(&self.max_driving_seconds)
        {
            return Err(MobilityError::Invalid(
                "invalid directed corridor, overlapping endpoints, classes or route limits",
            ));
        }
        Ok(())
    }
    pub fn route_request(
        &self,
        trip: &Trip,
        graph: String,
    ) -> Result<RouteEtaRequest, MobilityError> {
        if trip.state != TripState::Requested {
            return Err(MobilityError::Conflict);
        }
        if !self.service_classes.contains(&trip.request.service_class)
            || !self.origin.contains(trip.request.pickup)
            || !self.destination.contains(trip.request.dropoff)
        {
            return Err(MobilityError::Invalid(
                "trip does not match directed regional corridor",
            ));
        }
        Ok(RouteEtaRequest {
            graph_sha256: graph,
            origin: trip.request.pickup,
            destination: trip.request.dropoff,
            avoid_tolls: self.avoid_tolls,
        })
    }
    pub fn validate_route(&self, eta: &RouteEta) -> Result<(), MobilityError> {
        if !self.origin.contains(eta.leg.route.origin_snap.coordinate)
            || !self
                .destination
                .contains(eta.leg.route.destination_snap.coordinate)
            || !eta.leg.route.distance_m.is_finite()
            || eta.leg.route.distance_m <= 0.
            || eta.leg.route.distance_m > f64::from(self.max_distance_m)
            || eta.leg.driving_seconds > u64::from(self.max_driving_seconds)
            || (self.avoid_tolls && eta.leg.route.uses_toll_road)
        {
            return Err(MobilityError::NoRoute);
        }
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Service {
    AirportQueue(AirportQueue),
    RegionalCorridor(RegionalCorridor),
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub id: Uuid,
    pub code: String,
    pub version: i64,
    pub graph_sha256: String,
    pub source: Source,
    pub approval_ref: String,
    pub valid_from_ms: i64,
    pub valid_until_ms: i64,
    pub service: Service,
}
impl Policy {
    pub fn validate(&self) -> Result<(), MobilityError> {
        valid_id(self.id)?;
        if !token(&self.code)
            || !token(&self.approval_ref)
            || self.version < 1
            || self.valid_from_ms <= 0
            || self
                .valid_until_ms
                .checked_sub(self.valid_from_ms)
                .is_none_or(|v| !(1..=MAX_POLICY_MS).contains(&v))
            || self.graph_sha256.len() != 64
            || !self
                .graph_sha256
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(MobilityError::Invalid(
                "invalid policy reference, version, graph or validity",
            ));
        }
        match &self.service {
            Service::AirportQueue(a) => a.validate(),
            Service::RegionalCorridor(r) => r.validate(),
        }
    }
    pub fn allowed_mode(&self, mode: RuntimeMode) -> bool {
        matches!(
            (mode, self.source),
            (RuntimeMode::Sandbox, Source::Synthetic)
                | (RuntimeMode::Production, Source::OperatorApproved)
        )
    }
    pub fn airport(&self) -> Result<&AirportQueue, MobilityError> {
        match &self.service {
            Service::AirportQueue(a) => Ok(a),
            _ => Err(MobilityError::Invalid("not an airport queue policy")),
        }
    }
    pub fn corridor(&self) -> Result<&RegionalCorridor, MobilityError> {
        match &self.service {
            Service::RegionalCorridor(r) => Ok(r),
            _ => Err(MobilityError::Invalid("not a regional corridor policy")),
        }
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PolicyRecord {
    pub policy: Policy,
    pub published_at_ms: i64,
    pub retired_at_ms: Option<i64>,
}
impl PolicyRecord {
    pub fn active(&self, mode: RuntimeMode, now: i64) -> Result<(), MobilityError> {
        if self.retired_at_ms.is_some()
            || !self.policy.allowed_mode(mode)
            || now < self.policy.valid_from_ms
            || now >= self.policy.valid_until_ms
        {
            return Err(MobilityError::Inactive);
        }
        Ok(())
    }
}
#[derive(Debug, Clone, Serialize)]
pub struct PolicyPage {
    pub items: Vec<PolicyRecord>,
    pub next_after_id: Option<Uuid>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Outcome<T> {
    pub item: T,
    pub replayed: bool,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JoinRequest {
    pub ticket_id: Uuid,
    pub session_id: Uuid,
    pub expected_session_revision: i64,
}
impl JoinRequest {
    pub fn validate(&self) -> Result<(), MobilityError> {
        valid_id(self.ticket_id)?;
        valid_id(self.session_id)?;
        if self.expected_session_revision < 1 {
            return Err(MobilityError::Invalid("invalid session revision"));
        }
        Ok(())
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TicketState {
    Waiting,
    Withdrawn,
    Claimed,
    Expired,
}
impl TicketState {
    pub fn parse(s: &str) -> Result<Self, MobilityError> {
        match s {
            "waiting" => Ok(Self::Waiting),
            "withdrawn" => Ok(Self::Withdrawn),
            "claimed" => Ok(Self::Claimed),
            "expired" => Ok(Self::Expired),
            _ => Err(MobilityError::Internal),
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ticket {
    pub id: Uuid,
    pub policy_id: Uuid,
    pub session_id: Uuid,
    pub joined_at_ms: i64,
    pub expires_at_ms: i64,
    pub state: TicketState,
    pub updated_at_ms: i64,
    pub claimed_trip_id: Option<Uuid>,
}
#[derive(Debug, Clone, Serialize)]
pub struct QueueSnapshot {
    pub schema_version: u32,
    pub policy_id: Uuid,
    pub as_of_ms: i64,
    pub capacity: u32,
    /// Admitted, nonexpired tickets in FIFO order, not a promise of live supply.
    pub waiting: Vec<Ticket>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClaimRequest {
    pub claim_id: Uuid,
    pub expected_ticket_id: Uuid,
    pub trip_id: Uuid,
    pub expected_trip_revision: i64,
}
impl ClaimRequest {
    pub fn validate(&self) -> Result<(), MobilityError> {
        valid_id(self.claim_id)?;
        valid_id(self.expected_ticket_id)?;
        valid_id(self.trip_id)?;
        if self.expected_trip_revision < 1 {
            return Err(MobilityError::Invalid("invalid trip revision"));
        }
        Ok(())
    }
    pub fn dispatch_request(&self, p: &Policy) -> Result<DispatchRequest, MobilityError> {
        self.validate()?;
        let a = p.airport()?;
        Ok(DispatchRequest {
            dispatch_id: self.claim_id,
            expected_revision: self.expected_trip_revision,
            graph_sha256: p.graph_sha256.clone(),
            radius_m: a.max_pickup_radius_m,
            candidate_limit: 1,
            max_pickup_seconds: a.max_pickup_seconds,
            avoid_tolls: a.avoid_tolls,
        })
    }
}
/// Internal proof preparation only; clients cannot supply candidate or plan.
#[derive(Debug, Clone)]
pub struct ClaimContext {
    pub policy: PolicyRecord,
    pub ticket: Ticket,
    pub trip: Trip,
    pub candidates: CandidateResult,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClaimDecision {
    pub schema_version: u32,
    pub policy_id: Uuid,
    pub request: ClaimRequest,
    pub ticket: Ticket,
    pub trip: Trip,
    pub plan: Plan,
    pub committed_at_ms: i64,
}
#[derive(Debug, Clone, Serialize)]
pub struct RegionalPreview {
    pub schema_version: u32,
    pub runtime_mode: RuntimeMode,
    pub policy_id: Uuid,
    pub trip_id: Uuid,
    pub trip_revision: i64,
    pub origin_label: String,
    pub destination_label: String,
    pub eta: RouteEta,
    pub advisory_only: bool,
}
#[async_trait]
pub trait MobilityStore: Send + Sync + 'static {
    async fn mobility_publish(
        &self,
        t: TenantId,
        p: Policy,
    ) -> Result<Outcome<PolicyRecord>, MobilityError>;
    async fn mobility_policy(&self, t: TenantId, id: Uuid) -> Result<PolicyRecord, MobilityError>;
    async fn mobility_policies(
        &self,
        t: TenantId,
        after: Option<Uuid>,
        limit: u32,
    ) -> Result<PolicyPage, MobilityError>;
    async fn mobility_retire(
        &self,
        t: TenantId,
        id: Uuid,
    ) -> Result<Outcome<PolicyRecord>, MobilityError>;
    async fn mobility_join(
        &self,
        t: TenantId,
        id: Uuid,
        req: JoinRequest,
    ) -> Result<Outcome<Ticket>, MobilityError>;
    async fn mobility_withdraw(
        &self,
        t: TenantId,
        id: Uuid,
        ticket: Uuid,
    ) -> Result<Outcome<Ticket>, MobilityError>;
    async fn mobility_queue(&self, t: TenantId, id: Uuid) -> Result<QueueSnapshot, MobilityError>;
    async fn mobility_claim_lookup(
        &self,
        t: TenantId,
        id: Uuid,
        claim: Uuid,
    ) -> Result<Option<ClaimDecision>, MobilityError>;
    async fn mobility_prepare(
        &self,
        t: TenantId,
        id: Uuid,
        req: &ClaimRequest,
    ) -> Result<ClaimContext, MobilityError>;
    async fn mobility_commit(
        &self,
        t: TenantId,
        id: Uuid,
        req: &ClaimRequest,
        plan: &Plan,
    ) -> Result<Outcome<ClaimDecision>, MobilityError>;
    async fn mobility_ready(&self) -> Result<(), MobilityError>;
}
