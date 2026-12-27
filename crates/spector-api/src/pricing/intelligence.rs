//! Private terminal accounting and read-only quote/demand comparison.
use super::*;
use serde::Serialize;
use spector_demand::{DemandScope, PolicyRef};

pub(super) fn routes() -> Router<App> {
    Router::new()
        .route("/v1/trips/{id}/fare/v2/statement", post(statement_api))
        .route("/v1/trips/{id}/fare/v2/settlements", post(settlement_api))
        .route(
            "/v1/trips/{id}/fare/v2/reconciliation",
            get(reconciliation_api),
        )
        .route("/v1/trips/{id}/fare/v2/scenario", post(scenario_api))
}
fn created<T: Serialize>(r: Outcome<T>) -> Response {
    (
        if r.replayed {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
        Json(r),
    )
        .into_response()
}
async fn statement_api(
    State(app): State<App>,
    h: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    v: Result<Json<StatementRequest>, JsonRejection>,
) -> Result<Response, Error> {
    let p = authorize(&app, &h, true)?;
    Ok(created(
        timed(
            &app,
            store(&app)?.fare_statement(p.tenant, path(id)?, body(v)?),
        )
        .await?,
    ))
}
async fn settlement_api(
    State(app): State<App>,
    h: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    v: Result<Json<SettlementRequest>, JsonRejection>,
) -> Result<Response, Error> {
    let p = authorize(&app, &h, true)?;
    Ok(created(
        timed(
            &app,
            store(&app)?.fare_settlement(p.tenant, path(id)?, body(v)?),
        )
        .await?,
    ))
}
async fn reconciliation_api(
    State(app): State<App>,
    h: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Result<Json<Reconciliation>, Error> {
    let p = authorize(&app, &h, false)?;
    Ok(Json(
        timed(&app, store(&app)?.fare_reconciliation(p.tenant, path(id)?)).await?,
    ))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Scenario {
    quote_id: Uuid,
    demand_policy: Option<PolicyRef>,
}
#[derive(Serialize)]
struct DemandContext {
    policy: PolicyRef,
    as_of_ms: i64,
    forecast_slot_start_ms: i64,
    market: String,
    zone_id: String,
    scope: DemandScope,
    expected_requests_milli: Option<u32>,
    quality_gate_passed: bool,
    point_deficit: Option<u32>,
    protected: bool,
    advisory: &'static str,
}
#[derive(Serialize)]
struct ScenarioResponse {
    price: PriceScenario,
    quote_issued_at_ms: i64,
    demand_context: Option<DemandContext>,
    comparison_basis: &'static str,
}
async fn scenario_api(
    State(app): State<App>,
    h: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    v: Result<Json<Scenario>, JsonRejection>,
) -> Result<Json<ScenarioResponse>, Error> {
    let p = authorize(&app, &h, false)?;
    let req = body(v)?;
    let id = path(id)?;
    let _permit = permit(&app)?;
    let report = tokio::time::timeout(app.timeout, async {
        let q = store(&app)?
            .fare_quote_lookup(p.tenant, id, req.quote_id)
            .await?
            .ok_or(FareError::NotFound)?;
        // Counterfactual on original immutable evidence at its issue time,
        // not a new/renewed quote or a prediction of present fare.
        let price = price_scenario(&q, app.runtime_mode, q.issued_at_ms)?;
        let demand_context = if let Some(policy) = req.demand_policy {
            let s = app.demand.as_ref().ok_or(DomainError::Unavailable)?;
            let input = s
                .positioning_input(p.tenant, policy, app.runtime_mode)
                .await?;
            let snapshot = input.snapshot;
            if snapshot.graph_sha256 != q.evidence.graph_sha256
                || snapshot.service_class != q.tariff.service_class
            {
                return Err(FareError::Conflict.into());
            }
            let zone = snapshot
                .zones
                .iter()
                .find(|z| z.zone.contains(q.evidence.origin))
                .ok_or(FareError::Conflict)?;
            let gate = zone.planning.quality_gate_passed;
            Some(DemandContext {
                policy: snapshot.policy,
                as_of_ms: snapshot.as_of_ms,
                forecast_slot_start_ms: snapshot.schedule.forecast.start_ms,
                market: snapshot.market,
                zone_id: zone.zone.id.clone(),
                scope: snapshot.demand_scope,
                expected_requests_milli: zone.planning.expected_requests_milli,
                quality_gate_passed: gate,
                point_deficit: zone.point_deficit,
                protected: zone.protected,
                advisory: if !gate {
                    "insufficient_forecast_evidence"
                } else if zone.protected {
                    "protected_zone_no_price_change"
                } else if zone.point_deficit.is_some_and(|d| d > 0) {
                    "review_fleet_positioning_first"
                } else {
                    "no_price_change"
                },
            })
        } else {
            None
        };
        Ok::<_, Error>(ScenarioResponse {
            price,
            quote_issued_at_ms: q.issued_at_ms,
            demand_context,
            comparison_basis:
                "original_quote_evidence_neutral_multiplier_vs_configured_never_reprices",
        })
    })
    .await
    .map_err(|_| DomainError::Unavailable)??;
    Ok(Json(report))
}
