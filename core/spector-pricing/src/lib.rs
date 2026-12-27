//! Exact, explainable Saudi domestic fare calculation and immutable quote
//! lifecycle. No invoicing, money movement, fiscal certification or meter
//! substitution. All monetary amounts are integer Saudi halalas.
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use spector_core::{RuntimeMode, TenantId};
use spector_eta::{EstimateBasis, EtaError, RouteEta};
use spector_fleet::ServiceClass;
use spector_telemetry::Coordinate;
use spector_traffic::SnapshotStatus;
use spector_trip::{Trip, TripError, TripState};
use thiserror::Error;
use uuid::Uuid;

mod intelligence;
pub use intelligence::*;
mod marketplace;
pub use marketplace::*;

pub const SCHEMA: u32 = 1;
pub const POLICY: &str = "saudi-fare-halala-v1";
pub const CURRENCY: &str = "SAR";
pub const STANDARD_VAT_BPS: u32 = 1500;
const BPS: u64 = 10_000;
pub const MAX_HALALAS: u64 = 10_000_000;
pub const MAX_METERS: u64 = 2_000_000;
pub const MAX_SECONDS: u64 = 172_800;
pub const EVIDENCE_TTL_MS: i64 = 10_000;
#[derive(Debug, Error)]
pub enum FareError {
    #[error("{0}")]
    Invalid(&'static str),
    #[error("trip, tariff or fare record not found")]
    NotFound,
    #[error("fare ID, trip revision, tariff context or agreement conflict")]
    Conflict,
    #[error("tariff or quote expired or route evidence is stale")]
    Expired,
    #[error("synthetic tariff or missing operator approval is forbidden in production")]
    ApprovalRequired,
    #[error("meter estimate is informational; authorized meter settlement is not implemented")]
    MeterEstimateOnly,
    #[error("no feasible passenger route")]
    NoRoute,
    #[error("pricing service or route budget unavailable")]
    Unavailable,
    #[error("fare engine invariant violated")]
    Internal,
}
impl From<TripError> for FareError {
    fn from(e: TripError) -> Self {
        match e {
            TripError::NotFound => Self::NotFound,
            TripError::Conflict | TripError::IllegalTransition => Self::Conflict,
            TripError::Invalid(s) => Self::Invalid(s),
            TripError::SupplyUnavailable | TripError::Unavailable => Self::Unavailable,
            TripError::Internal => Self::Internal,
        }
    }
}
impl From<EtaError> for FareError {
    fn from(e: EtaError) -> Self {
        match e {
            EtaError::Invalid(s) => Self::Invalid(s),
            EtaError::NoRoute => Self::NoRoute,
            EtaError::Budget | EtaError::VehicleUnavailable => Self::Unavailable,
            EtaError::Internal => Self::Internal,
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Market {
    Riyadh,
    Jeddah,
    Makkah,
    Madinah,
    Dammam,
    SaudiNational,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FareKind {
    AppUpfront,
    MeterEstimate,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PolicySource {
    Synthetic,
    OperatorAttested,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaxMode {
    Inclusive,
    Exclusive,
    NotCharged,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaxPolicy {
    pub mode: TaxMode,
    pub vat_bps: u32,
    /// Operator-supplied tax treatment reference; not proof of registration.
    pub treatment_ref: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tariff {
    pub id: Uuid,
    pub code: String,
    pub version: u32,
    pub market: Market,
    pub service_class: ServiceClass,
    pub kind: FareKind,
    pub source: PolicySource,
    pub approval_ref: String,
    pub graph_sha256: String,
    pub valid_from_ms: i64,
    pub valid_until_ms: i64,
    pub quote_ttl_seconds: u32,
    pub base_halalas: u64,
    pub per_km_halalas: u64,
    /// App: predicted passenger driving minutes. Meter estimate: waiting
    /// rate retained for disclosure; actual waiting is not estimated or billed.
    pub per_minute_halalas: u64,
    pub booking_halalas: u64,
    pub fixed_discount_halalas: u64,
    /// Fixed, operator-configured factor, never client-provided or automatic.
    pub multiplier_bps: u32,
    pub max_multiplier_bps: u32,
    /// Min/max are in the tariff's nominal tax convention, after adjustments.
    pub min_halalas: u64,
    pub max_halalas: u64,
    pub tax: TaxPolicy,
    /// Indicative pre-tax revenue allocation only, not fiscal settlement.
    pub platform_share_bps: u32,
    pub avoid_tolls: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terms: Option<FareTerms>,
}
fn opaque_ref(v: &str) -> bool {
    (1..=120).contains(&v.len())
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':' | b'/'))
}
fn valid_sha(v: &str) -> bool {
    v.len() == 64
        && v.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
impl Tariff {
    pub fn validate(&self, mode: RuntimeMode) -> Result<(), FareError> {
        if self.id.is_nil()
            || !opaque_ref(&self.code)
            || self.version == 0
            || !valid_sha(&self.graph_sha256)
            || !opaque_ref(&self.approval_ref)
            || !opaque_ref(&self.tax.treatment_ref)
            || self.valid_from_ms <= 0
            || self.valid_until_ms <= self.valid_from_ms
            || !(10..=900).contains(&self.quote_ttl_seconds)
            || [
                self.base_halalas,
                self.per_km_halalas,
                self.per_minute_halalas,
                self.booking_halalas,
                self.fixed_discount_halalas,
                self.min_halalas,
                self.max_halalas,
            ]
            .iter()
            .any(|&v| v > MAX_HALALAS)
            || self.min_halalas > self.max_halalas
            || self.max_halalas == 0
            || !(10_000..=20_000).contains(&self.multiplier_bps)
            || !(self.multiplier_bps..=20_000).contains(&self.max_multiplier_bps)
            || self.platform_share_bps > 10_000
            || (self.tax.mode == TaxMode::NotCharged && self.tax.vat_bps != 0)
            || (self.tax.mode != TaxMode::NotCharged && self.tax.vat_bps != STANDARD_VAT_BPS)
        {
            return Err(FareError::Invalid(
                "invalid tariff identity, period, money, rate, cap or tax policy",
            ));
        }
        if self.kind == FareKind::MeterEstimate
            && (self.multiplier_bps != 10_000
                || self.max_multiplier_bps != 10_000
                || self.fixed_discount_halalas != 0
                || self.booking_halalas != 0
                || self.platform_share_bps != 0)
        {
            return Err(FareError::Invalid(
                "meter estimate cannot include app markup, commission, booking fee or discount",
            ));
        }
        if mode == RuntimeMode::Production && self.source != PolicySource::OperatorAttested {
            return Err(FareError::ApprovalRequired);
        }
        if let Some(terms) = &self.terms {
            terms.validate(self, mode)?;
        }
        Ok(())
    }
    pub fn active(&self, mode: RuntimeMode, now: i64) -> Result<(), FareError> {
        self.validate(mode)?;
        if !(self.valid_from_ms..self.valid_until_ms).contains(&now) {
            return Err(FareError::Expired);
        }
        Ok(())
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuoteRequest {
    pub quote_id: Uuid,
    pub tariff_id: Uuid,
    pub expected_revision: i64,
}
impl QuoteRequest {
    pub fn validate(self) -> Result<Self, FareError> {
        if self.quote_id.is_nil() || self.tariff_id.is_nil() || self.expected_revision < 1 {
            return Err(FareError::Invalid("invalid quote, tariff or trip revision"));
        }
        Ok(self)
    }
    pub fn validate_trip(self, trip: &Trip, tariff: &Tariff) -> Result<(), FareError> {
        self.validate()?;
        if trip.revision != self.expected_revision
            || !pre_pickup(trip.state)
            || tariff.id != self.tariff_id
            || tariff.service_class != trip.request.service_class
        {
            return Err(FareError::Conflict);
        }
        if let Some(terms) = &tariff.terms {
            terms.match_coordinates(trip.request.pickup, trip.request.dropoff)?;
        }
        Ok(())
    }
}
fn pre_pickup(s: TripState) -> bool {
    matches!(
        s,
        TripState::Requested | TripState::Assigned | TripState::Accepted | TripState::Arrived
    )
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Evidence {
    pub graph_sha256: String,
    pub origin: Coordinate,
    pub destination: Coordinate,
    pub distance_m: u64,
    pub driving_seconds: u64,
    pub traffic_status: SnapshotStatus,
    pub traffic_as_of_ms: Option<i64>,
    pub estimate_basis: EstimateBasis,
    pub evaluated_at_ms: i64,
    pub uses_toll_road: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snaps: Option<RouteSnaps>,
}
impl Evidence {
    pub fn from_eta(eta: &RouteEta) -> Result<Self, FareError> {
        let route = &eta.leg.route;
        let m = route.distance_m;
        if !m.is_finite()
            || !(0. ..=MAX_METERS as f64).contains(&m)
            || eta.leg.driving_seconds > MAX_SECONDS
            || eta.context.graph_sha256 != route.graph_sha256
        {
            return Err(FareError::Invalid(
                "route outside supported fare metric bounds",
            ));
        }
        Ok(Self {
            graph_sha256: route.graph_sha256.clone(),
            origin: route.requested_origin,
            destination: route.requested_destination,
            distance_m: m.ceil() as u64,
            driving_seconds: eta.leg.driving_seconds,
            traffic_status: eta.context.snapshot_status,
            traffic_as_of_ms: eta.context.traffic_snapshot.as_ref().map(|s| s.as_of_ms),
            estimate_basis: eta.leg.coverage.basis,
            evaluated_at_ms: eta.context.evaluated_at_ms,
            uses_toll_road: route.uses_toll_road,
            snaps: Some(RouteSnaps {
                origin: route.origin_snap.coordinate,
                destination: route.destination_snap.coordinate,
            }),
        })
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Breakdown {
    pub base_halalas: u64,
    pub distance_halalas: u64,
    pub time_halalas: u64,
    pub multiplier_adjustment_halalas: u64,
    pub booking_halalas: u64,
    pub applied_discount_halalas: u64,
    pub minimum_top_up_halalas: u64,
    pub cap_reduction_halalas: u64,
    pub nominal_halalas: u64,
    pub net_halalas: u64,
    pub vat_halalas: u64,
    pub total_halalas: u64,
    pub indicative_platform_halalas: u64,
    pub indicative_supplier_halalas: u64,
}
// Integer arithmetic only. Each nonnegative rational component is rounded
// half up to a halala; reconcile VAT by subtraction for inclusive amounts.
fn rounded(a: u64, b: u64, den: u64) -> Result<u64, FareError> {
    let result = (u128::from(a) * u128::from(b) + u128::from(den / 2)) / u128::from(den);
    u64::try_from(result).map_err(|_| FareError::Internal)
}
pub fn calculate(
    tariff: &Tariff,
    mode: RuntimeMode,
    distance_m: u64,
    driving_seconds: u64,
    now: i64,
) -> Result<Breakdown, FareError> {
    tariff.active(mode, now)?;
    if distance_m > MAX_METERS || driving_seconds > MAX_SECONDS {
        return Err(FareError::Invalid("route metrics exceed fare limits"));
    }
    let distance = rounded(tariff.per_km_halalas, distance_m, 1000)?;
    let time = if tariff.kind == FareKind::AppUpfront {
        rounded(tariff.per_minute_halalas, driving_seconds, 60)?
    } else {
        0
    };
    // All inputs and metrics are bounded far below u64 max.
    let transport = tariff.base_halalas + distance + time;
    let adjusted = rounded(transport, u64::from(tariff.multiplier_bps), BPS)?;
    let with_booking = adjusted + tariff.booking_halalas;
    let discount = tariff.fixed_discount_halalas.min(with_booking);
    let discounted = with_booking - discount;
    let nominal = discounted.clamp(tariff.min_halalas, tariff.max_halalas);
    let (net, vat, total) = tax_amount(tariff, nominal)?;
    let platform = rounded(net, u64::from(tariff.platform_share_bps), BPS)?;
    Ok(Breakdown {
        base_halalas: tariff.base_halalas,
        distance_halalas: distance,
        time_halalas: time,
        multiplier_adjustment_halalas: adjusted - transport,
        booking_halalas: tariff.booking_halalas,
        applied_discount_halalas: discount,
        minimum_top_up_halalas: tariff.min_halalas.saturating_sub(discounted),
        cap_reduction_halalas: discounted.saturating_sub(tariff.max_halalas),
        nominal_halalas: nominal,
        net_halalas: net,
        vat_halalas: vat,
        total_halalas: total,
        indicative_platform_halalas: platform,
        indicative_supplier_halalas: net - platform,
    })
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Quote {
    pub schema_version: u32,
    pub policy: String,
    pub currency: String,
    pub trip_id: Uuid,
    pub request: QuoteRequest,
    pub tariff: Tariff,
    pub evidence: Evidence,
    pub breakdown: Breakdown,
    pub issued_at_ms: i64,
    pub expires_at_ms: i64,
    pub binding_upfront: bool,
}
pub fn issue(
    trip: &Trip,
    request: QuoteRequest,
    tariff: Tariff,
    mut evidence: Evidence,
    mode: RuntimeMode,
    now: i64,
) -> Result<Quote, FareError> {
    request.validate_trip(trip, &tariff)?;
    if tariff.graph_sha256 != evidence.graph_sha256
        || evidence.origin != trip.request.pickup
        || evidence.destination != trip.request.dropoff
        || (tariff.avoid_tolls && evidence.uses_toll_road)
    {
        return Err(FareError::Conflict);
    }
    if evidence.evaluated_at_ms <= 0
        || !(0..=EVIDENCE_TTL_MS).contains(&now.saturating_sub(evidence.evaluated_at_ms))
    {
        return Err(FareError::Expired);
    }
    if let Some(terms) = &tariff.terms {
        terms.match_route(&evidence)?;
    } else {
        evidence.snaps = None;
    }
    let breakdown = calculate(
        &tariff,
        mode,
        evidence.distance_m,
        evidence.driving_seconds,
        now,
    )?;
    let expires = now
        .checked_add(i64::from(tariff.quote_ttl_seconds) * 1000)
        .ok_or(FareError::Internal)?
        .min(tariff.valid_until_ms);
    let binding_upfront = tariff.kind == FareKind::AppUpfront;
    Ok(Quote {
        schema_version: if tariff.terms.is_some() { 2 } else { SCHEMA },
        policy: if tariff.terms.is_some() {
            "saudi-fare-halala-v2".into()
        } else {
            POLICY.into()
        },
        currency: CURRENCY.into(),
        trip_id: trip.request.id,
        request,
        tariff,
        evidence,
        breakdown,
        issued_at_ms: now,
        expires_at_ms: expires,
        binding_upfront,
    })
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AcceptRequest {
    pub quote_id: Uuid,
    pub expected_revision: i64,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Acceptance {
    pub request: AcceptRequest,
    pub quote: Quote,
    pub accepted_at_ms: i64,
}
pub fn accept(
    trip: &Trip,
    req: AcceptRequest,
    quote: Quote,
    mode: RuntimeMode,
    now: i64,
) -> Result<Acceptance, FareError> {
    if req.quote_id.is_nil() || req.expected_revision < 1 {
        return Err(FareError::Invalid("invalid acceptance request"));
    }
    if trip.request.id != quote.trip_id
        || trip.revision != req.expected_revision
        || req.quote_id != quote.request.quote_id
        || !pre_pickup(trip.state)
    {
        return Err(FareError::Conflict);
    }
    if !quote.binding_upfront || quote.tariff.kind != FareKind::AppUpfront {
        return Err(FareError::MeterEstimateOnly);
    }
    quote.tariff.active(mode, now)?;
    if !(quote.issued_at_ms..quote.expires_at_ms).contains(&now) {
        return Err(FareError::Expired);
    }
    Ok(Acceptance {
        request: req,
        quote,
        accepted_at_ms: now,
    })
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FinalizeRequest {
    pub expected_revision: i64,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FinalFare {
    pub request: FinalizeRequest,
    pub trip_id: Uuid,
    pub quote_id: Uuid,
    pub currency: String,
    pub breakdown: Breakdown,
    pub finalized_at_ms: i64,
}
pub fn finalize(
    trip: &Trip,
    req: FinalizeRequest,
    accepted: &Acceptance,
    now: i64,
) -> Result<FinalFare, FareError> {
    if req.expected_revision < 1 {
        return Err(FareError::Invalid("invalid finalization revision"));
    }
    if trip.state != TripState::Completed
        || trip.revision != req.expected_revision
        || trip.request.id != accepted.quote.trip_id
        || now < accepted.accepted_at_ms
        || now < trip.updated_at_ms
    {
        return Err(FareError::Conflict);
    }
    Ok(FinalFare {
        request: req,
        trip_id: trip.request.id,
        quote_id: accepted.quote.request.quote_id,
        currency: CURRENCY.into(),
        breakdown: accepted.quote.breakdown.clone(),
        finalized_at_ms: now,
    })
}
#[derive(Debug, Clone, Serialize)]
pub struct Outcome<T> {
    pub item: T,
    pub replayed: bool,
}
#[derive(Debug, Clone, Serialize)]
pub struct Agreement {
    pub accepted: Acceptance,
    pub finalized: Option<FinalFare>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TariffRecord {
    pub tariff: Tariff,
    pub retired_at_ms: Option<i64>,
}
impl TariffRecord {
    pub fn active(&self, mode: RuntimeMode, now: i64) -> Result<(), FareError> {
        if self.retired_at_ms.is_some() {
            return Err(FareError::Expired);
        }
        self.tariff.active(mode, now)
    }
}
#[derive(Debug, Clone, Serialize)]
pub struct TariffPage {
    pub items: Vec<TariffRecord>,
    pub next_after_id: Option<Uuid>,
    pub has_more: bool,
}
#[async_trait]
pub trait FareStore: Send + Sync + 'static {
    async fn fare_tariff_publish(
        &self,
        tenant: TenantId,
        tariff: Tariff,
    ) -> Result<Outcome<TariffRecord>, FareError>;
    async fn fare_tariff(&self, tenant: TenantId, id: Uuid) -> Result<TariffRecord, FareError>;
    async fn fare_tariff_retire(
        &self,
        tenant: TenantId,
        id: Uuid,
    ) -> Result<Outcome<TariffRecord>, FareError>;
    async fn fare_tariffs(
        &self,
        tenant: TenantId,
        after: Option<Uuid>,
        limit: u32,
    ) -> Result<TariffPage, FareError>;
    async fn fare_quote_lookup(
        &self,
        tenant: TenantId,
        trip: Uuid,
        quote: Uuid,
    ) -> Result<Option<Quote>, FareError>;
    async fn fare_issue(
        &self,
        tenant: TenantId,
        trip: Uuid,
        request: QuoteRequest,
        evidence: Evidence,
    ) -> Result<Outcome<Quote>, FareError>;
    async fn fare_accept(
        &self,
        tenant: TenantId,
        trip: Uuid,
        request: AcceptRequest,
    ) -> Result<Outcome<Acceptance>, FareError>;
    async fn fare_finalize(
        &self,
        tenant: TenantId,
        trip: Uuid,
        request: FinalizeRequest,
    ) -> Result<Outcome<FinalFare>, FareError>;
    async fn fare_agreement(&self, tenant: TenantId, trip: Uuid) -> Result<Agreement, FareError>;
    async fn fare_statement(
        &self,
        tenant: TenantId,
        trip: Uuid,
        request: StatementRequest,
    ) -> Result<Outcome<Statement>, FareError>;
    async fn fare_settlement(
        &self,
        tenant: TenantId,
        trip: Uuid,
        request: SettlementRequest,
    ) -> Result<Outcome<SettlementEvent>, FareError>;
    async fn fare_reconciliation(
        &self,
        tenant: TenantId,
        trip: Uuid,
    ) -> Result<Reconciliation, FareError>;
    async fn fare_ready(&self) -> Result<(), FareError>;
}
