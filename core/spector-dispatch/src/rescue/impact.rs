//! CORE-08.3. Read-only reconciliation of frozen pilot enrolments, shadow
//! decisions, actual trip history and operator-confirmed SAR contributions.
//! Inputs come from a trusted adapter. The output is descriptive and aggregate.
use super::{
    evaluate, valid_utc_ms, Decision, DispatchError, FareLock, Keep, RuntimeMode, Snapshot, Stamp,
    TenantId, Trip, TripState, Uuid, PLAN_TTL_MS,
};
use spector_trip::{rescue::Advice, CancellationReason, JournalEntry};
use std::collections::{BTreeMap, BTreeSet};

mod journal;
mod measures;
pub use measures::*;

pub const IMPACT_POLICY: &str = "ride-rescue-outcomes-v1";
pub const MAX_ORDERS: usize = 50_000;
const MAX_OBSERVATIONS: usize = 100_000;
const MAX_SIGNALS: usize = 500_000;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ScopeKey {
    pub study_id: Uuid,
    pub tenant: TenantId,
    pub mode: RuntimeMode,
    pub region: String,
    pub graph: [u8; 32],
}

impl ScopeKey {
    fn validate(&self) -> Result<(), DispatchError> {
        if self.study_id.is_nil()
            || self.tenant.as_uuid().is_nil()
            || self.graph == [0; 32]
            || !(1..=48).contains(&self.region.len())
            || !self
                .region
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        {
            return Err(DispatchError::Invalid("pilot scope"));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Design {
    /// Run under current operations only. No cross-arm estimates.
    Shadow,
    /// Arms and blocks are externally preassigned. No inference of randomization.
    Controlled,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arm {
    Standard,
    Assisted,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Waiting,
    Accepted,
}

#[derive(Clone, Debug)]
pub struct Study {
    pub scope: ScopeKey,
    pub design: Design,
    /// Half-open enrolment interval. All participants have the same follow-up.
    pub opens_at_ms: i64,
    pub closes_at_ms: i64,
    pub follow_up_ms: i64,
    /// Count from an independent frozen roster, before filtering for outcomes.
    pub expected_orders: usize,
    pub min_per_arm: usize,
}

impl Study {
    fn validate(&self, now: i64) -> Result<(), DispatchError> {
        self.scope.validate()?;
        if !valid_utc_ms(now)
            || !valid_utc_ms(self.opens_at_ms)
            || self.opens_at_ms >= self.closes_at_ms
            || now < self.opens_at_ms
            || self.follow_up_ms <= 0
            || !valid_utc_ms(self.closes_at_ms.saturating_add(self.follow_up_ms))
            || !(1..=MAX_ORDERS).contains(&self.expected_orders)
            || !(crate::REPORT_MIN_COHORT..=MAX_ORDERS).contains(&self.min_per_arm)
        {
            return Err(DispatchError::Invalid("study window, size or threshold"));
        }
        Ok(())
    }
}

/// One immutable entry per order, even if it later changes drivers or roles.
/// A whole interacting batch must belong to one preassigned block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Enrollment {
    pub scope: ScopeKey,
    pub trip_id: Uuid,
    pub arm: Arm,
    pub role: Role,
    pub block_id: Uuid,
    pub at_ms: i64,
    pub revision: i64,
}

/// A closed, per-order accounting statement. Costs are incremental and
/// excluded from margin_before_cost_halalas. Losses and refunds are signed.
/// Never substitute the quoted passenger fare for a reconciled contribution.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Settlement {
    pub study_id: Uuid,
    pub tenant: TenantId,
    pub mode: RuntimeMode,
    pub trip_id: Uuid,
    pub receipt_id: Uuid,
    pub final_revision: i64,
    pub posted_at_ms: i64,
    pub margin_before_cost_halalas: i64,
    pub rescue_cost_halalas: u64,
    pub driver_net_halalas: i64,
    pub empty_m: u64,
}

#[derive(Clone)]
pub struct Record {
    pub scope: ScopeKey,
    pub trip_id: Uuid,
    pub journal: Vec<JournalEntry>,
    pub settlement: Option<Settlement>,
}

impl Record {
    fn same(&self, other: &Self) -> bool {
        self.scope == other.scope
            && self.trip_id == other.trip_id
            && self.settlement == other.settlement
            && self.journal.len() == other.journal.len()
            && self.journal.iter().zip(&other.journal).all(|(a, b)| {
                a.revision == b.revision
                    && a.occurred_at_ms == b.occurred_at_ms
                    && a.command == b.command
                    && a.result == b.result
            })
    }
}

/// Opaque in-process evidence. Do not log or persist trip snapshots.
/// No public constructor accepts a caller's hand-edited savings or choice.
#[derive(Clone, PartialEq)]
pub struct Observation {
    scope: ScopeKey,
    review: super::BatchReview,
    trips: BTreeMap<Uuid, Trip>,
}

impl Observation {
    pub fn capture(
        scope: &ScopeKey,
        snapshot: &Snapshot,
        now_ms: i64,
    ) -> Result<Self, DispatchError> {
        scope.validate()?;
        let stamp = snapshot.stamp;
        if stamp.tenant != scope.tenant || stamp.mode != scope.mode || stamp.graph != scope.graph {
            return Err(DispatchError::Conflict);
        }
        let review = evaluate(snapshot, now_ms)?;
        let trips = snapshot
            .rows
            .iter()
            .map(|r| (r.trip.request.id, r.trip.clone()))
            .collect();
        Ok(Self {
            scope: scope.clone(),
            review,
            trips,
        })
    }
}

#[derive(Clone, Copy)]
struct Signal<'a> {
    trip: &'a Trip,
    stamp: Stamp,
    review_ms: i64,
    choice: Option<Decision>,
}

struct Order<'a> {
    entry: &'a Enrollment,
    signals: Vec<Signal<'a>>,
    record: Option<&'a Record>,
    fare: Option<FareLock>,
}

fn roster<'a>(
    study: &Study,
    entries: &'a [Enrollment],
    now: i64,
) -> Result<BTreeMap<Uuid, Order<'a>>, DispatchError> {
    let mut orders = BTreeMap::<Uuid, Order>::new();
    let mut blocks = BTreeMap::new();
    for e in entries {
        if e.scope != study.scope
            || e.trip_id.is_nil()
            || e.block_id.is_nil()
            || e.revision < 1
            || !(study.opens_at_ms..study.closes_at_ms).contains(&e.at_ms)
            || e.at_ms > now
            || (study.design == Design::Shadow && e.arm != Arm::Standard)
            || blocks
                .insert(e.block_id, e.arm)
                .is_some_and(|prior| prior != e.arm)
        {
            return Err(DispatchError::Conflict);
        }
        if let Some(prior) = orders.get(&e.trip_id) {
            if prior.entry != e {
                return Err(DispatchError::Conflict);
            }
            continue;
        }
        orders.insert(
            e.trip_id,
            Order {
                entry: e,
                signals: Vec::new(),
                record: None,
                fare: None,
            },
        );
    }
    if orders.len() != study.expected_orders {
        return Err(DispatchError::Invalid(
            "incomplete or expanded enrolment roster",
        ));
    }
    Ok(orders)
}

fn link_observations<'a>(
    study: &Study,
    orders: &mut BTreeMap<Uuid, Order<'a>>,
    batches: &'a [Observation],
    now: i64,
) -> Result<(), DispatchError> {
    let mut seen = BTreeMap::new();
    let mut n = 0;
    for obs in batches {
        let r = &obs.review;
        if obs.scope != study.scope || r.reviewed_at_ms > now {
            return Err(DispatchError::Conflict);
        }
        if let Some(prior) = seen.insert(r.stamp.snapshot_id, obs) {
            if prior != obs {
                return Err(DispatchError::Conflict);
            }
            continue;
        }
        n += obs.trips.len();
        if n > MAX_SIGNALS {
            return Err(DispatchError::Invalid("pilot signal limit"));
        }
        let mut block = None;
        for (id, trip) in &obs.trips {
            let order = orders.get_mut(id).ok_or(DispatchError::Conflict)?;
            let e = order.entry;
            if block.replace(e.block_id).is_some_and(|b| b != e.block_id)
                || r.stamp.at_ms < e.at_ms
                || r.reviewed_at_ms > e.at_ms + study.follow_up_ms
                || trip.revision < e.revision
            {
                return Err(DispatchError::Conflict);
            }
            let p = r.pickups.iter().find(|p| p.trip_id == *id);
            if let Some(p) = p {
                if order
                    .fare
                    .replace(p.original)
                    .is_some_and(|f| f != p.original)
                {
                    return Err(DispatchError::Conflict);
                }
            }
            order.signals.push(Signal {
                trip,
                stamp: r.stamp,
                review_ms: r.reviewed_at_ms,
                choice: p.map(|p| p.decision),
            });
        }
    }
    Ok(())
}

fn link_records<'a>(
    study: &Study,
    orders: &mut BTreeMap<Uuid, Order<'a>>,
    records: &'a [Record],
    now: i64,
) -> Result<(), DispatchError> {
    let mut receipts = BTreeSet::new();
    for record in records {
        if record.scope != study.scope {
            return Err(DispatchError::Conflict);
        }
        let order = orders
            .get_mut(&record.trip_id)
            .ok_or(DispatchError::Conflict)?;
        if let Some(previous) = order.record {
            if !previous.same(record) {
                return Err(DispatchError::Conflict);
            }
            continue;
        }
        journal::validate(&record.journal, record.trip_id, now)?;
        let last = record.journal.last().ok_or(DispatchError::Conflict)?;
        if let Some(f) = record.settlement {
            if f.study_id != study.scope.study_id
                || f.tenant != study.scope.tenant
                || f.mode != study.scope.mode
                || !last.result.state.terminal()
                || f.trip_id != record.trip_id
                || f.receipt_id.is_nil()
                || f.final_revision != last.revision
                || !(last.occurred_at_ms..=now).contains(&f.posted_at_ms)
                || !receipts.insert(f.receipt_id)
            {
                return Err(DispatchError::Conflict);
            }
        }
        order.record = Some(record);
    }
    Ok(())
}

// Equal database timestamps are disambiguated by the anchored revision.
fn check_anchor(
    entries: &[JournalEntry],
    rev: i64,
    at: i64,
    through: i64,
) -> Result<&Trip, DispatchError> {
    let index = usize::try_from(rev)
        .ok()
        .and_then(|v| v.checked_sub(1))
        .ok_or(DispatchError::Conflict)?;
    let t = &entries.get(index).ok_or(DispatchError::Conflict)?.result;
    if t.updated_at_ms > at
        || entries
            .get(index + 1)
            .is_some_and(|n| n.occurred_at_ms < through)
    {
        return Err(DispatchError::Conflict);
    }
    Ok(t)
}

impl Order<'_> {
    fn reconcile(&mut self, study: &Study) -> Result<Facts, DispatchError> {
        let mut facts = Facts::default();
        self.signals
            .sort_by_key(|s| (s.review_ms, s.stamp.at_ms, s.stamp.snapshot_id));
        let mut episodes = BTreeSet::new();
        for s in &self.signals {
            if let Some(choice) = s.choice {
                facts.screened = true;
                match choice {
                    Decision::Review { net_gain_s, .. } => {
                        episodes.insert(s.trip.revision);
                        facts.first_gain_s.get_or_insert(net_gain_s);
                    }
                    Decision::Keep(Keep::Contended) => facts.contended = true,
                    Decision::Keep(Keep::FareNotTransferable) => facts.fare_blocked = true,
                    Decision::Keep(
                        Keep::StaleBackup
                        | Keep::UncertainTraffic
                        | Keep::Supervision(
                            Advice::CheckTraffic
                            | Advice::RefreshTracking
                            | Advice::InsufficientHistory,
                        ),
                    ) => facts.uncertain = true,
                    _ => {}
                }
            } else {
                facts.in_queue = true;
            }
        }
        facts.recommended_revisions = episodes.len();
        let Some(record) = self.record else {
            return Ok(facts);
        };
        let full = &record.journal;
        let e = self.entry;
        let anchor = check_anchor(full, e.revision, e.at_ms, e.at_ms)?;
        if !matches!(
            (e.role, anchor.state),
            (Role::Accepted, TripState::Accepted) | (Role::Waiting, TripState::Requested)
        ) {
            return Err(DispatchError::Conflict);
        }
        let end = e.at_ms + study.follow_up_ms;
        let rows = &full[..full.partition_point(|j| j.occurred_at_ms <= end)];
        for s in &self.signals {
            if check_anchor(rows, s.trip.revision, s.stamp.at_ms, s.review_ms)? != s.trip {
                return Err(DispatchError::Conflict);
            }
            if let Some(Decision::Review { alternative, .. }) = s.choice {
                let release_and_offer_in_time = rows
                    .iter()
                    .find(|x| x.revision == s.trip.revision + 2)
                    .is_some_and(|offer| offer.occurred_at_ms <= s.stamp.at_ms + PLAN_TTL_MS);
                let accepted = release_and_offer_in_time
                    && journal::matched_replacement(
                        rows,
                        s.trip.revision,
                        s.review_ms,
                        alternative.vehicle,
                    );
                if accepted {
                    facts.matched = true;
                    // An intervening release breaks attribution even if the same
                    // vehicle is offered again later. Revisions are contiguous.
                    facts.kept_replacement |= rows
                        .iter()
                        .skip_while(|j| j.revision <= s.trip.revision + 3)
                        .all(|j| j.result.assignment == Some(alternative.vehicle));
                }
            }
        }
        let last = rows.last().ok_or(DispatchError::Conflict)?;
        facts.state = Some(last.result.state);
        facts.rider_cancelled =
            last.result.terminal_reason == Some(CancellationReason::RiderCancelled);
        // From the original request, including time lost on earlier assignments.
        let created = anchor.created_at_ms;
        facts.wait_ms = rows
            .iter()
            .find(|j| j.result.state == TripState::Arrived)
            .map(|j| j.occurred_at_ms - created);
        facts.boarding_ms = rows
            .iter()
            .find(|j| j.result.state == TripState::InProgress)
            .map(|j| j.occurred_at_ms - created);
        if last.result.state.terminal() {
            facts.statement = record.settlement;
        }
        Ok(facts)
    }
}

/// Rebuild a report at a fixed information cutoff. Replays of identical rows
/// are harmless. Supply one current record per trip and all registered orders,
/// even for failed recommendations or missing outcomes. No writes occur.
pub fn report(
    study: &Study,
    entries: &[Enrollment],
    observations: &[Observation],
    records: &[Record],
    as_of_ms: i64,
) -> Result<Report, DispatchError> {
    study.validate(as_of_ms)?;
    if entries.len() > 2 * MAX_ORDERS
        || records.len() > 2 * MAX_ORDERS
        || observations.len() > MAX_OBSERVATIONS
    {
        return Err(DispatchError::Invalid("pilot input budget"));
    }
    let mut orders = roster(study, entries, as_of_ms)?;
    link_observations(study, &mut orders, observations, as_of_ms)?;
    link_records(study, &mut orders, records, as_of_ms)?;
    let mut standard = Group::default();
    let mut assisted = Group::default();
    for order in orders.values_mut() {
        let facts = order.reconcile(study)?;
        let group = match order.entry.arm {
            Arm::Standard => &mut standard,
            Arm::Assisted => &mut assisted,
        };
        group.add(order.entry, &facts);
    }
    Ok(Report::build(study, standard, assisted, as_of_ms))
}
