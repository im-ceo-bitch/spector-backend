//! Versioned supervision policy; v1 trip states and receipts remain unchanged.
//! Deadlines come from the durable repository and a trusted UTC database clock.
use super::{
    valid_id, Action, CancellationReason, Command, ReleaseReason, Trip, TripError, TripState,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub const RECOVERY_SCHEMA: u32 = 1;
pub const RECOVERY_CAPABILITY: &str = "trip_recovery_rest_v1";
pub const MAX_ASSIGNMENT_ATTEMPTS: i64 = 3;
pub const RECOVERY_BATCH: u32 = 16;

string_enum!(ReviewReason { LegacyActive => "legacy_active_review", PickupDelay => "pickup_delay", NoShow => "no_show_review", LongRide => "long_ride_review" });
string_enum!(RecoveryKind {
    OfferTimeout => "offer_timeout", RequestExpired => "request_expired", AttemptsExhausted => "attempts_exhausted",
    PickupReview => "pickup_review", NoShowReview => "no_show_review", LongRideReview => "long_ride_review",
    OperatorNoShow => "operator_no_show", OperatorReassign => "operator_reassign", OperatorNoSupply => "operator_no_supply"
});

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TripControl {
    pub policy_version: u32,
    pub trip_revision: i64,
    pub assignment_attempts: i64,
    pub request_deadline_ms: i64,
    pub due_at_ms: Option<i64>,
    pub review_reason: Option<ReviewReason>,
    pub review_since_ms: Option<i64>,
}
impl TripControl {
    pub fn validate(&self, trip: &Trip) -> Result<(), TripError> {
        if self.policy_version != RECOVERY_SCHEMA
            || self.trip_revision != trip.revision
            || self.assignment_attempts < 0
            || self.request_deadline_ms <= 0
            || self.review_reason.is_some() != self.review_since_ms.is_some()
            || self.review_reason.is_some() && self.due_at_ms.is_some()
            || self.due_at_ms.is_some_and(|v| v <= 0)
            || trip.state.terminal() && (self.due_at_ms.is_some() || self.review_reason.is_some())
        {
            return Err(TripError::Internal);
        }
        Ok(())
    }

    /// Late assignments and accepts fail even if the scheduler is stopped.
    /// Already acknowledged pickup/in-progress states never auto-release.
    pub fn guard(&self, trip: &Trip, action: &Action, now: i64) -> Result<(), TripError> {
        self.validate(trip)?;
        // A voluntary reassignment must not strand an accepted passenger
        // after the last legal offer. Involuntary releases are unaffected.
        if matches!(
            action,
            Action::Release {
                reason: ReleaseReason::OperatorReassign
            }
        ) && (now < trip.updated_at_ms
            || trip.assignment.is_none()
            || !(1..MAX_ASSIGNMENT_ATTEMPTS).contains(&self.assignment_attempts)
            || now >= self.request_deadline_ms)
        {
            return Err(TripError::Conflict);
        }
        if matches!(action, Action::Assign { .. })
            && (self.assignment_attempts >= MAX_ASSIGNMENT_ATTEMPTS
                || now >= self.request_deadline_ms)
            || matches!(action, Action::Accept) && self.due_at_ms.is_some_and(|d| now >= d)
        {
            return Err(TripError::Conflict);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum RecoveryDecision {
    Transition {
        kind: RecoveryKind,
        action: Action,
    },
    Review {
        kind: RecoveryKind,
        reason: ReviewReason,
    },
}
pub fn due_decision(
    trip: &Trip,
    control: &TripControl,
    now: i64,
) -> Result<Option<RecoveryDecision>, TripError> {
    control.validate(trip)?;
    if now < trip.updated_at_ms {
        return Err(TripError::Unavailable);
    }
    if control.due_at_ms.is_none_or(|d| now < d) {
        return Ok(None);
    }
    let terminal_kind = if control.assignment_attempts >= MAX_ASSIGNMENT_ATTEMPTS {
        Some(RecoveryKind::AttemptsExhausted)
    } else if now >= control.request_deadline_ms {
        Some(RecoveryKind::RequestExpired)
    } else {
        None
    };
    let decision = match trip.state {
        TripState::Requested | TripState::Assigned if terminal_kind.is_some() => {
            RecoveryDecision::Transition {
                kind: terminal_kind.ok_or(TripError::Internal)?,
                action: Action::Cancel {
                    reason: CancellationReason::NoSupply,
                },
            }
        }
        TripState::Assigned => RecoveryDecision::Transition {
            kind: RecoveryKind::OfferTimeout,
            action: Action::Release {
                reason: ReleaseReason::DriverUnavailable,
            },
        },
        TripState::Accepted => RecoveryDecision::Review {
            kind: RecoveryKind::PickupReview,
            reason: ReviewReason::PickupDelay,
        },
        TripState::Arrived => RecoveryDecision::Review {
            kind: RecoveryKind::NoShowReview,
            reason: ReviewReason::NoShow,
        },
        TripState::InProgress => RecoveryDecision::Review {
            kind: RecoveryKind::LongRideReview,
            reason: ReviewReason::LongRide,
        },
        _ => return Err(TripError::Internal),
    };
    Ok(Some(decision))
}

string_enum!(OperatorResolution { ConfirmNoShow => "confirm_no_show", Reassign => "reassign", FailNoSupply => "fail_no_supply" });
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecoveryCommand {
    pub command_id: Uuid,
    pub expected_revision: i64,
    pub resolution: OperatorResolution,
    pub expected_session_id: Option<Uuid>,
    /// Operator attests the passenger is not on board; no automated inference.
    pub passenger_not_onboard: bool,
    /// Opaque authorized evidence reference, not free text or passenger PII.
    pub evidence_ref: String,
}
impl RecoveryCommand {
    pub fn validate(&self) -> Result<(), TripError> {
        valid_id(self.command_id)?;
        if let Some(id) = self.expected_session_id {
            valid_id(id)?;
        }
        if self.expected_revision < 1
            || !self.passenger_not_onboard
            || !(1..=80).contains(&self.evidence_ref.len())
            || !self
                .evidence_ref
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
        {
            return Err(TripError::Invalid(
                "invalid operator evidence, expected revision or passenger attestation",
            ));
        }
        Ok(())
    }
    pub fn resolve(
        &self,
        trip: &Trip,
        control: &TripControl,
        now: i64,
    ) -> Result<(RecoveryKind, Command), TripError> {
        self.validate()?;
        control.validate(trip)?;
        if self.expected_revision != trip.revision
            || self.expected_session_id != trip.assignment.map(|a| a.session_id)
        {
            return Err(TripError::Conflict);
        }
        let (kind, transition) = match self.resolution {
            OperatorResolution::ConfirmNoShow
                if trip.state == TripState::Arrived
                    && (control.review_reason == Some(ReviewReason::NoShow)
                        || control.due_at_ms.is_some_and(|d| now >= d)) =>
            {
                (
                    RecoveryKind::OperatorNoShow,
                    Action::Cancel {
                        reason: CancellationReason::OperatorCancelled,
                    },
                )
            }
            OperatorResolution::Reassign
                if matches!(
                    trip.state,
                    TripState::Assigned | TripState::Accepted | TripState::Arrived
                ) =>
            {
                (
                    RecoveryKind::OperatorReassign,
                    Action::Release {
                        reason: ReleaseReason::OperatorReassign,
                    },
                )
            }
            OperatorResolution::FailNoSupply
                if matches!(
                    trip.state,
                    TripState::Requested
                        | TripState::Assigned
                        | TripState::Accepted
                        | TripState::Arrived
                ) =>
            {
                (
                    RecoveryKind::OperatorNoSupply,
                    Action::Cancel {
                        reason: CancellationReason::NoSupply,
                    },
                )
            }
            _ => return Err(TripError::IllegalTransition),
        };
        control.guard(trip, &transition, now)?;
        Ok((
            kind,
            Command {
                command_id: self.command_id,
                expected_revision: self.expected_revision,
                transition,
            },
        ))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecoveryEvent {
    pub schema_version: u32,
    pub event_id: Uuid,
    pub sequence: i64,
    pub kind: RecoveryKind,
    pub occurred_at_ms: i64,
    pub previous_revision: i64,
    /// None indicates the internal deadline worker, never supplied by a client.
    pub operator_command: Option<RecoveryCommand>,
    pub trip: Trip,
    pub control: TripControl,
}
#[derive(Debug, Clone, Serialize)]
pub struct RecoveryOutcome {
    pub event: RecoveryEvent,
    pub replayed: bool,
}
#[derive(Debug, Clone, Serialize)]
pub struct RecoveryView {
    pub schema_version: u32,
    pub evaluated_at_ms: i64,
    pub trip: Trip,
    pub control: TripControl,
}
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecoveryQuery {
    #[serde(default)]
    pub after_sequence: i64,
    #[serde(default = "super::max_page_default")]
    pub limit: u32,
}
impl RecoveryQuery {
    pub fn validate(self) -> Result<Self, TripError> {
        if self.after_sequence < 0 || !(1..=super::MAX_PAGE).contains(&self.limit) {
            return Err(TripError::Invalid("invalid recovery page"));
        }
        Ok(self)
    }
}
#[derive(Debug, Clone, Serialize)]
pub struct RecoveryPage {
    pub items: Vec<RecoveryEvent>,
    pub next_after_sequence: Option<i64>,
    pub has_more: bool,
}
