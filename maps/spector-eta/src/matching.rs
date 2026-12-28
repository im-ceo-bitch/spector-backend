//! In-process, opt-in bridge for an already authorized telemetry consumer.
//!
//! The caller must verify current consent and tenant access independently
//! at each read. Retrieve the record from that tenant's accepted stream.
//! Never deserialize a grant from the device, infer it from publication, or
//! expose a match outside the same grant. Drop or revoke on logout, handoff
//! or withdrawal. There is no automatic observer, persistence or raw export.

use spector_routing::{
    matching::{Fix, Match, Matcher, MAX_GAP_MS},
    RouteError, Router,
};
use spector_telemetry::{Disposition, DomainError, Record, TenantId};
use uuid::Uuid;

/// Trusted, purpose-specific capability supplied by application code.
/// A session cannot be extended or reassigned in place.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct MatchingGrant {
    pub tenant: TenantId,
    pub vehicle_id: Uuid,
    pub session_id: Uuid,
    pub starts_at_ms: i64,
    pub expires_at_ms: i64,
}

pub struct MatchingSession {
    grant: Option<MatchingGrant>,
    engine: Matcher,
    evaluated_at_ms: i64,
    sample_id: Option<Uuid>,
}

impl MatchingSession {
    pub fn begin(
        router: &Router<'_>,
        grant: MatchingGrant,
        now_ms: i64,
    ) -> Result<Self, DomainError> {
        if grant.vehicle_id.is_nil()
            || grant.tenant.as_uuid().is_nil()
            || grant.session_id.is_nil()
            || grant.starts_at_ms <= 0
            || !(grant.starts_at_ms..grant.expires_at_ms).contains(&now_ms)
        {
            return Err(DomainError::Invalid("invalid matching grant"));
        }
        Ok(Self {
            grant: Some(grant),
            engine: Matcher::new(router),
            evaluated_at_ms: now_ms,
            sample_id: None,
        })
    }

    pub fn revoke(&mut self) {
        self.grant = None;
        self.sample_id = None;
        self.engine.reset();
    }

    /// Supply None when the current scope can no longer be verified. Scope
    /// loss is terminal even if a previous grant is presented again later.
    /// Caller time is trusted UTC from the consumer, never the vehicle.
    pub fn accept(
        &mut self,
        router: &Router<'_>,
        current: Option<MatchingGrant>,
        record: &Record,
        now_ms: i64,
    ) -> Result<Match, DomainError> {
        let valid = current.is_some_and(|g| {
            Some(g) == self.grant
                && g.vehicle_id == record.vehicle_id
                && now_ms >= self.evaluated_at_ms
                && now_ms < g.expires_at_ms
        });
        if !valid {
            self.revoke();
            return Err(DomainError::Invalid("matching authorization lost"));
        }
        self.evaluated_at_ms = now_ms;
        let f = &record.fix;
        let grant = self
            .grant
            .ok_or(DomainError::Invalid("matching grant unavailable"))?;
        if record.disposition != Disposition::Published
            || !(grant.starts_at_ms..=now_ms).contains(&f.recorded_at_ms)
            || !(grant.starts_at_ms..=now_ms).contains(&record.received_at_ms)
            || now_ms.saturating_sub(f.recorded_at_ms) > MAX_GAP_MS as i64
            || f.sample_id.is_nil()
            || self.sample_id == Some(f.sample_id)
        {
            return Err(DomainError::Invalid(
                "matching requires a new, fresh published sample",
            ));
        }
        f.validate_time(record.received_at_ms)?;
        let fix = Fix {
            p: f.coordinate,
            t_ms: (f.recorded_at_ms - grant.starts_at_ms) as u64,
            accuracy_m: f.accuracy_m,
            speed_mps: f.speed_mps,
            course_deg: f.heading_deg,
        };
        let result = self.engine.update(router, fix).map_err(|e| match e {
            RouteError::InvalidRequest(_) => {
                DomainError::Invalid("invalid matching sample or graph")
            }
            _ => DomainError::Unavailable,
        })?;
        self.sample_id = Some(f.sample_id);
        Ok(result)
    }
}
