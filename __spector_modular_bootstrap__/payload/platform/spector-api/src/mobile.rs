//! Pairing-only sandbox access. Never authenticate with an operator principal
//! supplied by the passenger. All money, route evidence and dispatch policy are
//! obtained from the server's own engines.
use crate::{
    http::credentials,
    pricing::{no_store, Error},
    App,
};
use axum::{
    extract::{Path, State},
    http::HeaderMap,
    middleware,
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use spector_core::{DomainError, Principal, RuntimeMode, Scope, TenantId};
use spector_enterprise::CredentialDigest;
use spector_eta::{RouteEta, RouteEtaRequest};
use spector_fleet::ServiceClass;
use spector_mobile::*;
use spector_pricing::{self as fare, FareError, FareKind, PolicySource, Tariff};
use spector_trip::{NewTrip, Trip, TripState};
use std::collections::HashSet;
use subtle::ConstantTimeEq;
use uuid::Uuid;
mod intelligence;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    tenant_id: Uuid,
    session_id: Uuid,
    secret_sha256: String,
    expires_at_ms: i64,
    tariff_ids: Vec<Uuid>,
    #[serde(default)]
    mobility_policy_ids: Vec<Uuid>,
    #[serde(default)]
    demo_enabled: bool,
}
struct Session {
    owner: Owner,
    digest: CredentialDigest,
    expires: i64,
    tariffs: Vec<Uuid>,
    mobility: Vec<Uuid>,
    demo: bool,
}
pub(crate) struct Registry(Vec<Session>);
impl Registry {
    pub(crate) fn parse(json: &str) -> Result<Self, DomainError> {
        let invalid = DomainError::Invalid("invalid mobile pairing configuration");
        if json.len() > 128 * 1024 {
            return Err(invalid);
        }
        let entries: Vec<Entry> = serde_json::from_str(json)
            .map_err(|_| DomainError::Invalid("invalid mobile pairing JSON"))?;
        if entries.is_empty() || entries.len() > 128 {
            return Err(invalid);
        }
        let mut ids = HashSet::new();
        let mut digests = HashSet::new();
        let mut result = Vec::new();
        for e in entries {
            if e.session_id.is_nil()
                || e.tariff_ids.is_empty()
                || e.mobility_policy_ids.len() > 16
                || e.mobility_policy_ids.iter().any(Uuid::is_nil)
                || e.mobility_policy_ids.iter().collect::<HashSet<_>>().len()
                    != e.mobility_policy_ids.len()
                || e.tariff_ids.len() > 4
                || e.tariff_ids.iter().any(Uuid::is_nil)
                || e.tariff_ids.iter().collect::<HashSet<_>>().len() != e.tariff_ids.len()
                || e.expires_at_ms <= 0
                || e.expires_at_ms > spector_telemetry::now_ms() + 7 * 86_400_000
                || !ids.insert((e.tenant_id, e.session_id))
                || !digests.insert(e.secret_sha256.clone())
            {
                return Err(invalid);
            }
            let digest = CredentialDigest::from_hex(&e.secret_sha256)
                .map_err(|_| DomainError::Invalid("invalid mobile token digest"))?;
            result.push(Session {
                owner: Owner {
                    tenant: TenantId::new(e.tenant_id)?,
                    session: e.session_id,
                },
                digest,
                expires: e.expires_at_ms,
                tariffs: e.tariff_ids,
                mobility: e.mobility_policy_ids,
                demo: e.demo_enabled,
            });
        }
        Ok(Self(result))
    }
}
fn auth<'a>(app: &'a App, h: &HeaderMap) -> Result<(&'a Session, &'a dyn MobileStore), Error> {
    if app.runtime_mode != RuntimeMode::Sandbox {
        return Err(DomainError::Forbidden.into());
    }
    let (registry, store) = app.mobile.as_ref().ok_or(DomainError::Unavailable)?;
    let supplied = CredentialDigest::from_authorization(credentials(h))
        .map_err(|_| DomainError::Unauthenticated)?;
    let mut found = None;
    for entry in &registry.0 {
        if bool::from(entry.digest.as_bytes().ct_eq(supplied.as_bytes()))
            && entry.expires > spector_telemetry::now_ms()
        {
            found = Some(entry);
        }
    }
    Ok((found.ok_or(DomainError::Unauthenticated)?, store.as_ref()))
}
fn permit(app: &App) -> Result<tokio::sync::OwnedSemaphorePermit, Error> {
    app.permits
        .clone()
        .try_acquire_owned()
        .map_err(|_| DomainError::Unavailable.into())
}
pub(crate) fn routes() -> Router<App> {
    Router::new()
        .route("/v1/mobile/session", get(session))
        .route("/v1/mobile/route", post(route))
        .route("/v1/mobile/quotes", post(quotes))
        .route("/v1/mobile/bookings", post(book))
        .route("/v1/mobile/bookings/active", get(active))
        .route("/v1/mobile/bookings/{id}", get(status))
        .route("/v1/mobile/bookings/{id}/eta", get(eta_decision))
        .route("/v1/mobile/bookings/{id}/cancel", post(cancel))
        .merge(intelligence::routes())
        .layer(middleware::from_fn(no_store))
}
async fn policies(app: &App, s: &Session) -> Result<Vec<Tariff>, Error> {
    let store = app.fare.as_ref().ok_or(DomainError::Unavailable)?;
    let graph = app
        .traffic
        .as_ref()
        .ok_or(DomainError::Unavailable)?
        .0
        .sha();
    let mut policies = Vec::<Tariff>::new();
    for id in &s.tariffs {
        let r = store.fare_tariff(s.owner.tenant, *id).await?;
        r.active(RuntimeMode::Sandbox, spector_telemetry::now_ms())?;
        let t = r.tariff;
        if t.graph_sha256 != graph
            || t.source != PolicySource::Synthetic
            // Legacy passenger DTO/UI does not disclose v2 cancellation/fee terms.
            || t.terms.is_some()
            || t.kind != FareKind::AppUpfront
            || t.service_class == ServiceClass::Premium
            || policies
                .iter()
                .any(|x| x.service_class == t.service_class || x.avoid_tolls != t.avoid_tolls)
        {
            return Err(FareError::Conflict.into());
        }
        policies.push(t);
    }
    Ok(policies)
}
async fn estimate(
    app: &App,
    s: &Session,
    j: Journey,
    avoid: bool,
    permit: tokio::sync::OwnedSemaphorePermit,
) -> Result<(RouteEta, tokio::sync::OwnedSemaphorePermit), Error> {
    j.validate()?;
    let engine = app.eta.as_ref().ok_or(DomainError::Unavailable)?.clone();
    let (graph, traffic) = app.traffic.as_ref().ok_or(DomainError::Unavailable)?;
    let cpu = app
        .eta_permits
        .clone()
        .try_acquire_owned()
        .map_err(|_| DomainError::Unavailable)?;
    let generation = traffic
        .traffic_generation(s.owner.tenant, graph.sha())
        .await?;
    let route = RouteEtaRequest {
        graph_sha256: graph.sha().to_string(),
        origin: j.pickup,
        destination: j.dropoff,
        avoid_tolls: avoid,
    };
    Ok(tokio::task::spawn_blocking(move || {
        let _cpu = cpu;
        engine
            .route(route, generation, spector_telemetry::now_ms())
            .map(|eta| (eta, permit))
            .map_err(FareError::from)
    })
    .await
    .map_err(|_| DomainError::Internal)??)
}
async fn session(State(app): State<App>, h: HeaderMap) -> Result<Json<serde_json::Value>, Error> {
    let (s, _) = auth(&app, &h)?;
    let _p = permit(&app)?;
    let policy = policies(&app, s).await?;
    if app.eta.is_none() {
        return Err(DomainError::Unavailable.into());
    }
    Ok(Json(
        serde_json::json!({"mode":"sandbox","api_version":1,"session_id":s.owner.session,"expires_at_ms":s.expires,"map":app.mobile_map,"sandbox_enabled":s.demo && app.mobile_scenario.is_some(),"driver_simulation_enabled":s.demo,"context_enabled":true,"service_classes":policy.iter().map(|t|t.service_class).collect::<Vec<_>>()}),
    ))
}
async fn route(
    State(app): State<App>,
    h: HeaderMap,
    Json(j): Json<Journey>,
) -> Result<Json<serde_json::Value>, Error> {
    let (s, _) = auth(&app, &h)?;
    let p = permit(&app)?;
    let policy = policies(&app, s).await?;
    let (eta, _p) = estimate(&app, s, j, policy[0].avoid_tolls, p).await?;
    let leg = eta.leg;
    // Bounding response size without misrepresenting a truncated geometry.
    if leg.route.geometry.len() > 50_000 {
        return Err(FareError::Unavailable.into());
    }
    Ok(Json(
        serde_json::json!({"geometry":leg.route.geometry,"distance_m":leg.route.distance_m,"driving_seconds":leg.driving_seconds,"graph_sha256":eta.context.graph_sha256,"estimate_basis":leg.coverage.basis}),
    ))
}
async fn quotes(
    State(app): State<App>,
    h: HeaderMap,
    Json(j): Json<Journey>,
) -> Result<Json<Vec<PassengerQuote>>, Error> {
    let (s, store) = auth(&app, &h)?;
    let p = permit(&app)?;
    let policy = policies(&app, s).await?;
    let (eta, _p) = estimate(&app, s, j, policy[0].avoid_tolls, p).await?;
    let e = fare::Evidence::from_eta(&eta)?;
    let now = spector_telemetry::now_ms();
    let mut offers = Vec::new();
    for tariff in policy {
        let id = Uuid::new_v4();
        let req = NewTrip {
            id,
            external_ref: format!("mobile:{id}"),
            pickup: j.pickup,
            dropoff: j.dropoff,
            service_class: tariff.service_class,
            passenger_count: 1,
            wheelchair_accessible: false,
        };
        let trip = Trip::new(req.clone(), now).map_err(FareError::from)?;
        let mobility_policy_id =
            intelligence::matching_policy(&app, s, &trip, &eta, tariff.avoid_tolls).await?;
        let q = fare::issue(
            &trip,
            fare::QuoteRequest {
                quote_id: Uuid::new_v4(),
                tariff_id: tariff.id,
                expected_revision: 1,
            },
            tariff,
            e.clone(),
            RuntimeMode::Sandbox,
            now,
        )?;
        offers.push(Offer {
            request: req,
            quote: q,
            mobility_policy_id,
        });
    }
    let response = offers
        .iter()
        .map(|a| PassengerQuote::from(&a.quote))
        .collect();
    store.mobile_offers(s.owner, offers).await?;
    Ok(Json(response))
}
async fn book(
    State(app): State<App>,
    h: HeaderMap,
    Json(r): Json<Book>,
) -> Result<Json<PassengerRide>, Error> {
    let (s, store) = auth(&app, &h)?;
    let mut b = {
        let _p = permit(&app)?;
        store
            .mobile_book(s.owner, r, &s.tariffs, &s.mobility)
            .await?
    };
    // The booking ID is durable; each explicit retry is a NEW dispatch
    // attempt. Trip CAS and unique active claims prevent a second assignment.
    // A prior no-supply decision must not permanently poison this booking.
    if b.trip.state == TripState::Requested {
        let req = spector_dispatch::DispatchRequest {
            dispatch_id: Uuid::new_v4(),
            expected_revision: b.trip.revision,
            graph_sha256: b.quote.tariff.graph_sha256.clone(),
            radius_m: 3000,
            candidate_limit: 8,
            max_pickup_seconds: 900,
            avoid_tolls: b.quote.tariff.avoid_tolls,
        };
        let ordinary = intelligence::prepare_dispatch(&app, s, &b)
            .await
            .unwrap_or(false);
        if ordinary && app.mobile_batch_dispatch && b.mobility_policy_id.is_none() {
            // Existing fare and booking remain authoritative. A lost response
            // retries the booking and finds the same queue; never generate a
            // second queue or silently fall back to immediate assignment.
            let _p = permit(&app)?;
            let dispatch = app.dispatch.as_ref().ok_or(DomainError::Unavailable)?;
            let trip = b.trip.request.id;
            let tenant = s.owner.tenant;
            if let Err(e) = dispatch.queue_view(tenant, trip).await {
                if !matches!(e, spector_dispatch::DispatchError::NotFound) {
                    return Err(DomainError::Unavailable.into());
                }
                let queued = spector_dispatch::QueueRequest {
                    queue_id: trip,
                    expected_revision: b.trip.revision,
                    graph_sha256: req.graph_sha256.clone(),
                    region: "mobile-ksa".into(),
                    radius_m: req.radius_m,
                    candidate_limit: req.candidate_limit,
                    max_pickup_seconds: req.max_pickup_seconds,
                    avoid_tolls: req.avoid_tolls,
                };
                if dispatch.queue_enroll(tenant, trip, queued).await.is_err()
                    && dispatch.queue_view(tenant, trip).await.is_err()
                {
                    return Err(DomainError::Unavailable.into());
                }
            }
        } else if ordinary {
            let _ = app
                .dispatch_for(
                    Principal {
                        tenant: s.owner.tenant,
                        scope: Scope::ReadWrite,
                    },
                    b.trip.request.id,
                    req,
                )
                .await;
        }
        if let Ok(current) = store.mobile_get(s.owner, b.trip.request.id).await {
            b = current;
        }
    }
    Ok(Json(b.passenger()))
}
async fn active(
    State(app): State<App>,
    h: HeaderMap,
) -> Result<Json<Option<PassengerRide>>, Error> {
    let (s, store) = auth(&app, &h)?;
    let p = permit(&app)?;
    Ok(Json(match store.mobile_active(s.owner).await? {
        Some(b) => Some(observed(&app, s, store, b, p).await?),
        None => None,
    }))
}
// Only expose a fresh published fix of the currently assigned vehicle.
// A route failure must not hide a valid trip state or invent its ETA.
async fn observed(
    app: &App,
    s: &Session,
    store: &dyn MobileStore,
    b: Booking,
    p: tokio::sync::OwnedSemaphorePermit,
) -> Result<PassengerRide, Error> {
    let mut response = b.passenger();
    let Some(assignment) = b.trip.assignment.filter(|_| b.trip.state.active_claim()) else {
        return Ok(response);
    };
    let Some(telemetry) = app.telemetry.as_ref() else {
        return Ok(response);
    };
    let now = spector_telemetry::now_ms();
    let Ok(Some(location)) = telemetry
        .latest(s.owner.tenant, assignment.vehicle_id, now)
        .await
    else {
        return Ok(response);
    };
    let fix = location.record.fix;
    if location.record.disposition != spector_telemetry::Disposition::Published
        || !(0..=spector_telemetry::FRESH_MS).contains(&now.saturating_sub(fix.recorded_at_ms))
        || fix.accuracy_m > spector_eta::MAX_VEHICLE_ACCURACY_M
    {
        return Ok(response);
    }
    // Same pinned ETA decision as the explicit /eta endpoint. Keep the
    // existing DTO and display fresh GPS even when no trustworthy ETA exists.
    let eta = if matches!(
        b.trip.state,
        TripState::Assigned | TripState::Accepted | TripState::InProgress
    ) {
        match app.mobility_eta(s.owner.tenant, b.trip.request.id, p).await {
            Ok(view) if view.trip_revision == b.trip.revision => view
                .live
                .filter(|live| live.fix_recorded_at_ms == fix.recorded_at_ms)
                .map(|live| live.estimated_arrival_at_ms),
            _ => None,
        }
    } else {
        None
    };
    let current = store.mobile_get(s.owner, b.trip.request.id).await?;
    if current.trip.revision != b.trip.revision {
        return Ok(current.passenger());
    }
    if (0..=spector_telemetry::FRESH_MS)
        .contains(&spector_telemetry::now_ms().saturating_sub(fix.recorded_at_ms))
    {
        response.telemetry = Some(PassengerTelemetry {
            recorded_at_ms: fix.recorded_at_ms,
            coordinate: fix.coordinate,
            estimated_arrival_at_ms: eta,
        });
    }
    Ok(response)
}
async fn status(
    State(app): State<App>,
    h: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<Json<PassengerRide>, Error> {
    let (s, store) = auth(&app, &h)?;
    let p = permit(&app)?;
    let b = store.mobile_get(s.owner, id).await?;
    Ok(Json(observed(&app, s, store, b, p).await?))
}
async fn cancel(
    State(app): State<App>,
    h: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<Json<PassengerRide>, Error> {
    let (s, store) = auth(&app, &h)?;
    let _p = permit(&app)?;
    Ok(Json(store.mobile_cancel(s.owner, id).await?.passenger()))
}

async fn eta_decision(
    State(app): State<App>,
    h: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<Json<crate::eta_decisions::PassengerEta>, Error> {
    let (s, store) = auth(&app, &h)?;
    let p = permit(&app)?;
    let b = store.mobile_get(s.owner, id).await?;
    let view = app
        .mobility_eta(s.owner.tenant, b.trip.request.id, p)
        .await
        .map_err(|e| match e {
            crate::dispatch::Error::Domain(e) => Error::from(e),
            crate::dispatch::Error::Dispatch(spector_dispatch::DispatchError::NotFound) => {
                Error::from(FareError::NotFound)
            }
            _ => Error::from(DomainError::Unavailable),
        })?;
    // Confirm ownership again after async computation.
    store.mobile_get(s.owner, id).await?;
    Ok(Json(view.into()))
}
