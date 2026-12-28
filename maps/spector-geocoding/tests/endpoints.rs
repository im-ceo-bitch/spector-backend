//! End-to-end synthetic tests from OSM PBF through the operator JSON contract.
use anyhow::Result;
use spector_geocoding::{
    access, build,
    endpoint::*,
    journey::{StopCheck, StopSelection},
    model::*,
    storage, Engine,
};
use spector_map_data::Catalog;
use spector_road_graph::{
    model::{BuildLimits, Coordinate},
    RoadGraph,
};
use std::{path::Path, process::Command};

#[path = "../../examples/journey/fixture.rs"]
mod journey_fixture;

fn c(lon: f64, lat: f64) -> Coordinate {
    Coordinate::new(lon, lat).unwrap()
}
fn fixture() -> Result<(RoadGraph, Artifact, access::AccessArtifact)> {
    named_fixture("endpoints")
}
fn named_fixture(name: &str) -> Result<(RoadGraph, Artifact, access::AccessArtifact)> {
    let dir = tempfile::tempdir()?;
    let catalog = Catalog::new(dir.path());
    let manifest =
        Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../examples/{name}/manifest.json"));
    catalog.sync(&manifest, true)?;
    let snapshot = catalog.open(&format!("saudi-{name}-synthetic"), Some("v1"))?;
    let graph = RoadGraph::new(spector_road_graph::build(
        &snapshot,
        "osm",
        BuildLimits::default(),
    )?)?;
    let gaz = build(&snapshot, "osm", &graph)?;
    let data = access::build(&snapshot, &gaz, &graph, [46.66, 24.69, 46.68, 24.71])?;
    Ok((graph, gaz, data))
}
fn engine<'g>(g: &'g RoadGraph, a: Artifact, d: &access::AccessArtifact) -> Result<Engine<'g>> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("access.json");
    let sha = access::save(d, &a, g, &path)?;
    let idx = access::load(&path, &sha, &a, g)?;
    Engine::new(a, g)?.with_access(idx)
}
fn north() -> EndpointRequest {
    EndpointRequest {
        role: EndpointRole::Pickup,
        coordinate: c(46.67108, 24.70014),
        site_id: Some("way:600".into()),
        radius_m: 60.,
        limit: 12,
        horizontal_accuracy_m: None,
        approach_origin: Some(c(46.6718, 24.7)),
    }
}
fn south() -> EndpointRequest {
    EndpointRequest {
        role: EndpointRole::Dropoff,
        coordinate: c(46.67093, 24.69975),
        site_id: Some("way:601".into()),
        approach_origin: Some(c(46.6702, 24.69989)),
        ..north()
    }
}

#[test]
fn arabic_address_and_site_link_match_the_same_accessible_entrance() -> Result<()> {
    let (g, a, d) = fixture()?;
    assert_eq!(
        d.sites
            .iter()
            .find(|s| s.place_id == "way:600")
            .unwrap()
            .entrances,
        [41]
    );
    assert!(!d.entries.iter().any(|e| e.osm_id == 61));
    let engine = engine(&g, a, &d)?;
    let search: SearchRequest = serde_json::from_value(serde_json::json!({
        "query":"", "language":"ar", "structured_address":{"building_number":"1234"}
    }))?;
    let hit = &engine.search(search)?.hits[0];
    assert_eq!(hit.place.id, "way:600");
    assert!(!hit.address_verified);
    let mut q = north();
    q.site_id = Some(hit.place.id.clone());
    q.coordinate = hit.place.coordinate;
    let r = engine.resolve_endpoint(q.clone())?;
    assert_eq!(r.requested_coordinate, q.coordinate);
    let first = &r.candidates()[0];
    assert_eq!(first.site_match, SiteMatch::LinkedEntrance);
    assert_eq!(first.candidate.source_place_id.as_deref(), Some("node:41"));
    assert_eq!(first.candidate.road.osm_way, 100);
    assert_ne!(r.requested_coordinate, first.candidate.road.coordinate);
    assert_ne!(
        first.candidate.mapped_point,
        Some(first.candidate.road.coordinate)
    );
    assert!(r
        .candidates()
        .iter()
        .all(|item| item.candidate.source_place_id.as_deref() != Some("node:61")));
    Ok(())
}

#[test]
fn one_way_walks_keep_role_order_entrance_and_endpoint_gaps() -> Result<()> {
    let (g, a, d) = fixture()?;
    let e = engine(&g, a, &d)?;
    for (mut q, way, entry) in [(north(), 100, 41), (south(), 101, 51)] {
        let result = e.resolve_endpoint(q.clone())?;
        let item = &result.candidates()[0];
        assert!(!result.fallback_required(), "{item:?}");
        assert_eq!(item.site_match, SiteMatch::LinkedEntrance);
        let candidate = &item.candidate;
        assert_eq!(candidate.geometric_side, GeometricSide::Right);
        assert_eq!(candidate.road.osm_way, way);
        assert_eq!(candidate.geometric_side_edge_id, candidate.road.edge_id);
        assert_eq!(candidate.source_place_id, Some(format!("node:{entry}")));
        assert!(
            matches!(candidate.approach,Approach::MatchedRoad{arrival_edge_id, distance_m, ..}
            if arrival_edge_id == candidate.road.edge_id && distance_m > 60.)
        );
        let WalkingEvidence::MappedPath {
            from,
            to,
            geometry,
            distance_m,
            passenger_gap_m,
            road_gap_m,
        } = &candidate.walking
        else {
            panic!("walk absent")
        };
        assert_eq!(geometry.len(), 3);
        assert_eq!(geometry[0], *from);
        assert_eq!(Some(geometry[1]), candidate.mapped_point);
        assert_eq!(geometry[2], *to);
        let (passenger, road) = if q.role == EndpointRole::Pickup {
            (from, to)
        } else {
            (to, from)
        };
        assert!(q.coordinate.distance_m(*passenger) < 0.01 && *passenger_gap_m < 0.01);
        assert!(
            (candidate.road.coordinate.distance_m(*road) - road_gap_m).abs() < 0.01
                && *road_gap_m > 6.
        );
        let len: f64 = geometry.windows(2).map(|w| w[0].distance_m(w[1])).sum();
        assert!((len - distance_m).abs() < 0.03);
        assert!(candidate.requires_local_confirmation);
        assert!(
            !result.curb_side_verified
                && !result.stopping_permission_verified
                && !result.pedestrian_access_verified
        );
        q.role = if q.role == EndpointRole::Pickup {
            EndpointRole::Dropoff
        } else {
            EndpointRole::Pickup
        };
        let wrong = e.resolve_endpoint(q)?;
        assert!(wrong.fallback_required());
        assert!(wrong
            .fallback_reasons()
            .contains(&FallbackReason::AccessPathUnconfirmed));
        assert!(wrong.selection(&item.selection_id).is_none());
    }
    Ok(())
}

#[test]
fn no_site_exact_entry_and_unknown_site_are_distinct() -> Result<()> {
    let (g, a, d) = fixture()?;
    let e = engine(&g, a, &d)?;
    let mut q = north();
    for (site, expected) in [
        (None, SiteMatch::NotRequested),
        (Some("node:41"), SiteMatch::ExactPoint),
        (Some("way:600"), SiteMatch::LinkedEntrance),
        (Some("way:999"), SiteMatch::Unmatched),
    ] {
        q.site_id = site.map(str::to_owned);
        let r = e.resolve_endpoint(q.clone())?;
        assert_eq!(r.candidates()[0].site_match, expected);
        assert_eq!(
            r.fallback_required(),
            expected == SiteMatch::Unmatched,
            "{r:?}"
        );
    }
    q.site_id = Some("node:60".into());
    let r = e.resolve_endpoint(q)?;
    assert_eq!(r.candidates()[0].site_match, SiteMatch::ExactPoint);
    assert!(r
        .fallback_reasons()
        .contains(&FallbackReason::AccessPathUnconfirmed));
    assert!(matches!(
        r.candidates()[0].candidate.walking,
        WalkingEvidence::NoMappedPath
    ));
    Ok(())
}

#[test]
fn selection_cannot_survive_new_intent_missing_layer_or_policy_exclusion() -> Result<()> {
    let (g, a, d) = fixture()?;
    let e = engine(&g, a.clone(), &d)?;
    let mut q = north();
    let mut r = e.resolve_endpoint(q.clone())?;
    let id = r.candidates()[0].selection_id.clone();
    assert_eq!(id.len(), 64);
    q.approach_origin = None;
    assert!(e.resolve_endpoint(q.clone())?.selection(&id).is_some());
    assert!(Engine::new(a, &g)?
        .resolve_endpoint(q.clone())?
        .selection(&id)
        .is_none());
    q.coordinate.lat += 0.000001;
    assert!(e.resolve_endpoint(q)?.selection(&id).is_none());
    assert!(!r.fallback_required());
    r.retain_candidates(|item| item.site_match == SiteMatch::Unmatched);
    assert!(!r.candidates().is_empty());
    assert!(r.selection(&id).is_none());
    assert!(r.fallback_required());
    assert!(r
        .fallback_reasons()
        .contains(&FallbackReason::RequestedSiteUnmatched));
    r.retain_candidates(|_| false);
    assert_eq!(r.fallback_reasons(), [FallbackReason::NoCandidates]);
    Ok(())
}

#[test]
fn no_teleport_between_disconnected_parallel_carriageways() -> Result<()> {
    let (g, a, d) = fixture()?;
    let e = engine(&g, a, &d)?;
    let mut q = north();
    q.approach_origin = Some(c(46.6704, 24.69989));
    let r = e.resolve_endpoint(q.clone())?;
    assert!(r.fallback_required());
    assert_eq!(r.candidates()[0].candidate.road.osm_way, 100);
    let same = r
        .candidates()
        .iter()
        .find(|i| {
            i.candidate.road.osm_way == 100 && i.candidate.geometric_side == GeometricSide::Right
        })
        .unwrap();
    assert!(matches!(same.candidate.approach, Approach::Unreachable));
    assert!(same
        .fallback_reasons
        .contains(&FallbackReason::ApproachUnconfirmed));
    assert!(r.candidates().iter().all(|i| !matches!(
        i.candidate.approach,
        Approach::MatchedRoad { .. }
    ) || i.candidate.road.osm_way == 101));
    q.approach_origin = Some(c(46.68, 24.71));
    let r = e.resolve_endpoint(q)?;
    assert!(r
        .candidates()
        .iter()
        .all(|i| matches!(i.candidate.approach, Approach::NoOriginSnap)));
    assert!(r.fallback_required());
    Ok(())
}

#[test]
fn uncertainty_limits_boundaries_and_invalid_inputs_are_explicit() -> Result<()> {
    let (g, a, d) = fixture()?;
    let e = engine(&g, a, &d)?;
    let mut q = north();
    q.limit = 1;
    q.horizontal_accuracy_m = Some(40.);
    let r = e.resolve_endpoint(q.clone())?;
    assert_eq!(r.candidates().len(), 1);
    assert!(r.candidate_search_truncated);
    assert!(r
        .fallback_reasons()
        .contains(&FallbackReason::SideUndetermined));
    q.radius_m = 3.;
    let r = e.resolve_endpoint(q)?;
    assert_eq!(r.fallback_reasons(), [FallbackReason::NoCandidates]);
    for invalid in [
        EndpointRequest {
            site_id: Some(" ".into()),
            ..north()
        },
        EndpointRequest {
            limit: 13,
            ..north()
        },
        EndpointRequest {
            radius_m: f64::INFINITY,
            ..north()
        },
        EndpointRequest {
            horizontal_accuracy_m: Some(f64::NAN),
            ..north()
        },
        EndpointRequest {
            horizontal_accuracy_m: Some(-1.),
            ..north()
        },
        EndpointRequest {
            coordinate: c(69., 41.),
            ..north()
        },
        EndpointRequest {
            approach_origin: Some(c(69., 41.)),
            ..north()
        },
    ] {
        assert!(e.resolve_endpoint(invalid).is_err());
    }
    let mut json = serde_json::to_value(north())?;
    json["untrusted_extra"] = true.into();
    assert!(serde_json::from_value::<EndpointRequest>(json).is_err());
    let e = e.with_service_bounds([46.67103, 24.69995, 46.672, 24.701])?;
    let r = e.resolve_endpoint(north())?;
    assert!(r.fallback_required());
    assert!(r
        .candidates()
        .iter()
        .all(|i| !matches!(i.candidate.walking, WalkingEvidence::MappedPath { .. })));
    Ok(())
}

#[test]
fn visible_entrance_cannot_authorize_a_building_outside_service() -> Result<()> {
    let (g, a, d) = fixture()?;
    let e = engine(&g, a, &d)?;
    let mut q = EndpointRequest {
        coordinate: c(46.67108, 24.70008),
        approach_origin: None,
        ..north()
    };
    let original = select(&e, q.clone(), 0)?;
    let to = select(&e, south(), 0)?;
    assert!(matches!(
        e.validate_stops(original.clone(), to.clone(), |_, _, _| true)?,
        StopCheck::Ready { .. }
    ));
    // The pin, entrance, footpath and road are still in the service area.
    // The building's address point, north of the entrance, is now outside.
    let e = e.with_service_bounds([46.67, 24.6996, 46.672, 24.70010])?;
    let result = e.resolve_endpoint(q.clone())?;
    assert!(result
        .fallback_reasons()
        .contains(&FallbackReason::RequestedSiteUnmatched));
    assert!(result
        .candidates()
        .iter()
        .all(|c| c.site_match == SiteMatch::Unmatched
            && !c.candidate.linked_site_ids.iter().any(|id| id == "way:600")));
    assert!(matches!(
        e.validate_stops(original, to, |_, _, _| true)?,
        StopCheck::Review { role: EndpointRole::Pickup, reasons }
            if reasons.contains(&FallbackReason::RequestedSiteUnmatched)
    ));
    let legacy = e.pickup(PickupRequest {
        coordinate: q.coordinate,
        radius_m: q.radius_m,
        limit: q.limit,
        driver_origin: None,
        site_id: q.site_id.clone(),
    })?;
    assert!(legacy.fallback_required);
    assert!(matches!(legacy.site_status, SiteStatus::NoMappedEntrances));
    assert!(legacy
        .candidates
        .iter()
        .all(|c| !c.linked_site_ids.iter().any(|id| id == "way:600")));
    q.site_id = Some("node:41".into());
    let result = e.resolve_endpoint(q)?;
    assert!(!result.fallback_required());
    assert_eq!(result.candidates()[0].site_match, SiteMatch::ExactPoint);
    Ok(())
}

#[test]
fn legacy_pickup_does_not_expose_a_walk_outside_service() -> Result<()> {
    let (g, a, d) = fixture()?;
    let e = engine(&g, a, &d)?.with_service_bounds([46.67103, 24.69995, 46.672, 24.701])?;
    let q = north();
    let result = e.pickup(PickupRequest {
        coordinate: q.coordinate,
        radius_m: q.radius_m,
        limit: q.limit,
        driver_origin: None,
        site_id: q.site_id,
    })?;
    assert!(result
        .candidates
        .iter()
        .any(|c| matches!(c.walking, WalkingEvidence::OutsideCoverage)));
    assert!(result.fallback_required);
    assert!(result
        .candidates
        .iter()
        .all(|c| !matches!(c.walking, WalkingEvidence::MappedPath { .. })));
    Ok(())
}

#[test]
fn operator_cli_uses_pinned_assets_and_explicit_mode() -> Result<()> {
    let (g, a, d) = fixture()?;
    let dir = tempfile::tempdir()?;
    let file = |name: &str| dir.path().join(name);
    spector_road_graph::storage::save(g.artifact(), &file("graph.zst"))?;
    storage::save(&a, &file("gaz.json"))?;
    let sha = access::save(&d, &a, &g, &file("access.json"))?;
    let cmd = |directed: bool, hash: &str| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_spector-geocoding"));
        cmd.current_dir(dir.path()).args([
            "pickup",
            "gaz.json",
            "--graph",
            "graph.zst",
            "--access",
            "access.json",
            "--access-sha256",
            hash,
            "--request",
            "request.json",
        ]);
        if directed {
            cmd.arg("--directed");
        }
        cmd.output()
    };
    for q in [north(), south()] {
        std::fs::write(file("request.json"), serde_json::to_vec(&q)?)?;
        let out = cmd(true, &sha)?;
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let r: serde_json::Value = serde_json::from_slice(&out.stdout)?;
        assert_eq!(r["endpoint_version"], ENDPOINT_VERSION);
        assert_eq!(r["role"], serde_json::to_value(q.role)?);
        assert_eq!(r["fallback_required"], false);
        assert_eq!(r["access_sha256"], sha);
        assert!(!cmd(false, &sha)?.status.success());
        assert!(!cmd(true, &"0".repeat(64))?.status.success());
    }
    std::fs::write(
        file("request.json"),
        serde_json::to_vec(&serde_json::json!({"coordinate":north().coordinate}))?,
    )?;
    assert!(!cmd(true, &sha)?.status.success());
    let out = cmd(false, &sha)?;
    assert!(out.status.success());
    let old: serde_json::Value = serde_json::from_slice(&out.stdout)?;
    assert!(old.get("endpoint_version").is_none());
    assert_eq!(old["pickup_version"], "saudi-pickup-v2");
    Ok(())
}

#[test]
fn equally_close_parallel_origins_do_not_imply_a_route() -> Result<()> {
    let (g, a, d) = fixture()?;
    let e = engine(&g, a, &d)?;
    let mut q = north();
    q.approach_origin = Some(c(46.6718, 24.699945));
    let r = e.resolve_endpoint(q)?;
    assert!(r.approach_origin_ambiguous && r.fallback_required());
    assert!(r
        .fallback_reasons()
        .contains(&FallbackReason::AmbiguousApproachOrigin));
    assert!(r
        .candidates()
        .iter()
        .all(|i| matches!(i.candidate.approach, Approach::NotRequested)));
    let r = e.resolve_endpoint(north())?;
    assert!(!r.approach_origin_ambiguous && !r.fallback_required());
    Ok(())
}

#[test]
fn zone_policy_precedes_shortlist_and_preserves_remaining_choices() -> Result<()> {
    let (g, a, d) = fixture()?;
    let e = engine(&g, a, &d)?;
    let q = EndpointRequest {
        limit: 1,
        ..north()
    };
    let first = e.resolve_endpoint(q.clone())?;
    assert!(!first.fallback_required());
    let filtered = e.resolve_endpoint_with_policy(q.clone(), |p| {
        p.source_place_id.as_deref() != Some("node:41")
    })?;
    assert_eq!(filtered.candidates().len(), 1);
    assert!(filtered.fallback_required());
    assert!(filtered
        .selection(&first.candidates()[0].selection_id)
        .is_none());
    assert!(filtered
        .fallback_reasons()
        .contains(&FallbackReason::RequestedSiteUnmatched));
    let empty = e.resolve_endpoint_with_policy(q, |_| false)?;
    assert!(empty.fallback_required() && empty.candidates().is_empty());
    Ok(())
}

#[test]
fn changed_access_bytes_and_displaced_entry_cannot_reuse_old_selection() -> Result<()> {
    let (g, mut a, mut d) = fixture()?;
    let before = engine(&g, a.clone(), &d)?.resolve_endpoint(north())?;
    d.bounds[0] += 0.001;
    let after = engine(&g, a.clone(), &d)?.resolve_endpoint(north())?;
    assert_ne!(before.access_sha256, after.access_sha256);
    assert!(after
        .selection(&before.candidates()[0].selection_id)
        .is_none());
    a.places
        .iter_mut()
        .find(|p| p.id == "node:41")
        .unwrap()
        .coordinate
        .lon += 0.00003;
    d.gazetteer_sha256 = storage::fingerprint(&a)?;
    assert!(d.validate(&a, &g).is_err());
    Ok(())
}

fn select(engine: &Engine<'_>, request: EndpointRequest, index: usize) -> Result<StopSelection> {
    let fresh = engine.resolve_endpoint(request.clone())?;
    Ok(StopSelection {
        request,
        selection_id: fresh.candidates()[index].selection_id.clone(),
    })
}

#[test]
fn valid_individual_stops_on_disconnected_roads_cannot_make_a_journey() -> Result<()> {
    let (g, a, d) = fixture()?;
    let e = engine(&g, a, &d)?;
    let from = select(&e, north(), 0)?;
    let to = select(&e, south(), 0)?;
    let StopCheck::Ready { stops } = e.validate_stops(from, to, |_, _, _| true)? else {
        panic!("the two individual stops are eligible");
    };
    assert_eq!(stops.graph_sha256(), g.fingerprint());
    let router = spector_routing::Router::new(&g)?;
    let q = stops.journey_request(None, &[]);
    assert!(matches!(
        router.directed_journey(q, Default::default(), Default::default(), None),
        Err(spector_routing::RouteError::NoRoute)
    ));
    Ok(())
}

#[test]
fn stop_policy_changed_selection_and_runner_up_are_never_silently_replaced() -> Result<()> {
    let (g, a, d) = fixture()?;
    let e = engine(&g, a, &d)?;
    let from = select(&e, north(), 0)?;
    let to = select(&e, south(), 0)?;
    assert!(e
        .validate_stops(to.clone(), from.clone(), |_, _, _| true)
        .is_err());
    let mut moved = to.clone();
    moved.request.coordinate.lon += 0.00001;
    assert!(matches!(
        e.validate_stops(from.clone(), moved, |_, _, _| true)?,
        StopCheck::Reselect {
            role: EndpointRole::Dropoff
        }
    ));
    let check = e.validate_stops(from.clone(), to.clone(), |role, pin, candidate| {
        role != EndpointRole::Pickup || pin != north().coordinate || candidate.road.osm_way != 100
    })?;
    assert!(matches!(
        check,
        StopCheck::Reselect {
            role: EndpointRole::Pickup
        }
    ));
    let wrong = select(&e, north(), 1)?;
    let check = e.validate_stops(wrong, to, |_, _, _| true)?;
    assert!(
        matches!(check, StopCheck::Review { role: EndpointRole::Pickup, reasons } if !reasons.is_empty())
    );
    Ok(())
}

#[test]
fn operator_journey_runs_from_osm_via_two_entrances_and_preserves_a_via_way_ban() -> Result<()> {
    let (g, a, d) = named_fixture("journey")?;
    assert_eq!(g.artifact().stats.compiled_via_way_relations, 1);
    let dir = tempfile::tempdir()?;
    let file = |name: &str| dir.path().join(name);
    spector_road_graph::storage::save(g.artifact(), &file("graph.zst"))?;
    storage::save(&a, &file("gaz.json"))?;
    let sha = access::save(&d, &a, &g, &file("access.json"))?;
    let run = |input: &serde_json::Value| -> Result<serde_json::Value> {
        std::fs::write(file("request.json"), serde_json::to_vec(input)?)?;
        let out = Command::new(env!("CARGO_BIN_EXE_spector-geocoding"))
            .current_dir(dir.path())
            .args([
                "journey",
                "gaz.json",
                "--graph",
                "graph.zst",
                "--access",
                "access.json",
                "--access-sha256",
                &sha,
                "--request",
                "request.json",
            ])
            .output()?;
        anyhow::ensure!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        Ok(serde_json::from_slice(&out.stdout)?)
    };
    let layer = access::load(&file("access.json"), &sha, &a, &g)?;
    let engine = Engine::new(a, &g)?.with_access(layer)?;
    let mut q = journey_fixture::request(&engine, g.fingerprint())?;
    let output = run(&q)?;
    assert_eq!(output["status"], "routed");
    assert_eq!(output["operator_stop_policy_checked"], false);
    assert_eq!(output["driver_gps_verified"], false);
    let a = &output["journey"]["approach"];
    let b = &output["journey"]["trip"];
    let ways = |leg: &serde_json::Value| {
        leg["segments"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["osm_way"].as_i64().unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(ways(a), [100, 104, 104, 102]);
    assert_eq!(ways(b), [102, 103]);
    assert_eq!(a["destination_snap"], b["origin_snap"]);
    assert_eq!(b["requested_origin"], q["pickup"]["request"]["coordinate"]);
    assert_eq!(
        b["requested_destination"],
        q["dropoff"]["request"]["coordinate"]
    );
    for role in ["pickup", "dropoff"] {
        assert_eq!(
            output["stops"][role]["selection_id"],
            q[role]["selection_id"]
        );
        assert_eq!(output["stops"][role]["requires_local_confirmation"], true);
    }
    q["priority"] = "pickup_first".into();
    let earliest = run(&q)?;
    assert_eq!(earliest["journey"]["priority"], "pickup_first");
    assert_eq!(ways(&earliest["journey"]["approach"]), [100, 104, 104, 102]);
    // Replan from a driver committed to the prohibited continuation.
    q["driver"]["coordinate"]["lon"] = 46.6715.into();
    q["driver"]["edge_id"] = 1.into();
    assert_eq!(run(&q)?["status"], "no_route");
    q["driver"] = serde_json::Value::Null;
    let preview = run(&q)?;
    assert!(preview["journey"]["approach"].is_null());
    assert_eq!(ways(&preview["journey"]["trip"]), [102, 103]);
    q["dropoff"]["selection_id"] = "stale".into();
    assert_eq!(
        run(&q)?,
        serde_json::json!({"status":"reselect","role":"dropoff"})
    );
    q["graph_sha256"] = "0".repeat(64).into();
    assert!(run(&q)
        .unwrap_err()
        .to_string()
        .contains("journey graph mismatch"));
    Ok(())
}
