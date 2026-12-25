//! Minimal passenger sandbox contract. No operator privileges, payment
//! instruments, driver identifiers or arbitrary lifecycle transitions.
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use spector_core::TenantId;
use spector_fleet::ServiceClass;
use spector_pricing::{FareError, Quote};
use spector_telemetry::Coordinate;
use spector_trip::{NewTrip, Trip, TripState};
use uuid::Uuid;

#[derive(Clone, Copy)]
pub struct Owner {
    pub tenant: TenantId,
    pub session: Uuid,
}
#[derive(Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Journey {
    pub pickup: Coordinate,
    pub dropoff: Coordinate,
}
impl Journey {
    pub fn validate(self) -> Result<Self, FareError> {
        if self.pickup == self.dropoff
            || [self.pickup, self.dropoff]
                .iter()
                .any(|c| c.validate().is_err() || !c.in_saudi_envelope())
        {
            return Err(FareError::Invalid("invalid Saudi journey"));
        }
        Ok(self)
    }
}
#[derive(Clone)]
pub struct Offer {
    pub mobility_policy_id: Option<Uuid>,
    pub request: NewTrip,
    pub quote: Quote,
}
#[derive(Clone, Serialize)]
pub struct PassengerQuote {
    pub id: Uuid,
    pub service_class: ServiceClass,
    pub total_halalas: u64,
    pub currency: String,
    pub expires_at_ms: i64,
    pub distance_m: u64,
    pub driving_seconds: u64,
}
impl From<&Quote> for PassengerQuote {
    fn from(q: &Quote) -> Self {
        Self {
            id: q.request.quote_id,
            service_class: q.tariff.service_class,
            total_halalas: q.breakdown.total_halalas,
            currency: q.currency.clone(),
            expires_at_ms: q.expires_at_ms,
            distance_m: q.evidence.distance_m,
            driving_seconds: q.evidence.driving_seconds,
        }
    }
}
#[derive(Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Book {
    pub booking_id: Uuid,
    pub quote_id: Uuid,
    pub expected_total_halalas: u64,
}
#[derive(Clone)]
pub struct Booking {
    pub mobility_policy_id: Option<Uuid>,
    pub booking_id: Uuid,
    pub trip: Trip,
    pub quote: Quote,
}
#[derive(Serialize)]
pub struct PassengerTelemetry {
    pub recorded_at_ms: i64,
    pub coordinate: Coordinate,
    pub estimated_arrival_at_ms: Option<i64>,
}
#[derive(Serialize)]
pub struct PassengerRide {
    pub id: Uuid,
    pub booking_id: Uuid,
    pub pickup: Coordinate,
    pub dropoff: Coordinate,
    pub state: TripState,
    pub revision: i64,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
    pub quote: PassengerQuote,
    pub telemetry: Option<PassengerTelemetry>,
}
impl Booking {
    pub fn passenger(&self) -> PassengerRide {
        PassengerRide {
            id: self.trip.request.id,
            booking_id: self.booking_id,
            pickup: self.trip.request.pickup,
            dropoff: self.trip.request.dropoff,
            state: self.trip.state,
            revision: self.trip.revision,
            created_at_ms: self.trip.created_at_ms,
            updated_at_ms: self.trip.updated_at_ms,
            quote: (&self.quote).into(),
            telemetry: None,
        }
    }
}
#[async_trait]
pub trait MobileStore: Send + Sync + 'static {
    async fn mobile_offers(&self, owner: Owner, offers: Vec<Offer>) -> Result<(), FareError>;
    async fn mobile_book(
        &self,
        owner: Owner,
        request: Book,
        allowed_tariffs: &[Uuid],
        allowed_mobility: &[Uuid],
    ) -> Result<Booking, FareError>;
    async fn mobile_get(&self, owner: Owner, trip_id: Uuid) -> Result<Booking, FareError>;
    async fn mobile_active(&self, owner: Owner) -> Result<Option<Booking>, FareError>;
    async fn mobile_cancel(&self, owner: Owner, trip_id: Uuid) -> Result<Booking, FareError>;
}
