//! Offline, synthetic replay. No vehicle availability or booking is inferred.
use anyhow::Result;
use serde_json::{json, Value};
use spector_map_data::Catalog;
use spector_road_graph::{build, model::BuildLimits, storage, RoadGraph};
use spector_route_matrix::{fleet::FleetRequest, MatrixEngine, MatrixLimits};
use spector_routing::{
    fleet::{FleetCell, MAX_DRIVERS, MAX_HISTORY, MAX_REVERSALS},
    RouteError,
};
use std::{fs, path::PathBuf, process::Command};

fn example() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../examples/journey")
}

fn fixture() -> Result<(RoadGraph, Value)> {
    let tmp = tempfile::tempdir()?;
    let catalog = Catalog::new(tmp.path().join("maps"));
    catalog.sync(&example().join("manifest.json"), true)?;
    let graph = RoadGraph::new(build(
        &catalog.open("saudi-journey-synthetic", Some("v1"))?,
        "osm",
        BuildLimits::default(),
    )?)?;
    // The fixture's directed edge IDs must still describe the same roads.
    let ways: Vec<_> = graph.artifact().edges.iter().map(|e| e.osm_way).collect();
    assert_eq!(ways, [100, 101, 102, 103, 104, 104]);
    let mut request: Value = serde_json::from_slice(&fs::read(example().join("fleet.json"))?)?;
    request["graph_sha256"] = graph.fingerprint().into();
    Ok((graph, request))
}

#[test]
fn cli_keeps_identifiers_and_reports_only_static_road_evidence() -> Result<()> {
    let (graph, fleet) = fixture()?;
    let tmp = tempfile::tempdir()?;
    let artifact = tmp.path().join("graph.zst");
    storage::save(graph.artifact(), &artifact)?;
    let request = tmp.path().join("fleet.json");
    fs::write(&request, serde_json::to_vec(&fleet)?)?;
    let cli = |flags: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_spector-route-matrix"))
            .arg(&artifact)
            .arg("--request")
            .arg(&request)
            .args(flags)
            .output()
    };
    let output = cli(&["--fleet"])?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(report["graph_sha256"], graph.fingerprint());
    assert_eq!(report["basis"], "static_directed_road_model");
    assert_eq!(report["telemetry_verified"], false);
    assert_eq!(report["availability_verified"], false);
    let rows = report["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["order_id"], "restricted-exit");
    assert_eq!(rows[0]["objective"], "fastest");
    assert_eq!(rows[0]["road_cost_unit"], "milliseconds");
    assert_eq!(rows[0]["priority"], "pickup_first");
    let cells = rows[0]["cells"].as_array().unwrap();
    assert_eq!(cells.len(), 3);
    assert_eq!(cells[0]["vehicle_id"], "near-101");
    assert_eq!(cells[0]["requested_driver"]["edge_id"], 1);
    assert_eq!(cells[0]["status"], "unreachable");
    assert!(cells[0].get("approach").is_none());
    assert_eq!(cells[1]["vehicle_id"], "far-100");
    assert_eq!(cells[2]["vehicle_id"], "twin-100");
    assert_eq!(cells[1]["status"], "reachable");
    assert_eq!(cells[1]["approach"], cells[2]["approach"]);
    assert_eq!(cells[1]["trip"], cells[2]["trip"]);
    let metres = cells[1]["approach"]["distance_m"].as_f64().unwrap();
    assert!((metres - 225.75).abs() < 0.1);
    assert_eq!(cells[1]["approach"]["observed_segments"], 0);
    assert_eq!(rows[1]["order_id"], "shared-passenger-leg");
    assert_eq!(rows[1]["objective"], "shortest");
    assert_eq!(rows[1]["road_cost_unit"], "millimetres");
    assert_eq!(rows[1]["priority"], "total");
    assert_eq!(rows[1]["avoid_tolls"], true);
    let second = &rows[1]["cells"];
    assert_eq!(second[0]["vehicle_id"], "far-100");
    assert_eq!(second[1]["vehicle_id"], "early-100");
    assert_eq!(second[0]["status"], "reachable");
    assert_eq!(second[1]["status"], "reachable");
    assert_ne!(second[0]["approach"], second[1]["approach"]);
    assert_eq!(second[0]["trip"], second[1]["trip"]);
    assert_eq!(report["stats"]["reused_cells"], 1);
    assert_eq!(report["stats"]["shared_trip_searches"], 1);

    for flags in [vec![], vec!["--fleet", "--max-total-expanded", "1"]] {
        let failed = cli(&flags)?;
        assert!(!failed.status.success());
        assert!(failed.stdout.is_empty());
    }
    let legacy = tmp.path().join("matrix.json");
    fs::write(
        &legacy,
        serde_json::to_vec(&json!({
            "origins": [{"lon": 46.6705, "lat": 24.7}],
            "destinations": [{"lon": 46.67075, "lat": 24.7}]
        }))?,
    )?;
    let old = Command::new(env!("CARGO_BIN_EXE_spector-route-matrix"))
        .arg(&artifact)
        .arg("--request")
        .arg(legacy)
        .output()?;
    assert!(
        old.status.success(),
        "{}",
        String::from_utf8_lossy(&old.stderr)
    );
    let ordinary: Value = serde_json::from_slice(&old.stdout)?;
    assert_eq!(ordinary["rows"][0][0]["status"], "reachable");
    Ok(())
}

#[test]
fn reject_ambiguous_identities_and_oversized_inputs() -> Result<()> {
    let (graph, input) = fixture()?;
    let request: FleetRequest = serde_json::from_value(input)?;
    let engine = MatrixEngine::new(&graph)?;
    let invalid = |r: &FleetRequest| {
        assert!(matches!(
            engine.fleet_matrix(r, MatrixLimits::default()),
            Err(RouteError::InvalidRequest(_))
        ));
    };
    let mut r = request.clone();
    r.orders[1].order_id = r.orders[0].order_id.clone();
    invalid(&r);
    let mut r = request.clone();
    r.orders[0].drivers[2].vehicle_id = r.orders[0].drivers[1].vehicle_id.clone();
    invalid(&r);
    let mut r = request.clone();
    r.orders[1].drivers[0].point.coordinate.lon += 0.00001;
    invalid(&r);
    let mut r = request.clone();
    r.orders[0].drivers[0].preceding_edges.clear();
    r.orders[1]
        .drivers
        .push(request.orders[0].drivers[0].clone());
    invalid(&r);
    let mut r = request.clone();
    r.orders[0].drivers[0].vehicle_id.clear();
    invalid(&r);
    let mut r = request.clone();
    r.orders[1].drivers = vec![request.orders[1].drivers[0].clone(); MAX_DRIVERS + 1];
    invalid(&r);
    let mut r = request.clone();
    r.orders[1].drivers[1].preceding_edges = vec![0; MAX_HISTORY + 1];
    invalid(&r);
    let mut r = request.clone();
    r.orders[1].permitted_reversals = vec![(0, 1); MAX_REVERSALS + 1];
    invalid(&r);
    let mut r = request.clone();
    r.graph_sha256 = "0".repeat(64);
    invalid(&r);
    let mut extra = serde_json::to_value(&request)?;
    extra["orders"][0]["drivers"][0]["available"] = json!(true);
    assert!(serde_json::from_value::<FleetRequest>(extra).is_err());
    Ok(())
}

#[test]
fn empty_rows_and_off_edge_observations_preserve_input_slots() -> Result<()> {
    let (graph, input) = fixture()?;
    let mut request: FleetRequest = serde_json::from_value(input)?;
    request.orders[0].drivers.clear();
    request.orders[1].drivers[0].point.coordinate.lat += 0.0005;
    let report = MatrixEngine::new(&graph)?.fleet_matrix(&request, MatrixLimits::default())?;
    assert!(report.rows[0].cells.is_empty());
    let cells = &report.rows[1].cells;
    assert_eq!(cells[0].vehicle_id, "far-100");
    assert!(matches!(cells[0].result, FleetCell::NoDriverSnap));
    assert_eq!(cells[1].vehicle_id, "early-100");
    assert!(matches!(cells[1].result, FleetCell::Reachable { .. }));
    Ok(())
}
