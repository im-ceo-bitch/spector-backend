//! Passenger projections of the existing engines. No raw fleet or operator
//! state, no operator tokens, no caller-supplied tariff or scenario files.
use super::*;
use crate::simulation::{JobOwner, Submit};
use serde_json::{json, Value};
use spector_geocoding::model::{PickupRequest, ReverseRequest, SearchRequest};
use spector_mobility::{ClaimRequest, Policy, Service};
use spector_telemetry::Coordinate;

pub(super) fn routes() -> Router<App> {
    Router::new()
        .route("/v1/mobile/search", post(search))
        .route("/v1/mobile/reverse", post(reverse))
        .route("/v1/mobile/pickup", post(pickup))
        .route("/v1/mobile/context", post(context))
        .route("/v1/mobile/bookings/{id}/advance", post(advance))
        .route("/v1/mobile/sandbox/runs", get(runs).post(run))
        .route("/v1/mobile/sandbox/runs/{id}", get(run_detail))
        .route("/v1/mobile/sandbox/runs/{id}/cancel", post(run_cancel))
}
async fn geo<T: Send + 'static>(
    app: &App,
    h: &HeaderMap,
    f: impl FnOnce(&spector_geocoding::Engine<'static>) -> anyhow::Result<T> + Send + 'static,
) -> Result<Json<T>, Error> {
    auth(app, h)?;
    let p = permit(app)?;
    let cpu = app
        .eta_permits
        .clone()
        .try_acquire_owned()
        .map_err(|_| DomainError::Unavailable)?;
    let engine = app
        .mobile_geocoding
        .clone()
        .ok_or(DomainError::Unavailable)?;
    let result = tokio::task::spawn_blocking(move || {
        let (_p, _cpu) = (p, cpu);
        f(&engine)
    })
    .await
    .map_err(|_| DomainError::Internal)?
    .map_err(|_| DomainError::Invalid("geocoding request rejected"))?;
    Ok(Json(result))
}
async fn search(
    State(app): State<App>,
    h: HeaderMap,
    Json(r): Json<SearchRequest>,
) -> Result<Json<Value>, Error> {
    geo(&app,&h,move |e| {
        let result=e.search(r)?;
        Ok(json!({"graph_sha256":result.graph_sha256,"hits":result.hits.into_iter().map(|v|json!({"id":v.place.id,"label":v.label,"coordinate":v.place.coordinate,"category":v.place.category,"address":v.place.address,"distance_m":v.distance_m,"source":v.source,"match_kind":v.match_kind,"address_verified":v.address_verified})).collect::<Vec<_>>(),"shortlist_truncated":result.shortlist_truncated,"ambiguous":result.ambiguous,"search_version":result.search_version,"status":result.status,"overlay_sha256":result.overlay_sha256,"gazetteer_sha256":result.gazetteer_sha256}))
    }).await
}
async fn reverse(
    State(app): State<App>,
    h: HeaderMap,
    Json(r): Json<ReverseRequest>,
) -> Result<Json<Value>, Error> {
    geo(&app,&h,move |e| {
        let c=r.coordinate;
        let result=e.reverse(r)?;
        Ok(json!({"coordinate":c,"label":result.places.first().map(|x|x.label.clone()),"address_verified":false,"graph_sha256":result.graph_sha256,"nearby_source":result.places.first().map(|x|&x.source),"nearby_distance_m":result.places.first().map(|x|x.distance_m),"overlay_sha256":result.overlay_sha256}))
    }).await
}
async fn pickup(
    State(app): State<App>,
    h: HeaderMap,
    Json(mut r): Json<PickupRequest>,
) -> Result<Json<Value>, Error> {
    // Passenger cannot supply a driver location or upload operator policy.
    r.driver_origin = None;
    let (session, _) = auth(&app, &h)?;
    if r.coordinate.validate().is_err()
        || !r.coordinate.in_saudi_envelope()
        || !(1..=12).contains(&r.limit)
        || !r.radius_m.is_finite()
        || r.radius_m <= 0.
        || r.radius_m > 500.
        || r.site_id
            .as_ref()
            .is_some_and(|v| v.is_empty() || v.len() > 160 || v.chars().any(char::is_control))
    {
        return Err(DomainError::Invalid("invalid pickup query").into());
    }
    let policy_permit = permit(&app)?;
    let policies = mobility_policies(&app, session).await?;
    drop(policy_permit);
    let p = Coordinate {
        lon: r.coordinate.lon,
        lat: r.coordinate.lat,
    };
    let zones: Vec<_> = policies
        .into_iter()
        .filter_map(|p| match p.service {
            Service::AirportQueue(a) => Some(a),
            _ => None,
        })
        .filter(|a| a.pickup.contains(p) || a.staging.contains(p))
        .collect();
    geo(&app,&h,move |e| {
        let limit=r.limit;
        anyhow::ensure!((1..=12).contains(&limit),"pickup limit invalid");
        if !zones.is_empty(){r.limit=12;}
        let mut x=e.pickup(r)?;
        let policy_status=if zones.len()>1 {
            x.candidates.clear(); "ambiguous_sandbox_airport_policy"
        }else if let Some(zone)=zones.first(){
            if zone.staging.contains(p) || !zone.pickup.contains(p) {
                x.candidates.clear(); "sandbox_staging_not_passenger_pickup"
            }else{
                x.candidates.retain(|v|{let c=Coordinate{lon:v.road.coordinate.lon,lat:v.road.coordinate.lat};
                    zone.pickup.contains(c)&&!zone.staging.contains(c)});
                "sandbox_airport_zone_limited"
            }
        }else{"no_applicable_operator_zone"};
        x.candidates.truncate(limit);
        let fallback_required=x.fallback_required||x.candidates.is_empty()
            || x.candidates.iter().all(|c| c.confidence!=spector_geocoding::model::PickupConfidence::MappedEvidenceWithPath);
        Ok(json!({"graph_sha256":x.graph_sha256,"gazetteer_sha256":x.gazetteer_sha256,"access_sha256":x.access_sha256,"pickup_version":x.pickup_version,
            "site_status":x.site_status,"policy_status":policy_status,"fallback_required":fallback_required,"candidate_search_truncated":x.candidate_search_truncated,
            "candidates":x.candidates.into_iter().map(|v|json!({"evidence":v.evidence,"coordinate":v.road.coordinate,
                "passenger_offset_m":v.passenger_offset_m,"walking":v.walking,"confidence":v.confidence,
                "linked_site_ids":v.linked_site_ids,"entry_kind":v.entry_kind,"requires_local_confirmation":true})).collect::<Vec<_>>(),
            "stopping_permission_verified":false,"pedestrian_access_verified":false,"curb_side_verified":false}))
    }).await
}
async fn mobility_policies(app: &App, s: &Session) -> Result<Vec<Policy>, Error> {
    let mut found = Vec::new();
    if s.mobility.is_empty() {
        return Ok(found);
    }
    let store = app.mobility.as_ref().ok_or(DomainError::Unavailable)?;
    let graph = app
        .traffic
        .as_ref()
        .ok_or(DomainError::Unavailable)?
        .0
        .sha();
    for id in &s.mobility {
        let r = store
            .mobility_policy(s.owner.tenant, *id)
            .await
            .map_err(|_| DomainError::Unavailable)?;
        if r.active(RuntimeMode::Sandbox, spector_telemetry::now_ms())
            .is_ok()
            && r.policy.graph_sha256 == graph
        {
            found.push(r.policy);
        }
    }
    Ok(found)
}
fn applies(p: &Policy, pickup: Coordinate, dropoff: Coordinate, class: ServiceClass) -> bool {
    match &p.service {
        Service::AirportQueue(a) => a.service_class == class && a.pickup.contains(pickup),
        Service::RegionalCorridor(r) => {
            r.service_classes.contains(&class)
                && r.origin.contains(pickup)
                && r.destination.contains(dropoff)
        }
    }
}
pub(super) async fn matching_policy(
    app: &App,
    s: &Session,
    trip: &Trip,
    eta: &RouteEta,
    avoid: bool,
) -> Result<Option<Uuid>, Error> {
    let mut result = None;
    for p in mobility_policies(app, s).await? {
        if !applies(
            &p,
            trip.request.pickup,
            trip.request.dropoff,
            trip.request.service_class,
        ) {
            continue;
        }
        if result.is_some() {
            return Err(FareError::Conflict.into());
        }
        match &p.service {
            Service::AirportQueue(a) => {
                if a.avoid_tolls != avoid
                    || !a.pickup.contains(eta.leg.route.origin_snap.coordinate)
                {
                    return Err(FareError::NoRoute.into());
                }
            }
            Service::RegionalCorridor(r) => {
                if r.avoid_tolls != avoid || r.validate_route(eta).is_err() {
                    return Err(FareError::NoRoute.into());
                }
            }
        }
        result = Some(p.id);
    }
    Ok(result)
}
// False means no generic dispatch. A bound airport offer must use FIFO,
// including when the queue is empty/retired or the claim loses a race.
pub(super) async fn prepare_dispatch(app: &App, s: &Session, b: &Booking) -> Result<bool, Error> {
    let Some(id) = b.mobility_policy_id else {
        let has_policy = mobility_policies(app, s).await?.iter().any(|p| {
            applies(
                p,
                b.trip.request.pickup,
                b.trip.request.dropoff,
                b.trip.request.service_class,
            )
        });
        return Ok(!has_policy);
    };
    if !s.mobility.contains(&id) {
        return Ok(false);
    }
    let store = app.mobility.as_ref().ok_or(DomainError::Unavailable)?;
    let p = store
        .mobility_policy(s.owner.tenant, id)
        .await
        .map_err(|_| DomainError::Unavailable)?;
    if p.active(RuntimeMode::Sandbox, spector_telemetry::now_ms())
        .is_err()
        || p.policy.graph_sha256 != b.quote.tariff.graph_sha256
    {
        return Ok(false);
    }
    if matches!(&p.policy.service, Service::RegionalCorridor(_)) {
        return Ok(true);
    }
    let queue = store
        .mobility_queue(s.owner.tenant, id)
        .await
        .map_err(|_| DomainError::Unavailable)?;
    if let Some(ticket) = queue.waiting.first() {
        let req = ClaimRequest {
            claim_id: Uuid::new_v4(),
            expected_ticket_id: ticket.id,
            trip_id: b.trip.request.id,
            expected_trip_revision: b.trip.revision,
        };
        let principal = Principal {
            scope: Scope::ReadWrite,
            tenant: s.owner.tenant,
        };
        if let Ok((plan, _permit)) = app.airport_plan(principal, id, &req, permit(app)?).await {
            let _ = store.mobility_commit(s.owner.tenant, id, &req, &plan).await;
        }
    }
    Ok(false)
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ContextRequest {
    pickup: Coordinate,
    dropoff: Option<Coordinate>,
    service_class: ServiceClass,
}
async fn context(
    State(app): State<App>,
    h: HeaderMap,
    Json(r): Json<ContextRequest>,
) -> Result<Json<Value>, Error> {
    let (s, _) = auth(&app, &h)?;
    let _p = permit(&app)?;
    if r.pickup.validate().is_err()
        || !r.pickup.in_saudi_envelope()
        || r.dropoff
            .is_some_and(|p| p.validate().is_err() || !p.in_saudi_envelope())
        || !policies(&app, s)
            .await?
            .iter()
            .any(|p| p.service_class == r.service_class)
    {
        return Err(DomainError::Invalid("invalid passenger context").into());
    }
    let q = spector_fleet::CandidateQuery {
        lon: r.pickup.lon,
        lat: r.pickup.lat,
        radius_m: 3000.,
        fleet_id: None,
        provider_kind: None,
        service_class: Some(r.service_class),
        min_seats: 1,
        require_wheelchair_accessible: false,
        limit: 12,
    };
    let supply = app
        .fleet
        .as_ref()
        .ok_or(DomainError::Unavailable)?
        .candidates(s.owner.tenant, q)
        .await
        .map_err(|_| DomainError::Unavailable)?;
    let mut facilities = Vec::new();
    for p in mobility_policies(&app, s).await? {
        match p.service {
            Service::AirportQueue(a)
                if a.pickup.contains(r.pickup) && a.service_class == r.service_class =>
            {
                let count = app
                    .mobility
                    .as_ref()
                    .ok_or(DomainError::Unavailable)?
                    .mobility_queue(s.owner.tenant, p.id)
                    .await
                    .ok()
                    .map(|q| q.waiting.len());
                facilities.push(json!({"kind":"airport_queue","label":format!("{} · {}",a.airport_iata,a.terminal),"waiting":count}));
            }
            Service::RegionalCorridor(v)
                if v.origin.contains(r.pickup)
                    && r.dropoff.is_some_and(|c| v.destination.contains(c))
                    && v.service_classes.contains(&r.service_class) =>
            {
                facilities.push(json!({"kind":"regional_corridor","label":format!("{} → {}",v.origin_label,v.destination_label),"waiting":null}));
            }
            _ => {}
        }
    }
    let demand = if let Some(store) = &app.demand {
        let q = spector_demand::AnalysisRequest {
            market: "mobile-sandbox".into(),
            service_class: r.service_class,
            zones: vec![spector_demand::Zone {
                id: "pickup".into(),
                west: r.pickup.lon - 0.01,
                east: r.pickup.lon + 0.01,
                south: r.pickup.lat - 0.01,
                north: r.pickup.lat + 0.01,
            }],
            trips_per_vehicle: 1,
            reserve_vehicles_per_zone: 0,
        };
        store.demand_analysis(s.owner.tenant,q,RuntimeMode::Sandbox).await.ok().and_then(|x|x.zones.into_iter().next()).map(|z|json!({"current_requests":z.current_requests,"expected_requests_milli":z.expected_requests_milli,"comparable_slots":z.comparable_slots}))
    } else {
        None
    };
    Ok(Json(
        json!({"evaluated_at_ms":supply.evaluated_at_ms,"nearby_available":supply.candidates.len(),"count_capped":supply.candidates.len()==12,"radius_m":3000,"demand":demand,"facilities":facilities}),
    ))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Advance {
    command_id: Uuid,
    expected_revision: i64,
}
async fn advance(
    State(app): State<App>,
    h: HeaderMap,
    Path(id): Path<Uuid>,
    Json(r): Json<Advance>,
) -> Result<Json<PassengerRide>, Error> {
    let (s, store) = auth(&app, &h)?;
    if !s.demo {
        return Err(DomainError::Forbidden.into());
    }
    let _p = permit(&app)?;
    let b = store.mobile_get(s.owner, id).await?;
    let trips = app.trip.as_ref().ok_or(DomainError::Unavailable)?;
    // Authorization/ownership precede receipt lookup. A lost response can
    // replay the already committed demo command, never advance twice.
    if let Some(receipt) = trips
        .trip_receipt(s.owner.tenant, id, r.command_id)
        .await
        .map_err(FareError::from)?
    {
        let prior = receipt.command.ok_or(DomainError::Conflict)?;
        if prior.expected_revision != r.expected_revision
            || !matches!(
                prior.transition,
                spector_trip::Action::Accept
                    | spector_trip::Action::Arrive
                    | spector_trip::Action::Start
                    | spector_trip::Action::Complete
            )
        {
            return Err(DomainError::Conflict.into());
        }
        return Ok(Json(store.mobile_get(s.owner, id).await?.passenger()));
    }
    if b.trip.revision != r.expected_revision {
        return Err(DomainError::Conflict.into());
    }
    let transition = match b.trip.state {
        TripState::Assigned => spector_trip::Action::Accept,
        TripState::Accepted => spector_trip::Action::Arrive,
        TripState::Arrived => spector_trip::Action::Start,
        TripState::InProgress => spector_trip::Action::Complete,
        _ => return Err(DomainError::Conflict.into()),
    };
    app.trip
        .as_ref()
        .ok_or(DomainError::Unavailable)?
        .trip_command(
            s.owner.tenant,
            id,
            spector_trip::Command {
                command_id: r.command_id,
                expected_revision: r.expected_revision,
                transition,
            },
        )
        .await
        .map_err(FareError::from)?;
    Ok(Json(store.mobile_get(s.owner, id).await?.passenger()))
}
fn demo<'a>(
    app: &'a App,
    h: &HeaderMap,
) -> Result<(JobOwner, &'a std::sync::Arc<crate::simulation::Manager>), Error> {
    let (s, _) = auth(app, h)?;
    if !s.demo || app.mobile_scenario.is_none() {
        return Err(DomainError::Forbidden.into());
    }
    Ok((
        JobOwner::Mobile(s.owner.tenant, s.owner.session),
        app.simulation.as_ref().ok_or(DomainError::Unavailable)?,
    ))
}
fn sim_error(e: crate::simulation::Error) -> Error {
    use crate::simulation::Error as E;
    match e {
        E::NotFound => FareError::NotFound.into(),
        E::Domain(d) => d.into(),
        E::Invalid(_) => DomainError::Invalid("invalid sandbox scenario").into(),
        E::Busy => DomainError::Unavailable.into(),
        _ => DomainError::Unavailable.into(),
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RunRequest {
    run_id: Uuid,
    requests: u32,
}
async fn run(
    State(app): State<App>,
    h: HeaderMap,
    Json(r): Json<RunRequest>,
) -> Result<Json<crate::simulation::RunView>, Error> {
    let (owner, m) = demo(&app, &h)?;
    let _p = permit(&app)?;
    if ![1000, 10000, 100000, 1000000].contains(&r.requests) {
        return Err(DomainError::Invalid("unsupported workload size").into());
    }
    let mut scenario = app
        .mobile_scenario
        .as_ref()
        .ok_or(DomainError::Unavailable)?
        .as_ref()
        .clone();
    let total = scenario.total_requests();
    let mut assigned = 0u64;
    let mut prefix = 0u64;
    for phase in &mut scenario.phases {
        prefix += u64::from(phase.requests);
        let target = prefix * u64::from(r.requests) / total;
        phase.requests = (target - assigned) as u32;
        assigned = target;
    }
    let (view, _) = m
        .submit(
            owner,
            Submit {
                run_id: r.run_id,
                scenario,
            },
            app.traffic.as_ref().map(|(g, _)| g.clone()),
        )
        .map_err(sim_error)?;
    Ok(Json(view))
}
async fn runs(
    State(app): State<App>,
    h: HeaderMap,
) -> Result<Json<Vec<crate::simulation::RunView>>, Error> {
    let (owner, m) = demo(&app, &h)?;
    let _p = permit(&app)?;
    Ok(Json(m.list(owner).map_err(sim_error)?))
}
async fn run_detail(
    State(app): State<App>,
    h: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<Json<crate::simulation::RunView>, Error> {
    let (owner, m) = demo(&app, &h)?;
    let _p = permit(&app)?;
    Ok(Json(m.get(owner, id).map_err(sim_error)?))
}
async fn run_cancel(
    State(app): State<App>,
    h: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<Json<crate::simulation::RunView>, Error> {
    let (owner, m) = demo(&app, &h)?;
    let _p = permit(&app)?;
    Ok(Json(m.cancel(owner, id).map_err(sim_error)?))
}
