use super::*;
use spector_trip::{Action, Command, OperatorResolution, RecoveryCommand};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Match {
    pub vehicle: Assignment,
    pub pickup_s: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waiting {
    pub trip_id: Uuid,
    pub revision: i64,
    pub baseline: Option<Match>,
    pub protected: Option<Match>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keep {
    Supervision(Advice),
    FareNotTransferable,
    RetryBudget,
    UncertainTraffic,
    StaleBackup,
    OutsideEtaHorizon,
    NoEligibleBackup,
    InsufficientGain,
    Contended,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Keep(Keep),
    Review { alternative: Match, net_gain_s: u32 },
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recommendation {
    pub trip_id: Uuid,
    pub revision: i64,
    pub incumbent: Assignment,
    pub original: FareLock,
    pub decision: Decision,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchReview {
    pub reviewed_at_ms: i64,
    pub stamp: Stamp,
    pub waiting: Vec<Waiting>,
    pub pickups: Vec<Recommendation>,
    pub total_net_gain_s: u32,
}

fn to_match(c: &RankedCandidate) -> Match {
    Match {
        vehicle: Assignment {
            session_id: c.session_id,
            session_revision: c.session_revision,
            fleet_id: c.fleet_id,
            driver_id: c.driver_id,
            vehicle_id: c.vehicle_id,
        },
        pickup_s: c.quote.pickup_seconds as u32,
    }
}
fn match_for(plan: &Plan, id: Uuid) -> Result<Match, DispatchError> {
    plan.ranked
        .iter()
        .find(|c| c.vehicle_id == id)
        .map(to_match)
        .ok_or(DispatchError::Internal)
}

fn score(
    row: &Row,
    plan: &Plan,
    vehicles: &[Uuid],
    now: i64,
) -> Result<(Keep, Vec<Option<u32>>), DispatchError> {
    let p = row.pickup.as_ref().ok_or(DispatchError::Internal)?;
    let mut gains = vec![None; vehicles.len()];
    let check = |backup| {
        assess(
            row.stamp.tenant,
            row.stamp.graph,
            &row.trip,
            &row.control,
            now,
            &p.fixes,
            backup,
        )
    };
    let advice = check(None)?;
    if advice != Advice::CheckDriver {
        return Ok((Keep::Supervision(advice), gains));
    }
    let fix = p.fixes.last().ok_or(DispatchError::Internal)?;
    if p.transferable != Some(p.original) {
        return Ok((Keep::FareNotTransferable, gains));
    }
    if row.control.assignment_attempts >= MAX_ASSIGNMENT_ATTEMPTS
        || row.control.request_deadline_ms - now <= i64::from(HANDOVER_S) * 1000
    {
        return Ok((Keep::RetryBudget, gains));
    }
    if fix.eta_s > MAX_SECONDS {
        return Ok((Keep::OutsideEtaHorizon, gains));
    }
    if plan.ranked.is_empty() {
        return Ok((Keep::NoEligibleBackup, gains));
    }
    let mut reason = Keep::UncertainTraffic;
    for c in &plan.ranked {
        // A static road fallback must not trigger an intervention.
        if !matches!(
            c.quote.pickup_basis,
            EstimateBasis::Mixed | EstimateBasis::FleetProbes
        ) {
            continue;
        }
        if now - c.fix_recorded_at_ms > 15_000 {
            if reason == Keep::UncertainTraffic {
                reason = Keep::StaleBackup;
            }
            continue;
        }
        let m = to_match(c);
        let alt = Alternative {
            scope: fix.scope,
            vehicle: m.vehicle,
            at_ms: c.fix_recorded_at_ms,
            eta_s: m.pickup_s,
        };
        if let Advice::ReviewAlternative { net_gain_s, .. } = check(Some(alt))? {
            let j = vehicles
                .binary_search(&c.vehicle_id)
                .map_err(|_| DispatchError::Internal)?;
            gains[j] = Some(net_gain_s);
            reason = Keep::Contended;
        } else if reason != Keep::Contended {
            reason = Keep::InsufficientGain
        }
    }
    Ok((reason, gains))
}

/// Compare one closed dispatch cohort. The results are joint what-if
/// recommendations; no individual result authorizes a supply claim.
pub fn evaluate(snapshot: &Snapshot, now: i64) -> Result<BatchReview, DispatchError> {
    let snapshot::Checked { ordered, vehicles } = snapshot.check(now)?;
    let cut = ordered.partition_point(|(r, _)| r.pickup.is_none());
    let (queue, accepted) = ordered.split_at(cut);
    let mut waiting = Vec::new();
    for (_, plan) in queue {
        let mut costs = vec![None; vehicles.len()];
        for c in &plan.ranked {
            let j = vehicles
                .binary_search(&c.vehicle_id)
                .map_err(|_| DispatchError::Internal)?;
            costs[j] = Some(c.quote.pickup_seconds as u32);
        }
        waiting.push(costs);
    }
    let mut reasons = Vec::new();
    let mut gains = Vec::new();
    for (r, p) in accepted {
        let (keep, scores) = score(r, p, &vehicles, now)?;
        reasons.push(keep);
        gains.push(scores);
    }
    let allocation = allocate(&waiting, &gains)?;
    let mut result = BatchReview {
        reviewed_at_ms: now,
        stamp: snapshot.stamp,
        waiting: Vec::new(),
        pickups: Vec::new(),
        total_net_gain_s: 0,
    };
    for (i, (_, p)) in queue.iter().enumerate() {
        let lookup = |j: usize| match_for(p, vehicles[j]);
        result.waiting.push(Waiting {
            trip_id: p.trip_id,
            revision: p.request.expected_revision,
            baseline: allocation.baseline[i].map(lookup).transpose()?,
            protected: allocation.protected[i].map(lookup).transpose()?,
        });
    }
    for (i, (row, p)) in accepted.iter().enumerate() {
        let decision = if let Some(j) = allocation.replacements[i] {
            let net_gain_s = gains[i][j].ok_or(DispatchError::Internal)?;
            result.total_net_gain_s += net_gain_s;
            Decision::Review {
                alternative: match_for(p, vehicles[j])?,
                net_gain_s,
            }
        } else {
            Decision::Keep(reasons[i])
        };
        result.pickups.push(Recommendation {
            trip_id: p.trip_id,
            revision: p.request.expected_revision,
            incumbent: row.trip.assignment.ok_or(DispatchError::Internal)?,
            original: row.pickup.as_ref().ok_or(DispatchError::Internal)?.original,
            decision,
        });
    }
    Ok(result)
}

#[derive(Debug, Clone)]
pub struct Attestation {
    pub stamp: Stamp,
    pub reviewed_at_ms: i64,
    pub trip_id: Uuid,
    pub expected_backup: Assignment,
    pub expected_fare: FareLock,
    pub operator: RecoveryCommand,
    pub next_offer_id: Uuid,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfferPreview {
    pub trip_id: Uuid,
    pub previous_revision: i64,
    pub projected_revision: i64,
    pub replacement: Assignment,
    pub attempts_after: i64,
    pub original_deadline_ms: i64,
    pub fare: FareLock,
}

/// Dry run only. A separate authorized server operation must lock, compare
/// and apply *all* protected rows and claims atomically or roll back.
/// No intermediate Released state, command or mutable storage handle escapes.
pub fn preview(
    snapshot: &Snapshot,
    reviewed: &BatchReview,
    attestations: &[Attestation],
    now: i64,
) -> Result<Vec<OfferPreview>, DispatchError> {
    if attestations.is_empty()
        || attestations.len() > MAX_BATCH_TRIPS
        || reviewed.stamp != snapshot.stamp
    {
        return Err(DispatchError::Conflict);
    }
    // Verify the original evidence, then re-plan at the current clock.
    // The gain ticks down while the operator reads. Allow that only if
    // every selected pair is unchanged and still clears the minimum.
    if reviewed.reviewed_at_ms > now || *reviewed != evaluate(snapshot, reviewed.reviewed_at_ms)? {
        return Err(DispatchError::Conflict);
    }
    let current = evaluate(snapshot, now)?;
    let selected = |r: &Recommendation| match r.decision {
        Decision::Review { alternative, .. } => Some((r.trip_id, alternative)),
        _ => None,
    };
    if reviewed.waiting != current.waiting
        || !reviewed
            .pickups
            .iter()
            .filter_map(selected)
            .eq(current.pickups.iter().filter_map(selected))
    {
        return Err(DispatchError::Conflict);
    }
    let mut commands = BTreeSet::new();
    let mut approvals = BTreeMap::new();
    for a in attestations {
        if a.stamp != reviewed.stamp
            || a.reviewed_at_ms != reviewed.reviewed_at_ms
            || !commands.insert(a.operator.command_id)
            || !commands.insert(a.next_offer_id)
            || approvals.insert(a.trip_id, a).is_some()
        {
            return Err(DispatchError::Conflict);
        }
    }
    let mut offers = Vec::new();
    for r in &current.pickups {
        let Decision::Review { alternative, .. } = r.decision else {
            continue;
        };
        let a = approvals
            .remove(&r.trip_id)
            .ok_or(DispatchError::Conflict)?;
        if a.expected_backup != alternative.vehicle
            || a.expected_fare != r.original
            || a.operator.resolution != OperatorResolution::Reassign
        {
            return Err(DispatchError::Conflict);
        }
        let row = snapshot
            .rows
            .iter()
            .find(|x| x.trip.request.id == r.trip_id)
            .ok_or(DispatchError::Internal)?;
        let (_, release) = a.operator.resolve(&row.trip, &row.control, now)?;
        let released = row.trip.transition(&release, now, None)?;
        let assign = Command {
            command_id: a.next_offer_id,
            expected_revision: released.revision,
            transition: Action::Assign {
                session_id: alternative.vehicle.session_id,
                expected_session_revision: alternative.vehicle.session_revision,
                max_pickup_distance_m: f64::from(row.request.radius_m),
            },
        };
        let mut control = row.control.clone();
        control.trip_revision = released.revision;
        control.due_at_ms = Some(control.request_deadline_ms);
        control.guard(&released, &assign.transition, now)?;
        let offered = released.transition(&assign, now, Some(alternative.vehicle))?;
        if offered.state != TripState::Assigned || offered.request != row.trip.request {
            return Err(DispatchError::Internal);
        }
        offers.push(OfferPreview {
            trip_id: r.trip_id,
            previous_revision: r.revision,
            projected_revision: offered.revision,
            replacement: alternative.vehicle,
            attempts_after: control.assignment_attempts + 1,
            original_deadline_ms: control.request_deadline_ms,
            fare: r.original,
        });
    }
    if !approvals.is_empty() {
        return Err(DispatchError::Conflict);
    }
    Ok(offers)
}

/// Sensitivity only: minimum absolute uplift in completion probability
/// (basis points) to cover unconditional extra cost. No ETA->revenue model.
/// None means even +100 percentage points cannot break even.
pub fn break_even_uplift_bp(
    margin_if_completed_halalas: u64,
    incremental_cost_halalas: u64,
) -> Result<Option<u16>, DispatchError> {
    if margin_if_completed_halalas == 0 {
        return Err(DispatchError::Invalid(
            "positive contribution margin required",
        ));
    }
    let bp = (u128::from(incremental_cost_halalas) * 10_000)
        .div_ceil(u128::from(margin_if_completed_halalas));
    Ok((bp <= 10_000).then_some(bp as u16))
}
