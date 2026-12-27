//! CORE-08.1. Early pickup supervision for trusted, tenant-scoped snapshots.
//! No reservation, release, rider notification or monetary side effects.
use super::{
    Assignment, TenantId, Trip, TripControl, TripError, TripState, MAX_ASSIGNMENT_ATTEMPTS,
};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Scope {
    pub tenant: TenantId,
    pub trip_id: Uuid,
    pub revision: i64,
    pub assignment: Assignment,
    pub graph: [u8; 32],
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Road {
    Clear,
    Congested,
    Unknown,
}
/// Distinct GPS fixes projected onto the same directed approach to the
/// confirmed pickup. Time is acquisition time, never polling time.
#[derive(Debug, Clone, Copy)]
pub struct Fix {
    pub scope: Scope,
    pub at_ms: i64,
    pub accuracy_m: u32,
    pub remaining_m: u32,
    pub eta_s: u32,
    pub road: Road,
    pub reliable_match: bool,
}
/// Already eligible, unclaimed candidate from dispatch. Not a reservation.
#[derive(Debug, Clone, Copy)]
pub struct Alternative {
    pub scope: Scope,
    pub vehicle: Assignment,
    pub at_ms: i64,
    pub eta_s: u32,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Advice {
    NotAccepted,
    ExistingReview,
    InsufficientHistory,
    RefreshTracking,
    NearPickup,
    Progress,
    ChangingApproach,
    TrafficDelay,
    CheckTraffic,
    CheckDriver,
    ReviewAlternative { session_id: Uuid, net_gain_s: u32 },
}
const WINDOW: i64 = 120_000;
const MAX_GAP: i64 = 30_000;
const FRESH: i64 = 15_000;
pub const HANDOVER_S: u32 = 60;
pub const MIN_GAIN_S: u32 = 120;

/// Pilot thresholds, not probabilities. Provide chronological history of
/// at most 256 fixes. Detect a sustained stall, not a single late ETA.
pub fn assess(
    tenant: TenantId,
    graph: [u8; 32],
    trip: &Trip,
    control: &TripControl,
    now: i64,
    fixes: &[Fix],
    backup: Option<Alternative>,
) -> Result<Advice, TripError> {
    control.validate(trip)?;
    if now < trip.updated_at_ms
        || trip.created_at_ms <= 0
        || trip.updated_at_ms < trip.created_at_ms
    {
        return Err(TripError::Unavailable);
    }
    if trip.state != TripState::Accepted {
        return Ok(Advice::NotAccepted);
    }
    if control.review_reason.is_some() || control.due_at_ms.is_some_and(|t| t <= now) {
        return Ok(Advice::ExistingReview);
    }
    if control.due_at_ms.is_none()
        || control.assignment_attempts < 1
        || trip.revision < 1
        || trip.terminal_reason.is_some()
    {
        return Err(TripError::Internal);
    }
    trip.request.validate()?;
    let assigned = trip.assignment.ok_or(TripError::Internal)?;
    assigned.validate()?;
    if fixes.len() > 256 || tenant.as_uuid().is_nil() {
        return Err(TripError::Invalid("invalid rescue input"));
    }
    let Some(last) = fixes.last() else {
        return Ok(Advice::InsufficientHistory);
    };
    let scope = Scope {
        tenant,
        trip_id: trip.request.id,
        revision: trip.revision,
        assignment: assigned,
        graph,
    };
    if scope.graph == [0; 32]
        || fixes.iter().any(|f| f.scope != scope)
        || backup.is_some_and(|b| b.scope != scope)
    {
        return Err(TripError::Conflict);
    }
    if last.at_ms > now
        || fixes[0].at_ms < trip.updated_at_ms
        || fixes.windows(2).any(|w| w[0].at_ms >= w[1].at_ms)
    {
        return Err(TripError::Invalid("invalid fix sequence"));
    }
    if now - last.at_ms > FRESH {
        return Ok(Advice::RefreshTracking);
    }
    let cut = last.at_ms - WINDOW;
    let start = fixes.partition_point(|f| f.at_ms <= cut);
    let recent = &fixes[start.saturating_sub(1)..];
    if recent.iter().any(|f| {
        !f.reliable_match
            || !(1..=25).contains(&f.accuracy_m)
            || f.eta_s > 86400
            || f.remaining_m > 500_000
            || (f.eta_s == 0 && f.remaining_m > 100)
    }) || recent.windows(2).any(|w| w[1].at_ms - w[0].at_ms > MAX_GAP)
    {
        return Ok(Advice::RefreshTracking);
    }
    // A single noisy sample just outside the pickup perimeter must not
    // trigger a switch. Require a clean recent approach window.
    if recent
        .iter()
        .any(|f| f.remaining_m <= 100 + f.accuracy_m || f.eta_s <= 60)
    {
        return Ok(Advice::NearPickup);
    }
    if start == 0 {
        return Ok(Advice::InsufficientHistory);
    }
    let first = recent[0];
    // Use the full spread to exclude detours or unstable projections. A
    // newly moving vehicle or improving ETA should not trigger replacement.
    let (lo, hi) = recent.iter().fold((u32::MAX, 0), |(lo, hi), f| {
        (lo.min(f.remaining_m), hi.max(f.remaining_m))
    });
    if first.remaining_m.saturating_sub(last.remaining_m) >= 40
        || recent.iter().any(|f| {
            f.remaining_m.saturating_sub(last.remaining_m) >= 40 && last.at_ms - f.at_ms <= 45_000
        })
    {
        return Ok(Advice::Progress);
    }
    // One delayed route refresh must not create a fictitious advantage.
    // Use at least two distinct fixes (gap bounded above) and cap small
    // upward changes at the minimum remaining ETA seen in the last 30 s.
    let floor_eta = recent
        .iter()
        .rev()
        .take_while(|f| last.at_ms - f.at_ms <= MAX_GAP)
        .map(|f| f.eta_s)
        .min()
        .ok_or(TripError::Internal)?;
    if hi - lo > 60
        || first.eta_s.saturating_sub(last.eta_s) >= 60
        || last.eta_s.saturating_sub(floor_eta) >= 60
    {
        return Ok(Advice::ChangingApproach);
    }
    if recent.iter().any(|f| f.road == Road::Congested) {
        return Ok(Advice::TrafficDelay);
    }
    if recent.iter().any(|f| f.road == Road::Unknown) {
        return Ok(Advice::CheckTraffic);
    }
    let Some(b) = backup else {
        return Ok(Advice::CheckDriver);
    };
    b.vehicle.validate()?;
    if b.at_ms < trip.updated_at_ms
        || b.at_ms > now
        || now - b.at_ms > FRESH
        || b.vehicle.session_id == assigned.session_id
        || b.vehicle.driver_id == assigned.driver_id
        || b.vehicle.vehicle_id == assigned.vehicle_id
        || !(1..=86400).contains(&b.eta_s)
        || control.assignment_attempts >= MAX_ASSIGNMENT_ATTEMPTS
        || control.request_deadline_ms.saturating_sub(now) <= i64::from(HANDOVER_S) * 1000
    {
        return Ok(Advice::CheckDriver);
    }
    // Discount elapsed incumbent ETA, never give stale backup data a head start.
    let elapsed_s = ((now - last.at_ms + 999) / 1000) as u32;
    let gain = floor_eta.saturating_sub(elapsed_s + b.eta_s + HANDOVER_S);
    if gain < MIN_GAIN_S {
        return Ok(Advice::CheckDriver);
    }
    Ok(Advice::ReviewAlternative {
        session_id: b.vehicle.session_id,
        net_gain_s: gain,
    })
}
