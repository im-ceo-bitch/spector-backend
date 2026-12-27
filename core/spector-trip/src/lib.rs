//! Deterministic mobility lifecycle. Storage performs authenticated, atomic
//! supply claims and passes a trusted eligibility decision to this pure domain.
//! No simulated clock or event injection is accepted from the production API.
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use spector_core::TenantId;
use spector_fleet::{CandidateQuery, ServiceClass, MAX_SEATS};
use spector_telemetry::Coordinate;
use thiserror::Error;
use uuid::Uuid;

pub const MAX_PAGE: u32 = 100;
pub const SCHEMA: u32 = 1;

#[derive(Debug, Error)]
pub enum TripError {
    #[error("{0}")]
    Invalid(&'static str),
    #[error("trip or supply record not found")]
    NotFound,
    #[error("trip revision, idempotency or supply claim conflict")]
    Conflict,
    #[error("illegal trip lifecycle transition")]
    IllegalTransition,
    #[error("supply is no longer eligible")]
    SupplyUnavailable,
    #[error("trip repository unavailable")]
    Unavailable,
    #[error("trip invariant violated")]
    Internal,
}
macro_rules! string_enum {
    ($name:ident { $($variant:ident => $value:literal),+ $(,)? }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
        pub enum $name {
            $(#[serde(rename=$value)] $variant,)+
        }
        impl $name {
            pub const fn as_str(self)->&'static str { match self { $(Self::$variant=>$value,)+ } }
            pub fn parse(value:&str)->Result<Self,TripError> {
                match value { $($value=>Ok(Self::$variant),)+ _=>Err(TripError::Internal) }
            }
        }
    };
}
mod recovery;
pub mod rescue;
pub use recovery::*;
string_enum!(TripState {
    Requested=>"requested", Assigned=>"assigned", Accepted=>"accepted", Arrived=>"arrived",
    InProgress=>"in_progress", Completed=>"completed", Cancelled=>"cancelled", Aborted=>"aborted"
});
impl TripState {
    pub const fn active_claim(self) -> bool {
        matches!(
            self,
            Self::Assigned | Self::Accepted | Self::Arrived | Self::InProgress
        )
    }
    pub const fn terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Cancelled | Self::Aborted)
    }
}
string_enum!(CancellationReason {
    RiderCancelled=>"rider_cancelled", DriverUnavailable=>"driver_unavailable",
    NoSupply=>"no_supply", OperatorCancelled=>"operator_cancelled",
    SafetyConcern=>"safety_concern", ServiceInterrupted=>"service_interrupted"
});
string_enum!(ReleaseReason {
    DriverDeclined=>"driver_declined", DriverUnavailable=>"driver_unavailable",
    OperatorReassign=>"operator_reassign", SessionExpired=>"session_expired"
});
fn valid_id(id: Uuid) -> Result<(), TripError> {
    if id.is_nil() {
        Err(TripError::Invalid("ID must not be nil"))
    } else {
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewTrip {
    pub id: Uuid,
    /// Opaque operator reference, never a passenger name/phone.
    pub external_ref: String,
    pub pickup: Coordinate,
    pub dropoff: Coordinate,
    pub service_class: ServiceClass,
    pub passenger_count: u8,
    #[serde(default)]
    pub wheelchair_accessible: bool,
}
impl NewTrip {
    pub fn validate(&self) -> Result<(), TripError> {
        valid_id(self.id)?;
        if !(1..=80).contains(&self.external_ref.len())
            || !self
                .external_ref
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
        {
            return Err(TripError::Invalid("invalid external reference"));
        }
        if !(1..=MAX_SEATS).contains(&self.passenger_count) {
            return Err(TripError::Invalid("passenger count must be 1..15"));
        }
        if [self.pickup, self.dropoff]
            .iter()
            .any(|p| p.validate().is_err() || !p.in_saudi_envelope())
        {
            return Err(TripError::Invalid("invalid Saudi operational coordinate"));
        }
        Ok(())
    }
    pub fn eligibility_query(&self, radius_m: f64) -> CandidateQuery {
        CandidateQuery {
            lon: self.pickup.lon,
            lat: self.pickup.lat,
            radius_m,
            fleet_id: None,
            provider_kind: None,
            service_class: Some(self.service_class),
            min_seats: self.passenger_count,
            require_wheelchair_accessible: self.wheelchair_accessible,
            limit: 1,
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Assignment {
    pub session_id: Uuid,
    pub session_revision: i64,
    pub fleet_id: Uuid,
    pub driver_id: Uuid,
    pub vehicle_id: Uuid,
}
impl Assignment {
    fn validate(self) -> Result<(), TripError> {
        for id in [
            self.session_id,
            self.fleet_id,
            self.driver_id,
            self.vehicle_id,
        ] {
            valid_id(id)?;
        }
        if self.session_revision < 1
            || self.fleet_id == self.driver_id
            || self.fleet_id == self.vehicle_id
            || self.driver_id == self.vehicle_id
        {
            return Err(TripError::Invalid("invalid supply identity"));
        }
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    Assign {
        session_id: Uuid,
        expected_session_revision: i64,
        max_pickup_distance_m: f64,
    },
    Accept,
    Arrive,
    Start,
    Complete,
    Release {
        reason: ReleaseReason,
    },
    Cancel {
        reason: CancellationReason,
    },
    Abort {
        reason: CancellationReason,
    },
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Command {
    pub command_id: Uuid,
    pub expected_revision: i64,
    pub transition: Action,
}
impl Command {
    pub fn validate(&self) -> Result<(), TripError> {
        valid_id(self.command_id)?;
        if self.expected_revision < 1 {
            return Err(TripError::Invalid("revision must be positive"));
        }
        if let Action::Assign {
            session_id,
            expected_session_revision,
            max_pickup_distance_m,
        } = &self.transition
        {
            valid_id(*session_id)?;
            if *expected_session_revision < 1
                || !max_pickup_distance_m.is_finite()
                || !(1.0..=10_000.0).contains(max_pickup_distance_m)
            {
                return Err(TripError::Invalid(
                    "assignment requires a positive session revision and pickup radius 1..10000 m",
                ));
            }
        }
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Trip {
    pub request: NewTrip,
    pub state: TripState,
    pub revision: i64,
    pub assignment: Option<Assignment>,
    pub terminal_reason: Option<CancellationReason>,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}
impl Trip {
    pub fn new(request: NewTrip, now: i64) -> Result<Self, TripError> {
        request.validate()?;
        if now <= 0 {
            return Err(TripError::Internal);
        }
        Ok(Self {
            request,
            state: TripState::Requested,
            revision: 1,
            assignment: None,
            terminal_reason: None,
            created_at_ms: now,
            updated_at_ms: now,
        })
    }
    /// A pure transition. The trusted repository must validate and reserve
    /// the supplied session in the same transaction. Logical time is a
    /// parameter to enable seeded offline simulations without wall-clock sleeps.
    pub fn transition(
        &self,
        command: &Command,
        now: i64,
        eligible: Option<Assignment>,
    ) -> Result<Self, TripError> {
        command.validate()?;
        if self.revision != command.expected_revision {
            return Err(TripError::Conflict);
        }
        if now < self.updated_at_ms {
            return Err(TripError::Unavailable);
        }
        if self.state.terminal() {
            return Err(TripError::IllegalTransition);
        }
        if !matches!(command.transition, Action::Assign { .. }) && eligible.is_some() {
            return Err(TripError::Internal);
        }
        let mut next = self.clone();
        next.state = match (&command.transition, self.state) {
            (
                Action::Assign {
                    session_id,
                    expected_session_revision,
                    ..
                },
                TripState::Requested,
            ) => {
                let a = eligible.ok_or(TripError::SupplyUnavailable)?;
                a.validate()?;
                if a.session_id != *session_id || a.session_revision != *expected_session_revision {
                    return Err(TripError::Conflict);
                }
                next.assignment = Some(a);
                TripState::Assigned
            }
            (Action::Accept, TripState::Assigned) => TripState::Accepted,
            (Action::Arrive, TripState::Accepted) => TripState::Arrived,
            (Action::Start, TripState::Arrived) => TripState::InProgress,
            (Action::Complete, TripState::InProgress) => TripState::Completed,
            (
                Action::Release { .. },
                TripState::Assigned | TripState::Accepted | TripState::Arrived,
            ) => {
                next.assignment = None;
                TripState::Requested
            }
            (
                Action::Cancel { reason },
                TripState::Requested
                | TripState::Assigned
                | TripState::Accepted
                | TripState::Arrived,
            ) => {
                next.terminal_reason = Some(*reason);
                TripState::Cancelled
            }
            (Action::Abort { reason }, TripState::InProgress) => {
                next.terminal_reason = Some(*reason);
                TripState::Aborted
            }
            _ => return Err(TripError::IllegalTransition),
        };
        next.revision = self.revision.checked_add(1).ok_or(TripError::Internal)?;
        next.updated_at_ms = now;
        Ok(next)
    }
}
#[derive(Debug, Clone, Serialize)]
pub struct CreateOutcome {
    pub trip: Trip,
    pub created: bool,
}
#[derive(Debug, Clone, Serialize)]
pub struct CommandOutcome {
    pub trip: Trip,
    pub replayed: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JournalEntry {
    pub revision: i64,
    pub occurred_at_ms: i64,
    /// None denotes creation (revision 1).
    pub command: Option<Command>,
    pub result: Trip,
}
fn max_page_default() -> u32 {
    50
}
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TripQuery {
    pub state: Option<TripState>,
    pub after_id: Option<Uuid>,
    #[serde(default = "max_page_default")]
    pub limit: u32,
}
impl TripQuery {
    pub fn validate(self) -> Result<Self, TripError> {
        if let Some(id) = self.after_id {
            valid_id(id)?;
        }
        if !(1..=MAX_PAGE).contains(&self.limit) {
            return Err(TripError::Invalid("limit must be 1..100"));
        }
        Ok(self)
    }
}
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JournalQuery {
    #[serde(default)]
    pub after_revision: i64,
    #[serde(default = "max_page_default")]
    pub limit: u32,
}
impl JournalQuery {
    pub fn validate(self) -> Result<Self, TripError> {
        if self.after_revision < 0 || !(1..=MAX_PAGE).contains(&self.limit) {
            return Err(TripError::Invalid("invalid journal cursor or limit"));
        }
        Ok(self)
    }
}
#[derive(Debug, Clone, Serialize)]
pub struct TripPage {
    pub items: Vec<Trip>,
    pub next_after_id: Option<Uuid>,
    pub has_more: bool,
}
#[derive(Debug, Clone, Serialize)]
pub struct JournalPage {
    pub items: Vec<JournalEntry>,
    pub next_after_revision: Option<i64>,
    pub has_more: bool,
}
#[async_trait]
pub trait TripStore: Send + Sync + 'static {
    async fn create_trip(
        &self,
        tenant: TenantId,
        request: NewTrip,
    ) -> Result<CreateOutcome, TripError>;
    async fn trip_get(&self, tenant: TenantId, id: Uuid) -> Result<Trip, TripError>;
    async fn trip_list(&self, tenant: TenantId, query: TripQuery) -> Result<TripPage, TripError>;
    async fn trip_command(
        &self,
        tenant: TenantId,
        id: Uuid,
        command: Command,
    ) -> Result<CommandOutcome, TripError>;
    async fn trip_journal(
        &self,
        tenant: TenantId,
        id: Uuid,
        query: JournalQuery,
    ) -> Result<JournalPage, TripError>;
    async fn trip_receipt(
        &self,
        tenant: TenantId,
        id: Uuid,
        command_id: Uuid,
    ) -> Result<Option<JournalEntry>, TripError>;
    async fn recovery_view(&self, tenant: TenantId, id: Uuid) -> Result<RecoveryView, TripError>;
    async fn recovery_events(
        &self,
        tenant: TenantId,
        id: Uuid,
        query: RecoveryQuery,
    ) -> Result<RecoveryPage, TripError>;
    async fn recovery_resolve(
        &self,
        tenant: TenantId,
        id: Uuid,
        command: RecoveryCommand,
    ) -> Result<RecoveryOutcome, TripError>;
    async fn trip_ready(&self) -> Result<(), TripError>;
}
