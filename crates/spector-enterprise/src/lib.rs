//! Connector-scoped, acknowledged delivery and idempotent partner trip intake.
//! No direct external platform integration or client-controlled tenant identity.
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use spector_core::{RuntimeMode, TenantId};
use spector_fleet::ServiceClass;
use spector_telemetry::Coordinate;
use spector_trip::{Action, CancellationReason, Command, NewTrip, Trip, TripError, TripState};
use thiserror::Error;
use uuid::Uuid;

pub const SCHEMA: u32 = 1;
pub const MAX_BATCH: u32 = 100;
pub const MAX_ACTIVE_CONNECTORS: i64 = 128;
pub const MAX_PAGE: u32 = 100;

#[derive(Debug, Error)]
pub enum EnterpriseError {
    #[error("{0}")]
    Invalid(&'static str),
    #[error("connector authentication required")]
    Unauthenticated,
    #[error("connector permission denied")]
    Forbidden,
    #[error("connector, delivery or imported trip not found")]
    NotFound,
    #[error("connector revision, external identifier, credential or delivery conflict")]
    Conflict,
    #[error("enterprise storage unavailable")]
    Unavailable,
    #[error("enterprise invariant violated")]
    Internal,
}
impl From<TripError> for EnterpriseError {
    fn from(e: TripError) -> Self {
        match e {
            TripError::Invalid(s) => Self::Invalid(s),
            TripError::NotFound => Self::NotFound,
            TripError::Conflict | TripError::IllegalTransition | TripError::SupplyUnavailable => {
                Self::Conflict
            }
            TripError::Unavailable => Self::Unavailable,
            TripError::Internal => Self::Internal,
        }
    }
}
pub fn id(value: Uuid) -> Result<(), EnterpriseError> {
    if value.is_nil() {
        Err(EnterpriseError::Invalid("nil identifier"))
    } else {
        Ok(())
    }
}
pub fn external_id(s: &str) -> Result<(), EnterpriseError> {
    if s.is_empty()
        || s.len() > 80
        || !s
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.:-".contains(&b))
    {
        return Err(EnterpriseError::Invalid(
            "external ID must be 1..80 opaque ASCII characters",
        ));
    }
    Ok(())
}
/// Clients generate a 32-byte random secret and encode it as 64 lowercase hex
/// characters. Provisioning sends its SHA-256 digest, not the secret.
/// Never expose the digest in a response or use a normal operator API token.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct CredentialDigest([u8; 32]);
impl CredentialDigest {
    pub fn from_hex(s: &str) -> Result<Self, EnterpriseError> {
        if s.len() != 64
            || !s
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(EnterpriseError::Invalid(
                "credential digest must be 64 lowercase hex characters",
            ));
        }
        let mut buf = [0u8; 32];
        for (i, slot) in buf.iter_mut().enumerate() {
            *slot = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16)
                .map_err(|_| EnterpriseError::Invalid("invalid digest"))?;
        }
        Ok(Self(buf))
    }
    pub fn from_authorization(header: Option<&str>) -> Result<Self, EnterpriseError> {
        let (scheme, token) = header
            .and_then(|s| s.split_once(' '))
            .ok_or(EnterpriseError::Unauthenticated)?;
        if !scheme.eq_ignore_ascii_case("bearer")
            || token.len() != 64
            || !token
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(EnterpriseError::Unauthenticated);
        }
        Ok(Self(Sha256::digest(token.as_bytes()).into()))
    }
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Topic {
    Trip,
    Fleet,
    Fare,
    Mobility,
}
impl Topic {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Trip => "trip",
            Self::Fleet => "fleet",
            Self::Fare => "fare",
            Self::Mobility => "mobility",
        }
    }
    pub fn parse(s: &str) -> Result<Self, EnterpriseError> {
        match s {
            "trip" => Ok(Self::Trip),
            "fleet" => Ok(Self::Fleet),
            "fare" => Ok(Self::Fare),
            "mobility" => Ok(Self::Mobility),
            _ => Err(EnterpriseError::Internal),
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Visibility {
    Tenant,
    OwnTrips,
}
impl Visibility {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Tenant => "tenant",
            Self::OwnTrips => "own_trips",
        }
    }
    pub fn parse(s: &str) -> Result<Self, EnterpriseError> {
        match s {
            "tenant" => Ok(Self::Tenant),
            "own_trips" => Ok(Self::OwnTrips),
            _ => Err(EnterpriseError::Internal),
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StartAt {
    Earliest,
    Latest,
}
impl StartAt {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Earliest => "earliest",
            Self::Latest => "latest",
        }
    }
    pub fn parse(s: &str) -> Result<Self, EnterpriseError> {
        match s {
            "earliest" => Ok(Self::Earliest),
            "latest" => Ok(Self::Latest),
            _ => Err(EnterpriseError::Internal),
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConnectorConfig {
    pub id: Uuid,
    pub label: String,
    pub topics: Vec<Topic>,
    pub visibility: Visibility,
    pub trip_intake: bool,
    pub start_at: StartAt,
}
impl ConnectorConfig {
    pub fn validate(&mut self) -> Result<(), EnterpriseError> {
        id(self.id)?;
        if self.label.trim().is_empty()
            || self.label.len() > 160
            || self.label.chars().any(char::is_control)
            || !(1..=4).contains(&self.topics.len())
        {
            return Err(EnterpriseError::Invalid(
                "invalid connector label or topics",
            ));
        }
        self.topics.sort_unstable();
        if self.topics.windows(2).any(|v| v[0] == v[1]) {
            return Err(EnterpriseError::Invalid("duplicate topics"));
        }
        if self.visibility == Visibility::OwnTrips
            && (!self.trip_intake
                || self
                    .topics
                    .iter()
                    .any(|t| !matches!(t, Topic::Trip | Topic::Fare)))
        {
            return Err(EnterpriseError::Invalid(
                "own_trips requires intake and permits only trip/fare topics",
            ));
        }
        Ok(())
    }
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProvisionRequest {
    pub config: ConnectorConfig,
    pub secret_sha256: String,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RotateRequest {
    pub expected_revision: i64,
    pub secret_sha256: String,
}
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RevokeRequest {
    pub expected_revision: i64,
}
pub fn revision(r: i64) -> Result<(), EnterpriseError> {
    if r < 1 || r == i64::MAX {
        Err(EnterpriseError::Invalid("invalid revision"))
    } else {
        Ok(())
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Connector {
    pub config: ConnectorConfig,
    pub runtime_mode: RuntimeMode,
    pub revision: i64,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
    pub revoked_at_ms: Option<i64>,
    pub acknowledged_through: i64,
}
#[derive(Debug, Clone, Serialize)]
pub struct ConnectorPage {
    pub items: Vec<Connector>,
    pub next_after_id: Option<Uuid>,
}
#[derive(Debug, Clone, Serialize)]
pub struct Outcome<T> {
    pub item: T,
    pub replayed: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EnterpriseEvent {
    pub schema_version: u32,
    pub sequence: i64,
    pub topic: Topic,
    pub kind: String,
    pub entity_id: Uuid,
    pub occurred_at_ms: i64,
    pub snapshot: bool,
    pub payload: Value,
}
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PullRequest {
    pub limit: u32,
}
impl PullRequest {
    pub fn validate(self) -> Result<(), EnterpriseError> {
        if !(1..=MAX_BATCH).contains(&self.limit) {
            return Err(EnterpriseError::Invalid("batch limit must be 1..100"));
        }
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Delivery {
    pub id: Uuid,
    pub from_sequence: i64,
    pub through_sequence: i64,
    pub event_count: u32,
    pub issued_at_ms: i64,
    pub acknowledged_at_ms: Option<i64>,
}
#[derive(Debug, Clone, Serialize)]
pub struct FeedBatch {
    pub schema_version: u32,
    pub runtime_mode: RuntimeMode,
    pub connector_id: Uuid,
    pub acknowledged_through: i64,
    pub delivery: Option<Delivery>,
    pub events: Vec<EnterpriseEvent>,
    pub replayed: bool,
}
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AckRequest {
    pub delivery_id: Uuid,
    pub through_sequence: i64,
}
impl AckRequest {
    pub fn validate(self) -> Result<(), EnterpriseError> {
        id(self.delivery_id)?;
        if self.through_sequence < 1 {
            return Err(EnterpriseError::Invalid("invalid delivery cursor"));
        }
        Ok(())
    }
}
#[derive(Debug, Clone, Serialize)]
pub struct AckReceipt {
    pub delivery: Delivery,
    pub acknowledged_through: i64,
    pub replayed: bool,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportRequest {
    pub external_id: String,
    pub pickup: Coordinate,
    pub dropoff: Coordinate,
    pub service_class: ServiceClass,
    pub passenger_count: u8,
    #[serde(default)]
    pub wheelchair_accessible: bool,
}
impl ImportRequest {
    /// Canonical IDs are allocated by Spector, never provided by the partner.
    pub fn trip_request(&self, trip_id: Uuid) -> Result<NewTrip, EnterpriseError> {
        external_id(&self.external_id)?;
        let r = NewTrip {
            id: trip_id,
            external_ref: format!("ent-{trip_id}"),
            pickup: self.pickup,
            dropoff: self.dropoff,
            service_class: self.service_class,
            passenger_count: self.passenger_count,
            wheelchair_accessible: self.wheelchair_accessible,
        };
        r.validate()?;
        Ok(r)
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ImportReceipt {
    pub schema_version: u32,
    pub runtime_mode: RuntimeMode,
    pub external_id: String,
    pub trip_id: Uuid,
    pub initial_revision: i64,
    pub created_at_ms: i64,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ImportStatus {
    pub schema_version: u32,
    pub runtime_mode: RuntimeMode,
    pub external_id: String,
    pub trip_id: Uuid,
    pub state: TripState,
    pub revision: i64,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}
impl ImportStatus {
    pub fn new(mode: RuntimeMode, ext: String, trip: &Trip) -> Self {
        Self {
            schema_version: SCHEMA,
            runtime_mode: mode,
            external_id: ext,
            trip_id: trip.request.id,
            state: trip.state,
            revision: trip.revision,
            created_at_ms: trip.created_at_ms,
            updated_at_ms: trip.updated_at_ms,
        }
    }
}
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CancelRequest {
    pub command_id: Uuid,
    pub expected_revision: i64,
}
impl CancelRequest {
    pub fn command(self) -> Result<Command, EnterpriseError> {
        revision(self.expected_revision)?;
        let c = Command {
            command_id: self.command_id,
            expected_revision: self.expected_revision,
            transition: Action::Cancel {
                reason: CancellationReason::RiderCancelled,
            },
        };
        c.validate()?;
        Ok(c)
    }
}
#[async_trait]
pub trait EnterpriseStore: Send + Sync + 'static {
    async fn enterprise_provision(
        &self,
        t: TenantId,
        req: ProvisionRequest,
    ) -> Result<Outcome<Connector>, EnterpriseError>;
    async fn enterprise_connector(
        &self,
        t: TenantId,
        id: Uuid,
    ) -> Result<Connector, EnterpriseError>;
    async fn enterprise_connectors(
        &self,
        t: TenantId,
        after: Option<Uuid>,
        limit: u32,
    ) -> Result<ConnectorPage, EnterpriseError>;
    async fn enterprise_rotate(
        &self,
        t: TenantId,
        id: Uuid,
        req: RotateRequest,
    ) -> Result<Outcome<Connector>, EnterpriseError>;
    async fn enterprise_revoke(
        &self,
        t: TenantId,
        id: Uuid,
        req: RevokeRequest,
    ) -> Result<Outcome<Connector>, EnterpriseError>;
    async fn enterprise_pull(
        &self,
        key: CredentialDigest,
        req: PullRequest,
    ) -> Result<FeedBatch, EnterpriseError>;
    async fn enterprise_ack(
        &self,
        key: CredentialDigest,
        req: AckRequest,
    ) -> Result<AckReceipt, EnterpriseError>;
    async fn enterprise_import(
        &self,
        key: CredentialDigest,
        req: ImportRequest,
    ) -> Result<Outcome<ImportReceipt>, EnterpriseError>;
    async fn enterprise_status(
        &self,
        key: CredentialDigest,
        ext: String,
    ) -> Result<ImportStatus, EnterpriseError>;
    async fn enterprise_cancel(
        &self,
        key: CredentialDigest,
        ext: String,
        req: CancelRequest,
    ) -> Result<Outcome<ImportStatus>, EnterpriseError>;
    async fn enterprise_ready(&self) -> Result<(), EnterpriseError>;
}

#[cfg(test)]
mod tests {
    use super::*;
    fn config() -> ConnectorConfig {
        ConnectorConfig {
            id: Uuid::new_v4(),
            label: "الرياض".into(),
            topics: vec![Topic::Fare, Topic::Trip],
            visibility: Visibility::OwnTrips,
            trip_intake: true,
            start_at: StartAt::Earliest,
        }
    }
    #[test]
    fn scopes_and_normalization() {
        let mut c = config();
        c.validate().unwrap();
        assert_eq!(c.topics, vec![Topic::Trip, Topic::Fare]);
        c.topics.push(Topic::Trip);
        assert!(c.validate().is_err());
        let mut c = config();
        c.topics.push(Topic::Fleet);
        assert!(c.validate().is_err());
        let mut c = config();
        c.trip_intake = false;
        assert!(c.validate().is_err());
    }
    #[test]
    fn credential_format() {
        let token = "ab".repeat(32);
        let key = CredentialDigest::from_authorization(Some(&format!("Bearer {token}"))).unwrap();
        assert_eq!(key.as_bytes(), &Sha256::digest(token.as_bytes())[..]);
        let hex = key
            .as_bytes()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        assert!(CredentialDigest::from_hex(&hex).unwrap() == key);
        for invalid in [
            None,
            Some("Bearer short"),
            Some("Basic ab"),
            Some(token.as_str()),
        ] {
            assert!(CredentialDigest::from_authorization(invalid).is_err());
        }
        assert!(CredentialDigest::from_hex(&"AB".repeat(32)).is_err());
    }
    #[test]
    fn opaque_external_ids() {
        for v in ["ksa-123", "B2B:abc_1.2"] {
            external_id(v).unwrap();
        }
        for v in ["", "12/34", "a b", "محمد", "\n"] {
            assert!(external_id(v).is_err());
        }
        assert!(external_id(&"a".repeat(81)).is_err());
    }
    #[test]
    fn limits_and_revision() {
        assert!(PullRequest { limit: 1 }.validate().is_ok());
        assert!(PullRequest { limit: 101 }.validate().is_err());
        assert!(AckRequest {
            delivery_id: Uuid::nil(),
            through_sequence: 1
        }
        .validate()
        .is_err());
        assert!(revision(0).is_err());
        assert!(revision(i64::MAX).is_err());
    }
    #[test]
    fn intake_uses_canonical_id_and_saudi_coordinates() {
        let id = Uuid::new_v4();
        let mut req = ImportRequest {
            external_id: "booking-1".into(),
            pickup: Coordinate {
                lon: 46.67,
                lat: 24.7,
            },
            dropoff: Coordinate {
                lon: 46.68,
                lat: 24.71,
            },
            service_class: ServiceClass::Comfort,
            passenger_count: 2,
            wheelchair_accessible: false,
        };
        let canonical = req.trip_request(id).unwrap();
        assert_eq!(canonical.id, id);
        assert_eq!(canonical.external_ref, format!("ent-{id}"));
        req.pickup.lat = 51.5;
        assert!(req.trip_request(id).is_err());
    }
    #[test]
    fn cancel_only_rider_action() {
        let c = CancelRequest {
            command_id: Uuid::new_v4(),
            expected_revision: 1,
        }
        .command()
        .unwrap();
        assert!(matches!(
            c.transition,
            Action::Cancel {
                reason: CancellationReason::RiderCancelled
            }
        ));
        assert!(CancelRequest {
            command_id: Uuid::nil(),
            expected_revision: 1
        }
        .command()
        .is_err());
    }
}
