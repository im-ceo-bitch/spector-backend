//! Hybrid supply registry, expiring availability sessions and GPS-aware candidate
//! selection. A candidate is not a reservation, legal certification or trip.
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use spector_core::TenantId;
use spector_telemetry::{Coordinate, NearbyQuery, FRESH_MS, MAX_NEARBY_CANDIDATES};
use thiserror::Error;
use uuid::Uuid;

pub const SCHEMA: u32 = 1;
pub const LEASE_MS: i64 = 120_000;
pub const MAX_FIX_ACCURACY_M: f64 = 25.;
pub const MAX_SEATS: u8 = 15;
pub const MAX_PAGE: u32 = 100;

#[derive(Debug, Error)]
pub enum FleetError {
    #[error("{0}")]
    Invalid(&'static str),
    #[error("fleet record not found")]
    NotFound,
    #[error("fleet identity, active session or revision conflict")]
    Conflict,
    #[error("provider, driver or vehicle is disabled")]
    Disabled,
    #[error("availability session has expired or is closed")]
    Inactive,
    #[error("fleet candidate budget exceeded; use a smaller search area")]
    Budget,
    #[error("fleet storage unavailable")]
    Unavailable,
    #[error("fleet invariant violated")]
    Internal,
}
macro_rules! string_enum {
    ($name:ident { $($variant:ident => $value:literal),+ $(,)? }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
        pub enum $name {
            $(#[serde(rename = $value)] $variant,)+
        }
        impl $name {
            pub const fn as_str(self) -> &'static str { match self { $(Self::$variant => $value,)+ } }
            pub fn parse(value: &str) -> Result<Self,FleetError> {
                match value { $($value => Ok(Self::$variant),)+ _ => Err(FleetError::Internal) }
            }
        }
    };
}
string_enum!(RegistryKind { Provider => "provider", Driver => "driver", Vehicle => "vehicle" });
string_enum!(ProviderKind { Owned => "owned", Partner => "partner", Independent => "independent" });
string_enum!(ServiceClass { Economy => "economy", Comfort => "comfort", Business => "business", Xl => "xl", Premium => "premium" });
string_enum!(SessionState { Available => "available", Paused => "paused", Closed => "closed" });
string_enum!(SessionAction { Heartbeat => "heartbeat", Pause => "pause", Resume => "resume", Close => "close" });
string_enum!(CloseReason { Operator => "operator", LeaseExpired => "lease_expired", ProviderDisabled => "provider_disabled", DriverDisabled => "driver_disabled", VehicleDisabled => "vehicle_disabled" });

mod hybrid;
pub use hybrid::*;

pub fn valid_id(id: Uuid) -> Result<(), FleetError> {
    if id.is_nil() {
        Err(FleetError::Invalid("ID must not be nil"))
    } else {
        Ok(())
    }
}
fn valid_ref(value: &str) -> bool {
    (1..=80).contains(&value.len())
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.' | b':'))
}
fn valid_label(value: &str) -> bool {
    !value.trim().is_empty() && value.len() <= 240 && !value.chars().any(char::is_control)
}
/// Immutable operator-supplied identities; registrations are disabled until
/// explicitly enabled. External references are opaque, tenant-unique per kind.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Registration {
    Provider {
        id: Uuid,
        external_ref: String,
        label: String,
        provider_kind: ProviderKind,
    },
    Driver {
        id: Uuid,
        fleet_id: Uuid,
        external_ref: String,
    },
    Vehicle {
        id: Uuid,
        fleet_id: Uuid,
        external_ref: String,
        service_class: ServiceClass,
        passenger_seats: u8,
        #[serde(default)]
        wheelchair_accessible: bool,
    },
}
impl Registration {
    pub fn id(&self) -> Uuid {
        match self {
            Self::Provider { id, .. } | Self::Driver { id, .. } | Self::Vehicle { id, .. } => *id,
        }
    }
    pub fn fleet_id(&self) -> Uuid {
        match self {
            Self::Provider { id, .. } => *id,
            Self::Driver { fleet_id, .. } | Self::Vehicle { fleet_id, .. } => *fleet_id,
        }
    }
    pub fn kind(&self) -> RegistryKind {
        match self {
            Self::Provider { .. } => RegistryKind::Provider,
            Self::Driver { .. } => RegistryKind::Driver,
            Self::Vehicle { .. } => RegistryKind::Vehicle,
        }
    }
    pub fn external_ref(&self) -> &str {
        match self {
            Self::Provider { external_ref, .. }
            | Self::Driver { external_ref, .. }
            | Self::Vehicle { external_ref, .. } => external_ref,
        }
    }
    pub fn validate(&self) -> Result<(), FleetError> {
        valid_id(self.id())?;
        valid_id(self.fleet_id())?;
        if !valid_ref(self.external_ref())
            || (self.kind() != RegistryKind::Provider && self.id() == self.fleet_id())
        {
            return Err(FleetError::Invalid(
                "invalid external reference or registry identity",
            ));
        }
        match self {
            Self::Provider { label, .. } if !valid_label(label) => {
                Err(FleetError::Invalid("invalid provider label"))
            }
            Self::Vehicle {
                passenger_seats, ..
            } if !(1..=MAX_SEATS).contains(passenger_seats) => {
                Err(FleetError::Invalid("passenger seats must be 1..15"))
            }
            _ => Ok(()),
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RegistryEntry {
    pub registration: Registration,
    pub enabled: bool,
    pub revision: i64,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}
#[derive(Debug, Clone, Serialize)]
pub struct Mutation<T> {
    pub item: T,
    pub created: bool,
}
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StatusChange {
    pub expected_revision: i64,
    pub enabled: bool,
}
impl StatusChange {
    pub fn validate(self) -> Result<Self, FleetError> {
        if self.expected_revision < 1 {
            Err(FleetError::Invalid("revision must be positive"))
        } else {
            Ok(self)
        }
    }
}
fn page_limit() -> u32 {
    50
}
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegistryQuery {
    pub kind: RegistryKind,
    pub fleet_id: Option<Uuid>,
    pub after_id: Option<Uuid>,
    #[serde(default = "page_limit")]
    pub limit: u32,
}
impl RegistryQuery {
    pub fn validate(self) -> Result<Self, FleetError> {
        validate_page(self.fleet_id, self.after_id, self.limit)?;
        Ok(self)
    }
}
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionQuery {
    pub fleet_id: Option<Uuid>,
    pub after_id: Option<Uuid>,
    #[serde(default)]
    pub open_only: bool,
    #[serde(default = "page_limit")]
    pub limit: u32,
}
impl SessionQuery {
    pub fn validate(self) -> Result<Self, FleetError> {
        validate_page(self.fleet_id, self.after_id, self.limit)?;
        Ok(self)
    }
}
fn validate_page(fleet: Option<Uuid>, after: Option<Uuid>, limit: u32) -> Result<(), FleetError> {
    if let Some(id) = fleet {
        valid_id(id)?;
    }
    if let Some(id) = after {
        valid_id(id)?;
    }
    if !(1..=MAX_PAGE).contains(&limit) {
        return Err(FleetError::Invalid("page limit must be 1..100"));
    }
    Ok(())
}
#[derive(Debug, Clone, Serialize)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub next_after_id: Option<Uuid>,
    pub has_more: bool,
}
pub fn page<T>(mut items: Vec<T>, limit: u32, id: impl Fn(&T) -> Uuid) -> Page<T> {
    let has_more = items.len() > limit as usize;
    items.truncate(limit as usize);
    let next_after_id = if has_more { items.last().map(id) } else { None };
    Page {
        items,
        next_after_id,
        has_more,
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpenSession {
    pub id: Uuid,
    pub fleet_id: Uuid,
    pub driver_id: Uuid,
    pub vehicle_id: Uuid,
}
impl OpenSession {
    pub fn validate(self) -> Result<Self, FleetError> {
        for id in [self.id, self.fleet_id, self.driver_id, self.vehicle_id] {
            valid_id(id)?;
        }
        if self.fleet_id == self.driver_id
            || self.fleet_id == self.vehicle_id
            || self.driver_id == self.vehicle_id
        {
            return Err(FleetError::Invalid(
                "fleet, driver and vehicle must be distinct",
            ));
        }
        Ok(self)
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Session {
    pub identity: OpenSession,
    pub state: SessionState,
    pub revision: i64,
    pub opened_at_ms: i64,
    pub updated_at_ms: i64,
    pub lease_until_ms: i64,
    pub closed_at_ms: Option<i64>,
    pub close_reason: Option<CloseReason>,
}
impl Session {
    pub fn new(identity: OpenSession, now: i64) -> Result<Self, FleetError> {
        identity.validate()?;
        if now <= 0 {
            return Err(FleetError::Internal);
        }
        Ok(Self {
            identity,
            state: SessionState::Available,
            revision: 1,
            opened_at_ms: now,
            updated_at_ms: now,
            lease_until_ms: now.checked_add(LEASE_MS).ok_or(FleetError::Internal)?,
            closed_at_ms: None,
            close_reason: None,
        })
    }
    pub fn is_available(&self, now: i64) -> bool {
        self.state == SessionState::Available
            && self.updated_at_ms <= now
            && now < self.lease_until_ms
    }
    /// Pure state transition; DB adapter locks the parents and session before
    /// evaluating the database clock. No resurrection of an expired lease.
    pub fn transition(
        &self,
        command: SessionCommand,
        now: i64,
        parents_enabled: bool,
    ) -> Result<Self, FleetError> {
        command.validate()?;
        if command.expected_revision != self.revision {
            return Err(FleetError::Conflict);
        }
        if now < self.updated_at_ms {
            return Err(FleetError::Internal);
        }
        if self.state == SessionState::Closed {
            if command.action == SessionAction::Close {
                return Ok(self.clone());
            }
            return Err(FleetError::Inactive);
        }
        let mut next = self.clone();
        if command.action == SessionAction::Close {
            next.state = SessionState::Closed;
            next.closed_at_ms = Some(now);
            next.close_reason = Some(CloseReason::Operator);
        } else {
            if now >= self.lease_until_ms {
                return Err(FleetError::Inactive);
            }
            if !parents_enabled {
                return Err(FleetError::Disabled);
            }
            next.state = match command.action {
                SessionAction::Heartbeat => self.state,
                SessionAction::Pause => SessionState::Paused,
                SessionAction::Resume => SessionState::Available,
                SessionAction::Close => unreachable!(),
            };
            next.lease_until_ms = now.checked_add(LEASE_MS).ok_or(FleetError::Internal)?;
        }
        next.revision = self.revision.checked_add(1).ok_or(FleetError::Internal)?;
        next.updated_at_ms = now;
        Ok(next)
    }
}
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionCommand {
    pub expected_revision: i64,
    pub action: SessionAction,
}
impl SessionCommand {
    pub fn validate(self) -> Result<Self, FleetError> {
        if self.expected_revision < 1 {
            Err(FleetError::Invalid("revision must be positive"))
        } else {
            Ok(self)
        }
    }
}
fn one_seat() -> u8 {
    1
}
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CandidateQuery {
    pub lon: f64,
    pub lat: f64,
    pub radius_m: f64,
    pub fleet_id: Option<Uuid>,
    pub provider_kind: Option<ProviderKind>,
    pub service_class: Option<ServiceClass>,
    #[serde(default = "one_seat")]
    pub min_seats: u8,
    #[serde(default)]
    pub require_wheelchair_accessible: bool,
    #[serde(default = "page_limit")]
    pub limit: u32,
}
impl CandidateQuery {
    pub fn nearby(self) -> NearbyQuery {
        NearbyQuery {
            lon: self.lon,
            lat: self.lat,
            radius_m: self.radius_m,
            max_age_seconds: (FRESH_MS / 1000) as u32,
            limit: self.limit,
        }
    }
    pub fn validate(self) -> Result<Self, FleetError> {
        self.nearby()
            .validate()
            .map_err(|_| FleetError::Invalid("invalid Saudi coordinate, radius or limit"))?;
        if let Some(id) = self.fleet_id {
            valid_id(id)?;
        }
        if !(1..=MAX_SEATS).contains(&self.min_seats) {
            return Err(FleetError::Invalid("minimum seats must be 1..15"));
        }
        Ok(self)
    }
}
/// Trusted adapter projection. Tenant identity is already constrained by SQL.
#[derive(Debug, Clone)]
pub struct CandidateInput {
    pub session: Session,
    pub provider_kind: ProviderKind,
    pub service_class: ServiceClass,
    pub passenger_seats: u8,
    pub wheelchair_accessible: bool,
    pub coordinate: Coordinate,
    pub recorded_at_ms: i64,
    pub received_at_ms: i64,
    pub accuracy_m: f64,
}
#[derive(Debug, Clone, Serialize)]
pub struct Candidate {
    pub session_id: Uuid,
    pub session_revision: i64,
    pub fleet_id: Uuid,
    pub driver_id: Uuid,
    pub vehicle_id: Uuid,
    pub provider_kind: ProviderKind,
    pub service_class: ServiceClass,
    pub passenger_seats: u8,
    pub wheelchair_accessible: bool,
    pub lease_until_ms: i64,
    pub coordinate: Coordinate,
    pub fix_recorded_at_ms: i64,
    pub fix_age_ms: i64,
    pub accuracy_m: f64,
    pub distance_m: f64,
}
#[derive(Debug, Clone, Serialize)]
pub struct CandidateResult {
    pub schema_version: u32,
    pub evaluated_at_ms: i64,
    pub candidates: Vec<Candidate>,
}
/// Exact WGS84 distance via the established GeoRust Coordinate implementation.
/// Never approximate road ETA or claim a result is a reserved vehicle.
pub fn rank_candidates(
    query: CandidateQuery,
    now: i64,
    rows: Vec<CandidateInput>,
) -> Result<CandidateResult, FleetError> {
    let mut result = census_candidates(query, now, rows)?;
    result.candidates.truncate(query.limit as usize);
    Ok(result)
}

/// Complete bounded qualified supply census for trusted internal analytics.
/// The normal API still paginates to its requested limit; census never silently truncates.
pub fn census_candidates(
    query: CandidateQuery,
    now: i64,
    rows: Vec<CandidateInput>,
) -> Result<CandidateResult, FleetError> {
    let q = query.validate()?;
    if now <= 0 {
        return Err(FleetError::Internal);
    }
    if rows.len() > MAX_NEARBY_CANDIDATES {
        return Err(FleetError::Budget);
    }
    let mut candidates = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for row in rows {
        let s = &row.session;
        if !s.is_available(now)
            || q.fleet_id.is_some_and(|id| id != s.identity.fleet_id)
            || q.provider_kind.is_some_and(|k| k != row.provider_kind)
            || q.service_class.is_some_and(|k| k != row.service_class)
            || row.passenger_seats < q.min_seats
            || (q.require_wheelchair_accessible && !row.wheelchair_accessible)
        {
            continue;
        }
        let Some(age) = now.checked_sub(row.recorded_at_ms) else {
            continue;
        };
        if row.recorded_at_ms <= 0
            || !(0..=FRESH_MS).contains(&age)
            || !(1..=now).contains(&row.received_at_ms)
            || !row.accuracy_m.is_finite()
            || !(0.01..=MAX_FIX_ACCURACY_M).contains(&row.accuracy_m)
            || row.coordinate.validate().is_err()
            || !row.coordinate.in_saudi_envelope()
        {
            continue;
        }
        let distance_m = q.nearby().coordinate().distance_m(row.coordinate);
        if distance_m > q.radius_m {
            continue;
        }
        if !seen.insert(s.identity.vehicle_id) {
            return Err(FleetError::Internal);
        }
        candidates.push(Candidate {
            session_id: s.identity.id,
            session_revision: s.revision,
            fleet_id: s.identity.fleet_id,
            driver_id: s.identity.driver_id,
            vehicle_id: s.identity.vehicle_id,
            provider_kind: row.provider_kind,
            service_class: row.service_class,
            passenger_seats: row.passenger_seats,
            wheelchair_accessible: row.wheelchair_accessible,
            lease_until_ms: s.lease_until_ms,
            coordinate: row.coordinate,
            fix_recorded_at_ms: row.recorded_at_ms,
            fix_age_ms: age,
            accuracy_m: row.accuracy_m,
            distance_m,
        });
    }
    candidates.sort_by(|a, b| {
        a.distance_m
            .total_cmp(&b.distance_m)
            .then(a.vehicle_id.cmp(&b.vehicle_id))
    });
    Ok(CandidateResult {
        schema_version: SCHEMA,
        evaluated_at_ms: now,
        candidates,
    })
}

#[async_trait]
pub trait FleetStore: Send + Sync + 'static {
    async fn register(
        &self,
        tenant: TenantId,
        registration: Registration,
    ) -> Result<Mutation<RegistryEntry>, FleetError>;
    async fn registry_get(
        &self,
        tenant: TenantId,
        kind: RegistryKind,
        id: Uuid,
    ) -> Result<RegistryEntry, FleetError>;
    async fn registry_list(
        &self,
        tenant: TenantId,
        query: RegistryQuery,
    ) -> Result<Page<RegistryEntry>, FleetError>;
    async fn set_status(
        &self,
        tenant: TenantId,
        kind: RegistryKind,
        id: Uuid,
        change: StatusChange,
    ) -> Result<RegistryEntry, FleetError>;
    async fn open_session(
        &self,
        tenant: TenantId,
        request: OpenSession,
    ) -> Result<Mutation<Session>, FleetError>;
    async fn session_get(&self, tenant: TenantId, id: Uuid) -> Result<Session, FleetError>;
    async fn session_list(
        &self,
        tenant: TenantId,
        query: SessionQuery,
    ) -> Result<Page<Session>, FleetError>;
    async fn session_transition(
        &self,
        tenant: TenantId,
        id: Uuid,
        command: SessionCommand,
    ) -> Result<Session, FleetError>;
    async fn candidates(
        &self,
        tenant: TenantId,
        query: CandidateQuery,
    ) -> Result<CandidateResult, FleetError>;
    async fn channel_event(
        &self,
        tenant: TenantId,
        session_id: Uuid,
        event: ChannelEvent,
    ) -> Result<Mutation<ChannelSnapshot>, FleetError>;
    async fn availability(
        &self,
        tenant: TenantId,
        session_id: Uuid,
    ) -> Result<AvailabilityView, FleetError>;
    async fn fleet_ready(&self) -> Result<(), FleetError>;
}
