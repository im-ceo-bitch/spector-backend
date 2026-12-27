//! Transport-neutral domain contracts. No HTTP, database or routing dependencies.
pub mod contracts;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;
use time::OffsetDateTime;
use uuid::Uuid;

pub const API_VERSION: &str = "v1";
pub const MAX_PAYLOAD_BYTES: usize = 64 * 1024;
pub const MAX_PAGE_SIZE: u32 = 100;

/// Deployment identity, not a client-controlled per-request switch.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeMode {
    #[default]
    Sandbox,
    Production,
}
impl RuntimeMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Sandbox => "sandbox",
            Self::Production => "production",
        }
    }
}
impl std::str::FromStr for RuntimeMode {
    type Err = DomainError;
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "sandbox" => Ok(Self::Sandbox),
            "production" => Ok(Self::Production),
            _ => Err(DomainError::Invalid(
                "runtime mode must be sandbox or production",
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TenantId(Uuid);

impl TenantId {
    pub fn new(id: Uuid) -> Result<Self, DomainError> {
        if id.is_nil() {
            return Err(DomainError::Invalid("tenant ID must not be nil"));
        }
        Ok(Self(id))
    }
    pub fn as_uuid(self) -> Uuid {
        self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    ReadOnly,
    ReadWrite,
}

#[derive(Debug, Clone, Copy)]
pub struct Principal {
    pub tenant: TenantId,
    pub scope: Scope,
}

impl Principal {
    pub fn require_write(self) -> Result<(), DomainError> {
        match self.scope {
            Scope::ReadWrite => Ok(()),
            Scope::ReadOnly => Err(DomainError::Forbidden),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct NewEvent {
    pub kind: String,
    pub idempotency_key: String,
    pub payload: Value,
}

impl NewEvent {
    pub fn validate(&self) -> Result<(), DomainError> {
        let kind_valid = self.kind.len() <= 96
            && self.kind.split('.').count() >= 2
            && self.kind.split('.').all(|part| {
                !part.is_empty()
                    && part.as_bytes()[0].is_ascii_lowercase()
                    && part
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
            });
        if !kind_valid {
            return Err(DomainError::Invalid(
                "kind must be a dotted lowercase event name",
            ));
        }
        if !(1..=128).contains(&self.idempotency_key.len())
            || !self
                .idempotency_key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
        {
            return Err(DomainError::Invalid("invalid idempotency key"));
        }
        if !self.payload.is_object() {
            return Err(DomainError::Invalid("payload must be a JSON object"));
        }
        // PostgreSQL JSONB cannot represent U+0000, including inside object keys.
        fn contains_nul(value: &Value) -> bool {
            match value {
                Value::String(s) => s.contains('\0'),
                Value::Array(items) => items.iter().any(contains_nul),
                Value::Object(items) => items
                    .iter()
                    .any(|(k, v)| k.contains('\0') || contains_nul(v)),
                _ => false,
            }
        }
        if contains_nul(&self.payload) {
            return Err(DomainError::Invalid(
                "payload contains an unsupported null character",
            ));
        }
        let size = serde_json::to_vec(&self.payload)
            .map_err(|_| DomainError::Invalid("invalid JSON payload"))?
            .len();
        if size > MAX_PAYLOAD_BYTES {
            return Err(DomainError::Invalid("payload is too large"));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Event {
    pub tenant_id: TenantId,
    pub sequence: i64,
    pub event_id: Uuid,
    #[serde(with = "time::serde::rfc3339")]
    pub occurred_at: OffsetDateTime,
    pub kind: String,
    pub idempotency_key: String,
    pub payload: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppendOutcome {
    pub event: Event,
    pub created: bool,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct EventQuery {
    pub after: i64,
    pub limit: u32,
}

impl Default for EventQuery {
    fn default() -> Self {
        Self {
            after: 0,
            limit: 50,
        }
    }
}

impl EventQuery {
    pub fn validate(self) -> Result<Self, DomainError> {
        if self.after < 0 || !(1..=MAX_PAGE_SIZE).contains(&self.limit) {
            return Err(DomainError::Invalid("invalid event cursor or page size"));
        }
        Ok(self)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EventPage {
    pub events: Vec<Event>,
    pub next_after: i64,
    pub has_more: bool,
}

#[derive(Debug, Error)]
pub enum DomainError {
    #[error("{0}")]
    Invalid(&'static str),
    #[error("authentication required")]
    Unauthenticated,
    #[error("insufficient permissions")]
    Forbidden,
    #[error("idempotency key already used with different content")]
    Conflict,
    #[error("storage unavailable")]
    Unavailable,
    #[error("internal error")]
    Internal,
}

#[async_trait]
pub trait EventStore: Send + Sync + 'static {
    async fn append(&self, tenant: TenantId, event: NewEvent)
        -> Result<AppendOutcome, DomainError>;
    async fn list(&self, tenant: TenantId, query: EventQuery) -> Result<EventPage, DomainError>;
    async fn ready(&self) -> Result<(), DomainError>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn good() -> NewEvent {
        NewEvent {
            kind: "core.probe".into(),
            idempotency_key: "test-1".into(),
            payload: json!({"ok": true}),
        }
    }

    #[test]
    fn validates_event_contract() {
        assert!(good().validate().is_ok());
        let mut e = good();
        e.kind = "Fleet..bad".into();
        assert!(e.validate().is_err());
        e = good();
        e.idempotency_key = "bad key".into();
        assert!(e.validate().is_err());
        e = good();
        e.payload = json!([]);
        assert!(e.validate().is_err());
    }
    #[test]
    fn rejects_oversized_and_nul_payloads() {
        let mut e = good();
        e.payload = json!({"v": "x".repeat(MAX_PAYLOAD_BYTES)});
        assert!(e.validate().is_err());
        e.payload = json!({"v": "\u{0}"});
        assert!(e.validate().is_err());
    }
    #[test]
    fn validates_page_and_scope() {
        assert!(EventQuery::default().validate().is_ok());
        assert!(EventQuery {
            after: -1,
            limit: 1
        }
        .validate()
        .is_err());
        assert!(EventQuery {
            after: 0,
            limit: 101
        }
        .validate()
        .is_err());
        assert!(TenantId::new(Uuid::nil()).is_err());
        assert!(Principal {
            tenant: TenantId::new(Uuid::new_v4()).unwrap(),
            scope: Scope::ReadOnly
        }
        .require_write()
        .is_err());
    }
}
