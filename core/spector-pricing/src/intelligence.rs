//! Conditional commercial terms, terminal statements and external reconciliation.
//! One canonical fare calculation; no autonomous pricing, metering or payments.
use super::*;
use spector_trip::{Action, CancellationReason, JournalEntry};

pub const MAX_SETTLEMENT_EVENTS: usize = 128;
pub const MAX_RECEIPT_HALALAS: u64 = 20_000_000;
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FareZone {
    pub lon_e6: i32,
    pub lat_e6: i32,
    pub radius_m: u32,
}
impl FareZone {
    fn center(self) -> Coordinate {
        Coordinate {
            lon: f64::from(self.lon_e6) / 1_000_000.,
            lat: f64::from(self.lat_e6) / 1_000_000.,
        }
    }
    fn valid(self) -> bool {
        self.center().validate().is_ok()
            && self.center().in_saudi_envelope()
            && (10..=50_000).contains(&self.radius_m)
    }
    fn contains(self, point: Coordinate) -> bool {
        point.validate().is_ok()
            && point.in_saudi_envelope()
            && self.center().distance_m(point) <= f64::from(self.radius_m)
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum FareScope {
    Local {
        area: FareZone,
    },
    Airport {
        airport_iata: String,
        pickup: FareZone,
        dropoff: FareZone,
    },
    Intercity {
        pickup: FareZone,
        dropoff: FareZone,
    },
}
impl FareScope {
    fn zones(&self) -> (FareZone, FareZone) {
        match self {
            Self::Local { area } => (*area, *area),
            Self::Airport {
                pickup, dropoff, ..
            }
            | Self::Intercity { pickup, dropoff } => (*pickup, *dropoff),
        }
    }
    fn valid(&self) -> bool {
        let (a, b) = self.zones();
        if !a.valid() || !b.valid() {
            return false;
        }
        match self {
            Self::Local { .. } => true,
            Self::Airport { airport_iata, .. } => {
                airport_iata.len() == 3
                    && airport_iata.bytes().all(|c| c.is_ascii_uppercase())
                    && a.radius_m <= 5000
                    && a.center().distance_m(b.center()) > f64::from(a.radius_m + b.radius_m)
            }
            Self::Intercity { .. } => {
                a.center().distance_m(b.center()) > f64::from(a.radius_m + b.radius_m)
            }
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PriceModel {
    DistanceTime,
    Fixed,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FeeLine {
    pub code: String,
    pub amount_halalas: u64,
    pub approval_ref: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdjustmentAuthorization {
    pub reason_code: String,
    pub approval_ref: String,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdapterKind {
    Cash,
    Psp,
    Meter,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Adapter {
    pub id: String,
    pub kind: AdapterKind,
    pub approval_ref: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FareTerms {
    pub schema_version: u32,
    pub currency: String,
    pub scope: FareScope,
    pub price_model: PriceModel,
    pub max_route_m: u64,
    pub max_route_seconds: u64,
    pub max_snap_m: u32,
    /// Final gross ceiling, in contrast to v1's nominal price limit.
    pub rider_ceiling_halalas: u64,
    /// Itemized flat fees already included in the v1 booking component.
    pub fees: Vec<FeeLine>,
    pub adjustment: Option<AdjustmentAuthorization>,
    /// Observed waiting is disclosed, never added to an accepted upfront price.
    pub waiting_grace_seconds: u32,
    pub waiting_per_minute_halalas: u64,
    /// Only a documented rider cancel after arrival and grace can trigger this.
    pub cancellation_grace_seconds: u32,
    pub cancellation_nominal_halalas: u64,
    pub adapters: Vec<Adapter>,
}
impl FareTerms {
    pub(super) fn validate(&self, tariff: &Tariff, mode: RuntimeMode) -> Result<(), FareError> {
        if self.schema_version != 2
            || self.currency != CURRENCY
            || !self.scope.valid()
            || !(1..=MAX_METERS).contains(&self.max_route_m)
            || !(1..=MAX_SECONDS).contains(&self.max_route_seconds)
            || !(1..=100).contains(&self.max_snap_m)
            || !(1..=MAX_RECEIPT_HALALAS).contains(&self.rider_ceiling_halalas)
            || self.fees.len() > 8
            || self.adapters.len() > 8
            || self.waiting_grace_seconds > 3600
            || self.waiting_per_minute_halalas > MAX_HALALAS
            || !(1..=3600).contains(&self.cancellation_grace_seconds)
            || self.cancellation_nominal_halalas > MAX_HALALAS
            || self.fees.iter().enumerate().any(|(i, f)| {
                !opaque_ref(&f.code)
                    || !opaque_ref(&f.approval_ref)
                    || !(1..=MAX_HALALAS).contains(&f.amount_halalas)
                    || self.fees[..i].iter().any(|v| v.code == f.code)
            })
            || self.adapters.iter().enumerate().any(|(i, a)| {
                !opaque_ref(&a.id)
                    || !opaque_ref(&a.approval_ref)
                    || self.adapters[..i].iter().any(|v| v.id == a.id)
            })
        {
            return Err(FareError::Invalid(
                "invalid v2 fare terms, scope, limits, fees or adapters",
            ));
        }
        if self.fees.iter().map(|f| f.amount_halalas).sum::<u64>() != tariff.booking_halalas
            || (tariff.multiplier_bps > 10_000) != self.adjustment.is_some()
            || self
                .adjustment
                .as_ref()
                .is_some_and(|v| !opaque_ref(&v.approval_ref) || !opaque_ref(&v.reason_code))
            || (self.price_model == PriceModel::Fixed
                && (tariff.kind != FareKind::AppUpfront
                    || tariff.base_halalas == 0
                    || tariff.per_km_halalas != 0
                    || tariff.per_minute_halalas != 0
                    || tariff.multiplier_bps != 10_000
                    || tariff.max_multiplier_bps != 10_000
                    || tariff.fixed_discount_halalas != 0
                    || tariff.base_halalas + tariff.booking_halalas < tariff.min_halalas
                    || tariff.base_halalas + tariff.booking_halalas > tariff.max_halalas))
            || (tariff.kind == FareKind::MeterEstimate
                && (self.cancellation_nominal_halalas != 0
                    || self.waiting_per_minute_halalas != tariff.per_minute_halalas
                    || !self.adapters.iter().any(|a| a.kind == AdapterKind::Meter)))
            || (tariff.kind == FareKind::AppUpfront
                && self.adapters.iter().any(|a| a.kind == AdapterKind::Meter))
            || self.cancellation_nominal_halalas > tariff.max_halalas
            || tax_amount(tariff, tariff.max_halalas)?.2 > self.rider_ceiling_halalas
        {
            return Err(FareError::Invalid(
                "v2 fee, adjustment, fixed fare, meter or gross ceiling conflict",
            ));
        }
        check_source(tariff.source, mode)
    }
    pub(super) fn match_coordinates(
        &self,
        origin: Coordinate,
        destination: Coordinate,
    ) -> Result<(), FareError> {
        let (a, b) = self.scope.zones();
        if !a.contains(origin) || !b.contains(destination) {
            return Err(FareError::Conflict);
        }
        Ok(())
    }
    pub(super) fn match_route(&self, e: &Evidence) -> Result<(), FareError> {
        let (a, b) = self.scope.zones();
        let s = e.snaps.as_ref().ok_or(FareError::Conflict)?;
        if e.distance_m > self.max_route_m
            || e.driving_seconds > self.max_route_seconds
            || !a.contains(e.origin)
            || !a.contains(s.origin)
            || !b.contains(e.destination)
            || !b.contains(s.destination)
            || e.origin.distance_m(s.origin) > f64::from(self.max_snap_m)
            || e.destination.distance_m(s.destination) > f64::from(self.max_snap_m)
        {
            return Err(FareError::Conflict);
        }
        Ok(())
    }
    fn adapter(&self, id: &str, kind: AdapterKind) -> Result<(), FareError> {
        if self.adapters.iter().any(|a| a.id == id && a.kind == kind) {
            Ok(())
        } else {
            Err(FareError::ApprovalRequired)
        }
    }
}
pub(super) fn check_source(source: PolicySource, mode: RuntimeMode) -> Result<(), FareError> {
    if matches!(
        (source, mode),
        (PolicySource::OperatorAttested, RuntimeMode::Production)
            | (PolicySource::Synthetic, RuntimeMode::Sandbox)
    ) {
        Ok(())
    } else {
        Err(FareError::ApprovalRequired)
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RouteSnaps {
    pub origin: Coordinate,
    pub destination: Coordinate,
}

/// Same tax arithmetic as the main fare; no liability or tax invoice assertion.
pub(super) fn tax_amount(t: &Tariff, nominal: u64) -> Result<(u64, u64, u64), FareError> {
    Ok(match t.tax.mode {
        TaxMode::Inclusive => {
            let net = rounded(nominal, BPS, BPS + u64::from(t.tax.vat_bps))?;
            (net, nominal - net, nominal)
        }
        TaxMode::Exclusive => {
            let vat = rounded(nominal, u64::from(t.tax.vat_bps), BPS)?;
            (
                nominal,
                vat,
                nominal.checked_add(vat).ok_or(FareError::Internal)?,
            )
        }
        TaxMode::NotCharged => (nominal, 0, nominal),
    })
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Waiting {
    pub arrived_at_ms: i64,
    pub ended_at_ms: i64,
    pub observed_seconds: u64,
    pub beyond_grace_seconds: u64,
    /// Scenario cost only, deliberately excluded from the promised amount.
    pub indicative_halalas: u64,
}
fn wait_window(trip: &Trip, journal: &[JournalEntry]) -> Option<(i64, i64)> {
    let last = journal.first()?;
    if last.result != *trip
        || last.revision != trip.revision
        || last.occurred_at_ms != trip.updated_at_ms
    {
        return None;
    }
    let (end, arrived) = match (&last.command.as_ref()?.transition, trip.state) {
        (Action::Complete, TripState::Completed) | (Action::Abort { .. }, TripState::Aborted) => {
            let start = journal.get(1)?;
            if !matches!(start.command.as_ref()?.transition, Action::Start)
                || start.result.state != TripState::InProgress
                || start.revision != trip.revision - 1
                || start.result.revision != start.revision
                || start.occurred_at_ms != start.result.updated_at_ms
                || start.occurred_at_ms > last.occurred_at_ms
                || start.result.assignment != trip.assignment
            {
                return None;
            }
            (start, journal.get(2)?)
        }
        (Action::Cancel { .. }, TripState::Cancelled) => (last, journal.get(1)?),
        _ => return None,
    };
    if arrived.revision != end.revision - 1
        || arrived.result.revision != arrived.revision
        || arrived.result.state != TripState::Arrived
        || !matches!(arrived.command.as_ref()?.transition, Action::Arrive)
        || arrived.result.request != trip.request
        || end.result.request != trip.request
        || arrived.result.assignment.is_none()
        || arrived.result.assignment != end.result.assignment
        || arrived.occurred_at_ms != arrived.result.updated_at_ms
        || arrived.occurred_at_ms <= 0
        || arrived.occurred_at_ms > end.occurred_at_ms
        || end.occurred_at_ms - arrived.occurred_at_ms > MAX_SECONDS as i64 * 1000
    {
        return None;
    }
    Some((arrived.occurred_at_ms, end.occurred_at_ms))
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MeterReceipt {
    pub adapter_id: String,
    pub external_ref: String,
    pub currency: String,
    pub source: PolicySource,
    /// Operator-attested external total, not an actual payment confirmation.
    pub total_halalas: u64,
    pub observed_at_ms: i64,
    pub distance_m: Option<u64>,
    pub waiting_seconds: Option<u64>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StatementRequest {
    pub expected_revision: i64,
    pub quote_id: Uuid,
    pub meter: Option<MeterReceipt>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StatementBasis {
    AcceptedUpfront,
    CancellationFee,
    CancelledNoFee,
    ExternalMeter,
    AbortedReview,
    MeterCeilingReview,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Charge {
    pub net_halalas: u64,
    pub vat_halalas: u64,
    pub total_halalas: u64,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Statement {
    pub schema_version: u32,
    pub request: StatementRequest,
    pub trip_id: Uuid,
    pub tariff_id: Uuid,
    pub tariff_version: u32,
    pub source: PolicySource,
    pub currency: String,
    pub basis: StatementBasis,
    pub quoted_total_halalas: u64,
    pub quote_binding: bool,
    pub charge: Option<Charge>,
    pub external_meter_delta_halalas: Option<i64>,
    pub waiting: Option<Waiting>,
    pub cancellation_reason: Option<CancellationReason>,
    pub created_at_ms: i64,
    pub fiscal_receipt_issued: bool,
}
pub fn statement(
    trip: &Trip,
    req: StatementRequest,
    q: &Quote,
    accepted: Option<&Acceptance>,
    journal: &[JournalEntry],
    mode: RuntimeMode,
    now: i64,
) -> Result<Statement, FareError> {
    if req.expected_revision < 1 || req.quote_id.is_nil() {
        return Err(FareError::Invalid("invalid statement identity"));
    }
    if trip.revision != req.expected_revision
        || !trip.state.terminal()
        || q.trip_id != trip.request.id
        || q.request.quote_id != req.quote_id
        || q.currency != CURRENCY
        || q.issued_at_ms > trip.updated_at_ms
        || now < trip.updated_at_ms
        || q.tariff.service_class != trip.request.service_class
        || accepted.is_some_and(|a| a.quote != *q || a.accepted_at_ms > trip.updated_at_ms)
    {
        return Err(FareError::Conflict);
    }
    let t = &q.tariff;
    t.validate(mode)?;
    let terms = t.terms.as_ref();
    let window = wait_window(trip, journal);
    let waiting = window
        .zip(terms)
        .map(|((a, b), p)| -> Result<Waiting, FareError> {
            let seconds = ((b - a) / 1000) as u64;
            let beyond = seconds.saturating_sub(u64::from(p.waiting_grace_seconds));
            Ok(Waiting {
                arrived_at_ms: a,
                ended_at_ms: b,
                observed_seconds: seconds,
                beyond_grace_seconds: beyond,
                indicative_halalas: rounded(p.waiting_per_minute_halalas, beyond, 60)?,
            })
        })
        .transpose()?;
    let from_nominal = |n| -> Result<Charge, FareError> {
        let (net, vat, total) = tax_amount(t, n)?;
        Ok(Charge {
            net_halalas: net,
            vat_halalas: vat,
            total_halalas: total,
        })
    };
    let mut delta = None;
    let (basis, charge) = match (trip.state, q.binding_upfront, req.meter.as_ref()) {
        (TripState::Completed, true, None) if accepted.is_some() => (
            StatementBasis::AcceptedUpfront,
            Some(Charge {
                net_halalas: q.breakdown.net_halalas,
                vat_halalas: q.breakdown.vat_halalas,
                total_halalas: q.breakdown.total_halalas,
            }),
        ),
        (TripState::Cancelled, true, None) if accepted.is_some() => {
            let mut n = 0;
            if let (Some(p), Some(a), Some((arrived, end))) = (terms, accepted, window) {
                if trip.terminal_reason == Some(CancellationReason::RiderCancelled)
                    && a.accepted_at_ms <= arrived
                    && end - arrived >= i64::from(p.cancellation_grace_seconds) * 1000
                {
                    // Never exceed promised gross fare even after rounding.
                    n = p
                        .cancellation_nominal_halalas
                        .min(q.breakdown.nominal_halalas);
                }
            }
            (
                if n == 0 {
                    StatementBasis::CancelledNoFee
                } else {
                    StatementBasis::CancellationFee
                },
                Some(from_nominal(n)?),
            )
        }
        (TripState::Cancelled, _, None) if accepted.is_none() => {
            (StatementBasis::CancelledNoFee, Some(from_nominal(0)?))
        }
        (TripState::Aborted, _, None) if q.binding_upfront == accepted.is_some() => {
            (StatementBasis::AbortedReview, None)
        }
        (TripState::Completed, false, Some(m)) if accepted.is_none() => {
            let p = terms.ok_or(FareError::ApprovalRequired)?;
            check_source(m.source, mode)?;
            p.adapter(&m.adapter_id, AdapterKind::Meter)?;
            if m.currency != CURRENCY
                || !opaque_ref(&m.external_ref)
                || m.total_halalas > MAX_RECEIPT_HALALAS
                || !(trip.created_at_ms..=now).contains(&m.observed_at_ms)
                || m.observed_at_ms < trip.updated_at_ms
                || m.distance_m.is_some_and(|v| v > MAX_METERS)
                || m.waiting_seconds.is_some_and(|v| v > MAX_SECONDS)
            {
                return Err(FareError::Invalid("invalid external meter confirmation"));
            }
            delta = Some(m.total_halalas as i64 - q.breakdown.total_halalas as i64);
            if m.total_halalas > p.rider_ceiling_halalas {
                (StatementBasis::MeterCeilingReview, None)
            } else {
                // External gross amount has no trusted fiscal breakdown; do not invent VAT.
                (StatementBasis::ExternalMeter, None)
            }
        }
        _ => return Err(FareError::Conflict),
    };
    Ok(Statement {
        schema_version: 2,
        request: req,
        trip_id: trip.request.id,
        tariff_id: t.id,
        tariff_version: t.version,
        source: t.source,
        currency: CURRENCY.into(),
        basis,
        quoted_total_halalas: q.breakdown.total_halalas,
        quote_binding: q.binding_upfront,
        charge,
        external_meter_delta_halalas: delta,
        waiting,
        cancellation_reason: trip.terminal_reason,
        created_at_ms: now,
        fiscal_receipt_issued: false,
    })
}
impl Statement {
    /// Gross expected for reconciliation only. Meter actual is operator-reported,
    /// not the prior estimate, not a fiscal charge. Review states are unknown.
    pub fn expected_gross(&self) -> Option<u64> {
        match self.basis {
            StatementBasis::ExternalMeter => self.request.meter.as_ref().map(|m| m.total_halalas),
            _ => self.charge.as_ref().map(|c| c.total_halalas),
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum SettlementAction {
    Received,
    Refunded { original_event_id: Uuid },
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SettlementRequest {
    pub event_id: Uuid,
    pub adapter_id: String,
    pub adapter_kind: AdapterKind,
    pub external_ref: String,
    pub currency: String,
    pub source: PolicySource,
    pub amount_halalas: u64,
    pub observed_at_ms: i64,
    pub action: SettlementAction,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SettlementEvent {
    pub trip_id: Uuid,
    pub sequence: u32,
    pub request: SettlementRequest,
    pub recorded_at_ms: i64,
}
pub fn record_settlement(
    s: &Statement,
    t: &Tariff,
    r: SettlementRequest,
    events: &[SettlementEvent],
    mode: RuntimeMode,
    now: i64,
) -> Result<SettlementEvent, FareError> {
    if s.tariff_id != t.id || s.tariff_version != t.version || events.len() >= MAX_SETTLEMENT_EVENTS
    {
        return Err(FareError::Conflict);
    }
    check_source(r.source, mode)?;
    let p = t.terms.as_ref().ok_or(FareError::ApprovalRequired)?;
    if r.adapter_kind == AdapterKind::Meter {
        return Err(FareError::Invalid("meter reading is not a payment"));
    }
    p.adapter(&r.adapter_id, r.adapter_kind)?;
    if r.event_id.is_nil()
        || !opaque_ref(&r.external_ref)
        || r.currency != CURRENCY
        || !(1..=MAX_RECEIPT_HALALAS).contains(&r.amount_halalas)
        || r.observed_at_ms <= 0
        || r.observed_at_ms > now
        || now < s.created_at_ms
    {
        return Err(FareError::Invalid("invalid settlement receipt"));
    }
    if events.iter().any(|e| {
        e.request.event_id == r.event_id
            || (e.request.adapter_id == r.adapter_id && e.request.external_ref == r.external_ref)
    }) {
        return Err(FareError::Conflict);
    }
    if let SettlementAction::Refunded { original_event_id } = r.action {
        let original = events
            .iter()
            .find(|e| {
                e.request.event_id == original_event_id
                    && e.request.action == SettlementAction::Received
                    && e.request.adapter_id == r.adapter_id
                    && e.request.adapter_kind == r.adapter_kind
            })
            .ok_or(FareError::Conflict)?;
        let refunded=events.iter().filter(|e|matches!(e.request.action,SettlementAction::Refunded{original_event_id:id} if id==original_event_id))
            .map(|e|e.request.amount_halalas).sum::<u64>();
        if r.observed_at_ms < original.request.observed_at_ms
            || refunded + r.amount_halalas > original.request.amount_halalas
        {
            return Err(FareError::Conflict);
        }
    }
    Ok(SettlementEvent {
        trip_id: s.trip_id,
        sequence: events.len() as u32 + 1,
        request: r,
        recorded_at_ms: now,
    })
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReconciliationStatus {
    Matched,
    Unpaid,
    Partial,
    Overpaid,
    ReviewRequired,
}
#[derive(Debug, Clone, Serialize)]
pub struct Reconciliation {
    pub statement: Statement,
    pub events: Vec<SettlementEvent>,
    pub expected_gross_halalas: Option<u64>,
    pub received_halalas: u64,
    pub refunded_halalas: u64,
    pub net_received_halalas: u64,
    pub difference_halalas: Option<i64>,
    pub status: ReconciliationStatus,
    pub evidence_basis: &'static str,
}
pub fn reconcile(
    statement: Statement,
    events: Vec<SettlementEvent>,
) -> Result<Reconciliation, FareError> {
    if events.len() > MAX_SETTLEMENT_EVENTS
        || events.iter().enumerate().any(|(i, e)| {
            e.trip_id != statement.trip_id
                || e.sequence as usize != i + 1
                || !(1..=MAX_RECEIPT_HALALAS).contains(&e.request.amount_halalas)
        })
    {
        return Err(FareError::Internal);
    }
    let mut received = 0u64;
    let mut refunded = 0u64;
    for e in &events {
        match e.request.action {
            SettlementAction::Received => received += e.request.amount_halalas,
            SettlementAction::Refunded { .. } => refunded += e.request.amount_halalas,
        }
    }
    let net = received.checked_sub(refunded).ok_or(FareError::Internal)?;
    let expected = statement.expected_gross();
    let diff = expected.map(|n| net as i64 - n as i64);
    let status = match diff {
        None => ReconciliationStatus::ReviewRequired,
        Some(0) => ReconciliationStatus::Matched,
        Some(n) if n > 0 => ReconciliationStatus::Overpaid,
        Some(_) if net == 0 => ReconciliationStatus::Unpaid,
        Some(_) => ReconciliationStatus::Partial,
    };
    Ok(Reconciliation {
        statement,
        events,
        expected_gross_halalas: expected,
        received_halalas: received,
        refunded_halalas: refunded,
        net_received_halalas: net,
        difference_halalas: diff,
        status,
        evidence_basis: "operator_attestation_not_processor_verification",
    })
}
#[derive(Debug, Clone, Serialize)]
pub struct PriceScenario {
    pub schema_version: u32,
    pub currency: &'static str,
    pub tariff_id: Uuid,
    pub tariff_version: u32,
    pub evidence: Evidence,
    pub baseline: Breakdown,
    pub configured: Breakdown,
    pub difference_total_halalas: i64,
    pub adjustment: Option<AdjustmentAuthorization>,
    pub automatic_demand_adjustment: bool,
    pub binding: bool,
}
pub fn price_scenario(q: &Quote, mode: RuntimeMode, now: i64) -> Result<PriceScenario, FareError> {
    let mut neutral = q.tariff.clone();
    neutral.multiplier_bps = 10_000;
    if let Some(p) = &mut neutral.terms {
        p.adjustment = None;
    }
    let baseline = calculate(
        &neutral,
        mode,
        q.evidence.distance_m,
        q.evidence.driving_seconds,
        now,
    )?;
    Ok(PriceScenario {
        schema_version: 2,
        currency: CURRENCY,
        tariff_id: q.tariff.id,
        tariff_version: q.tariff.version,
        evidence: q.evidence.clone(),
        difference_total_halalas: q.breakdown.total_halalas as i64 - baseline.total_halalas as i64,
        baseline,
        configured: q.breakdown.clone(),
        adjustment: q.tariff.terms.as_ref().and_then(|t| t.adjustment.clone()),
        automatic_demand_adjustment: false,
        binding: false,
    })
}
