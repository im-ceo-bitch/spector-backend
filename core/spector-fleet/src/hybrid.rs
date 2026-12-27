//! Versioned adapter commands for externally managed green-taxi supply.
//! No fabricated operator API; authenticated local adapter submits observations.
use super::{valid_id, FleetError, OpenSession};
use serde::{Deserialize, Serialize};
use spector_core::{contracts, RuntimeMode};
use uuid::Uuid;

pub const HYBRID_SCHEMA: u32 = 1;
pub const HYBRID_CAPABILITY: &str = "hybrid_fleet_channels_rest_v1";
pub const SIGNAL_LEASE_MS: i64 = 30_000;

string_enum!(ChannelSource { Synthetic => "synthetic", OperatorAttested => "operator_attested" });
string_enum!(ExternalChannel { StreetHail => "street_hail", PartnerDispatch => "partner_dispatch", IntercityReservation => "intercity_reservation" });
string_enum!(ChannelState { Available => "available", Unknown => "unknown", Unavailable => "unavailable", Claimed => "claimed" });
string_enum!(AvailabilityReason {
    Disabled => "disabled", SessionInactive => "session_inactive",
    DigitalTrip => "digital_trip", AirportQueue => "airport_queue",
    ExternalClaim => "external_claim", ExternalUnknown => "external_unknown",
    ExternalUnavailable => "external_unavailable", SignalExpired => "signal_expired",
    BindingChanged => "binding_changed", GpsUnqualified => "gps_unqualified",
    Available => "available"
});

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExternalClaim {
    pub claim_id: Uuid,
    pub channel: ExternalChannel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ChannelAction {
    Available,
    Unknown,
    Unavailable,
    Claim {
        claim_id: Uuid,
        channel: ExternalChannel,
    },
    Release {
        claim_id: Uuid,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChannelEvent {
    pub schema_version: u32,
    pub event_id: Uuid,
    /// Per-vehicle compare-and-swap revision; zero only on enrollment.
    pub expected_revision: i64,
    pub source: ChannelSource,
    /// Opaque stable identifier of the authorized operator adapter.
    pub source_id: String,
    pub observed_at_ms: i64,
    pub action: ChannelAction,
}

impl ChannelEvent {
    pub fn validate(&self, mode: RuntimeMode) -> Result<(), FleetError> {
        valid_id(self.event_id)?;
        if self.schema_version != HYBRID_SCHEMA
            || self.expected_revision < 0
            || !contracts::valid_utc_ms(self.observed_at_ms)
            || !super::valid_ref(&self.source_id)
            || (matches!(mode, RuntimeMode::Production)
                != matches!(self.source, ChannelSource::OperatorAttested))
        {
            return Err(FleetError::Invalid(
                "invalid channel schema, revision, source or time",
            ));
        }
        if let ChannelAction::Claim { claim_id, .. } | ChannelAction::Release { claim_id } =
            self.action
        {
            valid_id(claim_id)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChannelSnapshot {
    pub schema_version: u32,
    pub identity: OpenSession,
    pub revision: i64,
    pub source: ChannelSource,
    pub source_id: String,
    pub observed_at_ms: i64,
    pub received_at_ms: i64,
    pub signal_until_ms: i64,
    pub state: ChannelState,
    /// A loss of contact never silently releases an existing external claim.
    pub claim: Option<ExternalClaim>,
}

impl ChannelSnapshot {
    pub fn block_reason(&self, identity: OpenSession, now: i64) -> Option<AvailabilityReason> {
        if self.claim.is_some() {
            return Some(AvailabilityReason::ExternalClaim);
        }
        match self.state {
            ChannelState::Unknown => return Some(AvailabilityReason::ExternalUnknown),
            ChannelState::Unavailable => return Some(AvailabilityReason::ExternalUnavailable),
            ChannelState::Claimed => return Some(AvailabilityReason::ExternalClaim),
            ChannelState::Available => {}
        }
        if self.identity != identity {
            return Some(AvailabilityReason::BindingChanged);
        }
        if now < self.observed_at_ms || now < self.received_at_ms || now >= self.signal_until_ms {
            return Some(AvailabilityReason::SignalExpired);
        }
        None
    }
}

/// Apply a validated event. No trip/ticket lookup here: the repository must
/// check platform conflicts while holding the canonical identity locks.
pub fn project_channel(
    previous: Option<&ChannelSnapshot>,
    identity: OpenSession,
    event: &ChannelEvent,
    now: i64,
    live: bool,
    mode: RuntimeMode,
) -> Result<ChannelSnapshot, FleetError> {
    event.validate(mode)?;
    identity.validate()?;
    if !contracts::valid_utc_ms(now)
        || event.observed_at_ms > now
        || now - event.observed_at_ms >= SIGNAL_LEASE_MS
    {
        return Err(FleetError::Invalid(
            "channel observation is stale or in the future",
        ));
    }
    if let Some(old) = previous {
        if old.identity.vehicle_id != identity.vehicle_id
            || old.revision != event.expected_revision
            || old.source != event.source
            || old.source_id != event.source_id
            || event.observed_at_ms <= old.observed_at_ms
            || now < old.received_at_ms
        {
            return Err(FleetError::Conflict);
        }
        if old.identity != identity
            && (!live
                || old.claim.is_some()
                || old.state != ChannelState::Available
                || !matches!(
                    event.action,
                    ChannelAction::Available | ChannelAction::Unknown
                ))
        {
            return Err(FleetError::Conflict);
        }
    } else if event.expected_revision != 0
        || !live
        || !matches!(
            event.action,
            ChannelAction::Available | ChannelAction::Unknown
        )
    {
        return Err(FleetError::Conflict);
    }
    // Closed-session reconciliation is only permitted on its exact existing
    // projection. It cannot create a claim or make the new shift eligible.
    let prior_claim = previous.and_then(|v| v.claim);
    let (state, claim) = match event.action {
        ChannelAction::Available if prior_claim.is_none() => (ChannelState::Available, None),
        ChannelAction::Unknown => (ChannelState::Unknown, prior_claim),
        ChannelAction::Unavailable => (ChannelState::Unavailable, prior_claim),
        ChannelAction::Claim { claim_id, channel } if live && prior_claim.is_none() => (
            ChannelState::Claimed,
            Some(ExternalClaim { claim_id, channel }),
        ),
        ChannelAction::Release { claim_id }
            if prior_claim.is_some_and(|v| v.claim_id == claim_id) =>
        {
            (ChannelState::Unknown, None)
        }
        _ => return Err(FleetError::Conflict),
    };
    let signal_until_ms = event
        .observed_at_ms
        .checked_add(SIGNAL_LEASE_MS)
        .filter(|v| contracts::valid_utc_ms(*v))
        .ok_or(FleetError::Invalid("signal timestamp overflow"))?;
    Ok(ChannelSnapshot {
        schema_version: HYBRID_SCHEMA,
        identity,
        revision: event
            .expected_revision
            .checked_add(1)
            .ok_or(FleetError::Conflict)?,
        source: event.source,
        source_id: event.source_id.clone(),
        observed_at_ms: event.observed_at_ms,
        received_at_ms: now,
        signal_until_ms,
        state,
        claim,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AvailabilityView {
    pub schema_version: u32,
    pub evaluated_at_ms: i64,
    pub identity: OpenSession,
    pub session_revision: i64,
    pub session_lease_until_ms: i64,
    pub reason: AvailabilityReason,
    pub eligible_for_digital: bool,
    /// Null indicates legacy/unmanaged supply, not certified external availability.
    pub external: Option<ChannelSnapshot>,
    pub digital_trip_id: Option<Uuid>,
    pub airport_ticket_id: Option<Uuid>,
}
