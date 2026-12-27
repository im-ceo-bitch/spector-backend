//! Single-process consumer of the public Maps libraries. All inputs are
//! synthetic. The acceptance criteria run before emitting a JSON report.
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use spector_core::TenantId;
use spector_eta::{
    fleet::Status,
    live::{Leg, Scope},
    service::{Input, Lease, Read, Recheck, Rules, Version},
    tracking::{passenger, Duty, Sample},
    DirectedStops, EtaEngine, RouteEtaRequest,
};
use spector_geocoding::{
    access, build,
    endpoint::EndpointRole,
    journey::{StopCheck, StopSelection},
    Engine,
};
use spector_map_data::Catalog;
use spector_road_graph::{model::BuildLimits, RoadGraph};
use spector_telemetry::{classify, Coordinate, Disposition, Fix, Location};
use spector_traffic::{SnapshotSlice, TrafficGraph};
use std::{path::Path, sync::Arc};
use uuid::Uuid;

const T: i64 = 1_800_000_000_000;
const DIR: &str = "maps/examples/journey";

fn gps(vehicle: Uuid, offset: i64, lon: f64, lat: f64) -> Result<Location> {
    let time = T + offset;
    let fix = Fix {
        sample_id: Uuid::from_u128(vehicle.as_u128() * 10_000_000 + time as u128),
        recorded_at_ms: time,
        coordinate: Coordinate::new(lon, lat)?,
        accuracy_m: 3.,
        speed_mps: None,
        heading_deg: None,
    };
    let record = classify(vehicle, fix, time + 100, None);
    ensure!(record.disposition == Disposition::Published);
    Ok(Location::at(record, time + 100))
}

fn event<S>(scope: S, sequence: u64, location: &Location) -> Sample<'_, S> {
    Sample {
        scope,
        sequence,
        location,
        now_ms: location.record.received_at_ms,
    }
}

fn main() -> Result<()> {
    let root = std::env::args_os()
        .nth(1)
        .context("missing scratch directory")?;
    let dir = Path::new(&root);
    let catalog = Catalog::new(dir.join("map"));
    catalog.sync(&Path::new(DIR).join("manifest.json"), true)?;
    let snapshot = catalog.open("saudi-journey-synthetic", Some("v1"))?;
    let road = Arc::new(RoadGraph::new(spector_road_graph::build(
        &snapshot,
        "osm",
        BuildLimits::default(),
    )?)?);
    let gaz = build(&snapshot, "osm", &road)?;
    let data = access::build(&snapshot, &gaz, &road, [46.66, 24.69, 46.68, 24.71])?;
    let file = dir.join("access.json");
    let sha = access::save(&data, &gaz, &road, &file)?;
    let index = access::load(&file, &sha, &gaz, &road)?;
    let geo = Engine::new(gaz, &road)?.with_access(index)?;
    let traffic = Arc::new(TrafficGraph::from_shared(road.clone())?);
    let eta = EtaEngine::new(traffic.clone())?;
    let req: Value = serde_json::from_slice(&std::fs::read(Path::new(DIR).join("request.json"))?)?;
    ensure!(req["graph_sha256"] == eta.graph_sha());
    let a: StopSelection = serde_json::from_value(req["pickup"].clone())?;
    let b: StopSelection = serde_json::from_value(req["dropoff"].clone())?;
    for stop in [&a, &b] {
        let response = geo.resolve_endpoint(stop.request.clone())?;
        let choice = response.candidates().first().context("no entrance")?;
        ensure!(choice.selection_id == stop.selection_id && choice.fallback_reasons.is_empty());
    }
    // Declare a synthetic no-stop strip containing the projected curb but
    // neither original pin. An earlier selection must become unusable.
    let denied = geo.validate_stops(a.clone(), b.clone(), |role, pin, c| {
        let outside = |p: Coordinate| p.lat < 24.69997;
        role != EndpointRole::Pickup || (outside(pin) && outside(c.road.coordinate))
    })?;
    ensure!(matches!(
        denied,
        StopCheck::Reselect {
            role: EndpointRole::Pickup
        }
    ));
    let approved = || -> Result<_> {
        let result = geo.validate_stops(a.clone(), b.clone(), |role, pin, c| {
            let (wanted, entry) = match role {
                EndpointRole::Pickup => (a.request.coordinate, "node:41"),
                EndpointRole::Dropoff => (b.request.coordinate, "node:51"),
            };
            pin == wanted
                && c.source_place_id.as_deref() == Some(entry)
                && c.road.coordinate.distance_m(wanted) < 20.
        })?;
        let StopCheck::Ready { stops } = result else {
            anyhow::bail!("invalid stop pair")
        };
        Ok(stops)
    };
    let stops = approved()?;
    let pair = stops.pair();
    let owner = Uuid::from_u128(1);
    let version = Version {
        tenant_id: owner,
        order_id: Uuid::from_u128(2),
        order_revision: 1,
        route_revision: 1,
        policy_revision: 1,
    };
    let rules = Rules {
        avoid_tolls: false,
        permitted_reversals: &[],
    };
    let plan = eta.bind_plan(version, pair, rules, |v, p| v == version && p == pair)?;
    let mut records = Vec::new();
    for n in 90..93 {
        for (time, lon) in [(-21_000, 46.6702), (-1000, 46.6708)] {
            records.push(gps(Uuid::from_u128(n), time, lon, 24.7)?.record);
        }
    }
    let generation = traffic.build(TenantId::new(owner)?, T, records)?;
    ensure!(generation.tenant().as_uuid() == owner && generation.meta().observed_edges == 1);
    let slice = || {
        Some(SnapshotSlice {
            meta: generation.meta().clone(),
            observations: generation.observations().clone(),
        })
    };
    let preview = eta.directed_route(plan.request(), plan.stops(), slice(), T)?;
    ensure!(preview.leg.route.requested_origin == a.request.coordinate);
    ensure!(preview.leg.route.requested_destination == b.request.coordinate);
    let duty = |id| Duty {
        tenant_id: owner,
        session_id: Uuid::from_u128(id + 10),
        vehicle_id: Uuid::from_u128(id),
        session_revision: 1,
        started_at_ms: T - 60_000,
    };
    let near = duty(10);
    let far = duty(11);
    let mut near_car = eta.duty_tracker(near, &[])?;
    let mut far_car = eta.duty_tracker(far, &[])?;
    let x = gps(near.vehicle_id, -200, 46.6718, 24.7)?;
    let y = gps(far.vehicle_id, -200, 46.6705, 24.7)?;
    near_car.observe(&eta, event(near, 1, &x))?;
    far_car.observe(&eta, event(far, 1, &y))?;
    let candidates = [
        near_car.candidate(near, x.record.fix.sample_id, T)?,
        far_car.candidate(far, y.record.fix.sample_id, T)?,
    ];
    // Baseline: both legs are reachable when evaluated independently.
    // Joining them through the via-way restriction is precisely the error.
    let approach_only = eta.directed_route(
        RouteEtaRequest {
            origin: x.record.fix.coordinate,
            destination: pair.pickup.requested,
            ..plan.request()
        },
        DirectedStops {
            pickup: candidates[0].matched.context("no near car match")?.point,
            dropoff: pair.pickup.road,
            ..plan.stops()
        },
        slice(),
        T,
    )?;
    ensure!(
        approach_only.leg.route.destination_snap.coordinate
            == preview.leg.route.origin_snap.coordinate
    );
    ensure!(
        approach_only
            .leg
            .route
            .segments
            .first()
            .context("no approach")?
            .osm_way
            == 101
    );
    ensure!(
        preview
            .leg
            .route
            .segments
            .last()
            .context("no trip")?
            .osm_way
            == 103
    );
    let leases = [near, far].map(|duty| Lease {
        duty,
        until_ms: T + 60_000,
    });
    let read = Read {
        tenant_id: owner,
        graph_sha256: eta.graph_sha(),
        traffic_as_of_ms: Some(T),
        now_ms: T,
    };
    let input = [Input {
        plan: &plan,
        leases: &leases,
        candidates: &candidates,
    }];
    let window = eta.prepare_window(read, &input, slice(), T + 10_000, |p| {
        p.pickup.edge_id == pair.pickup.road.edge_id
            && p.dropoff.edge_id == pair.dropoff.road.edge_id
    })?;
    let again = approved()?;
    let rechecked = eta.bind_plan(version, again.pair(), rules, |v, p| {
        v == version && p == pair
    })?;
    let latest = [Input {
        plan: &rechecked,
        ..input[0]
    }];
    let row = &window.checked_rows(
        Read {
            now_ms: T + 100,
            ..read
        },
        &latest,
    )?[0];
    ensure!(row.slots[0].status == Status::Unreachable && row.batch.quotes[0].is_none());
    ensure!(row.slots[1].status == Status::Quoted);
    let quote = row.batch.quotes[1].as_ref().context("missing approach")?;
    ensure!(matches!(
        window.checked_rows(
            Read {
                now_ms: window.expires_at_ms(),
                ..read
            },
            &latest
        ),
        Err(Recheck::Expired)
    ));
    let mut replacement = leases;
    replacement[1].duty.session_revision += 1;
    ensure!(matches!(
        window.checked_rows(
            read,
            &[Input {
                leases: &replacement,
                ..latest[0]
            }]
        ),
        Err(Recheck::Supply)
    ));
    let ride = eta.directed_ride(
        plan.ride_request(far.vehicle_id, 0),
        plan.stops(),
        candidates[1].matched.context("missing match")?,
        Some(y.clone()),
        slice(),
        T,
    )?;
    ensure!(
        ride.pickup.driving_seconds == quote.pickup_seconds
            && ride.passenger.driving_seconds == quote.passenger_seconds
    );
    ensure!(
        ride.pickup.route.destination_snap.coordinate
            == ride.passenger.route.origin_snap.coordinate
    );
    ensure!(
        ride.passenger.route.destination_snap.coordinate
            == preview.leg.route.destination_snap.coordinate
    );
    let approach: Vec<_> = ride
        .pickup
        .route
        .segments
        .iter()
        .map(|s| s.osm_way)
        .collect();
    ensure!(approach == [100, 104, 104, 102]);
    // The harness explicitly assigns the only feasible vehicle. Maps never
    // reserves a vehicle. The two stage changes below are inputs from outside.
    let scope = Scope {
        tenant_id: owner,
        trip_id: version.order_id,
        assignment_id: Uuid::from_u128(3),
        vehicle_id: far.vehicle_id,
        trip_revision: 2,
        route_revision: 1,
        leg: Leg::Pickup,
        started_at_ms: T + 400,
    };
    let planned = eta.bind_plan(
        Version {
            order_revision: 2,
            ..version
        },
        again.pair(),
        rules,
        |_, p| p == pair,
    )?;
    let mut session = planned.live_session(&eta, scope)?;
    let at = |t, x, y| gps(far.vehicle_id, t, x, y);
    let first = at(1500, 46.67065, 24.7)?;
    let (mut tracker, initial) = far_car.assign(
        &eta,
        far,
        y.record.fix.sample_id,
        event(scope, 1, &first),
        &[],
    )?;
    ensure!(initial.motion().is_none());
    let mut pickup_frames = Vec::new();
    let mut cursor = None;
    for (i, loc) in [
        first,
        at(7500, 46.67125, 24.70030)?,
        at(13500, 46.67175, 24.70030)?,
        at(19500, 46.67206, 24.7)?,
    ]
    .iter()
    .enumerate()
    {
        let obs = tracker.observe(&eta, event(scope, 1 + i as u64, loc))?;
        let now = loc.record.received_at_ms;
        let prediction = tracker.update_eta(
            &eta,
            obs.cursor(),
            &mut session,
            slice(),
            now,
            |path, trip| {
                path.destination_snap.edge_id == pair.pickup.road.edge_id
                    && trip.is_some_and(|leg| {
                        leg.origin_snap.coordinate == path.destination_snap.coordinate
                            && leg.destination_snap.edge_id == pair.dropoff.road.edge_id
                    })
            },
        )?;
        let r = passenger::Read {
            scope,
            graph_sha256: eta.graph_sha(),
            latest: obs.cursor(),
            known: cursor.as_ref(),
            traffic_as_of_ms: Some(T),
            now_ms: now,
        };
        let frame = tracker
            .passenger_frame(r, Some(&prediction))
            .context("no pickup view")?;
        ensure!(frame.observed.coordinate == loc.record.fix.coordinate);
        ensure!(frame.playback.is_some() == (i > 0));
        if i == 2 {
            let p = frame.playback.as_ref().context("no bend")?;
            ensure!(p.intervals[0].geometry.len() == 3 && p.intervals[0].cumulative_m[2] > 83.);
        }
        pickup_frames.push(serde_json::to_value(frame)?);
        cursor = Some(obs.cursor().clone());
    }
    let pickup = cursor.context("no previous observation")?;
    let leg = Scope {
        leg: Leg::Dropoff,
        trip_revision: 3,
        started_at_ms: T + 20_000,
        ..scope
    };
    let onboard = at(22_500, 46.67226, 24.7)?;
    let (mut vehicle, start) = tracker.board(&eta, &pickup, event(leg, 1, &onboard), &[])?;
    let final_selection = approved()?;
    let new_plan = eta.bind_plan(
        Version {
            order_revision: 3,
            ..version
        },
        final_selection.pair(),
        rules,
        |_, p| p == pair,
    )?;
    let mut ride_session = new_plan.live_session(&eta, leg)?;
    let mut passenger_frames = Vec::new();
    let mut previous = pickup;
    for (i, loc) in [
        onboard,
        at(28_500, 46.67275, 24.7)?,
        at(32_500, 46.67306, 24.7)?,
    ]
    .iter()
    .enumerate()
    {
        let obs = vehicle.observe(&eta, event(leg, 1 + i as u64, loc))?;
        let now = loc.record.received_at_ms;
        let prediction = vehicle.update_eta(
            &eta,
            obs.cursor(),
            &mut ride_session,
            slice(),
            now,
            |path, next| {
                next.is_none() && path.destination_snap.edge_id == pair.dropoff.road.edge_id
            },
        )?;
        let r = passenger::Read {
            scope: leg,
            graph_sha256: eta.graph_sha(),
            latest: obs.cursor(),
            known: Some(&previous),
            traffic_as_of_ms: Some(T),
            now_ms: now,
        };
        let frame = vehicle
            .passenger_frame(r, Some(&prediction))
            .context("no onboard view")?;
        ensure!(vehicle
            .passenger_frame(passenger::Read { scope, ..r }, Some(&prediction))
            .is_none());
        ensure!(frame.playback.is_some() == (i > 0));
        if i == 0 {
            ensure!(obs.cursor() == start.cursor() && frame.arrival.is_some());
        }
        passenger_frames.push(serde_json::to_value(frame)?);
        previous = obs.cursor().clone();
    }
    let views = json!({"pickup":pickup_frames,"on_trip":passenger_frames});
    let wire = views.to_string();
    for token in [
        "tenant_id",
        "session_id",
        "vehicle_id",
        "sample_id",
        "trip_id",
        "edge_id",
        "graph_sha256",
        "assignment_id",
        "preceding_edges",
    ] {
        ensure!(!wire.contains(token), "internal field in passenger data");
    }
    let report = json!({
        "fixture":"saudi-journey-synthetic/v1",
        "synthetic":true,
        "graph_sha256":eta.graph_sha(),
        "observed_traffic_edges":generation.meta().observed_edges,
        "selection":{"a":pair.pickup.requested,"b":pair.dropoff.requested,
            "a_road":pair.pickup.road.coordinate,"b_road":pair.dropoff.road.coordinate},
        "fleet":{
            "near":{"observed": x.record.fix.coordinate, "approach_only_s":approach_only.leg.driving_seconds, "approach_only_m":approach_only.leg.route.distance_m, "pin_distance_m":x.record.fix.coordinate.distance_m(pair.pickup.requested),"status":row.slots[0].status},
            "far":{"observed": y.record.fix.coordinate, "pin_distance_m":y.record.fix.coordinate.distance_m(pair.pickup.requested),"status":row.slots[1].status,"quote":quote}
        },
        "approach_ways":approach, "approach":ride.pickup.route.geometry,"ride":ride.passenger.route.geometry,
        "frames":views
    });
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}
