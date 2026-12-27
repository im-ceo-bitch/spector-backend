use serde_json::{json, Value};
use spector_core::{contracts::*, RuntimeMode};

const ROUTE: &str = include_str!("../../../core/examples/core-contracts/route-evaluation-v1.json");
const INPUT: &str = include_str!("../../../core/examples/core-contracts/experiment-input-v1.json");
const ETA: &str = "saudi-eta-frozen-current-v1";

fn route() -> RouteEvaluation {
    serde_json::from_str(ROUTE).unwrap()
}
fn experiment() -> ExperimentInput {
    serde_json::from_str(INPUT).unwrap()
}
fn hash(ch: char) -> Sha256Hex {
    Sha256Hex::parse(&ch.to_string().repeat(64)).unwrap()
}
fn validate_route(r: &RouteEvaluation) -> Result<(), ContractError> {
    r.require(&hash('a'), ETA, 1)
}

#[test]
fn exact_json_fixture_round_trip() {
    let r = route();
    validate_route(&r).unwrap();
    assert_eq!(
        serde_json::to_value(r).unwrap(),
        serde_json::from_str::<Value>(ROUTE).unwrap()
    );
    let e = experiment();
    e.validate().unwrap();
    assert_eq!(
        serde_json::to_value(e).unwrap(),
        serde_json::from_str::<Value>(INPUT).unwrap()
    );
}

#[test]
fn malformed_hash_and_unknown_fields_rejected_at_decode() {
    for value in [
        "A".repeat(64),
        "g".repeat(64),
        "a".repeat(63),
        "a".repeat(65),
    ] {
        assert!(Sha256Hex::parse(&value).is_err());
        assert!(serde_json::from_value::<Sha256Hex>(json!(value)).is_err());
    }
    let mut value: Value = serde_json::from_str(ROUTE).unwrap();
    value["unrecognized_field"] = json!(true);
    assert!(serde_json::from_value::<RouteEvaluation>(value).is_err());
}

#[test]
fn incompatible_schema_policy_graph_and_snapshot_rejected() {
    let mut r = route();
    r.schema_version = 2;
    assert_eq!(validate_route(&r), Err(ContractError::UnsupportedSchema));
    let mut r = route();
    r.policy.schema_version = 2;
    assert_eq!(validate_route(&r), Err(ContractError::PolicyMismatch));
    let mut r = route();
    r.graph_sha256 = hash('b');
    assert_eq!(validate_route(&r), Err(ContractError::GraphMismatch));
    let mut r = route();
    r.traffic_window.as_mut().unwrap().graph_sha256 = hash('b');
    assert_eq!(validate_route(&r), Err(ContractError::GraphMismatch));
}

#[test]
fn traffic_window_half_open_and_missing_are_explicit() {
    let mut r = route();
    let window = r.traffic_window.clone().unwrap();
    r.evaluated_at_ms = window.as_of_ms;
    validate_route(&r).unwrap();
    r.evaluated_at_ms = window.as_of_ms - 1;
    assert_eq!(validate_route(&r), Err(ContractError::InvalidTime));
    r.traffic_status = TrafficValidity::NotYetValid;
    validate_route(&r).unwrap();
    r.evaluated_at_ms = window.expires_at_ms;
    assert_eq!(validate_route(&r), Err(ContractError::InvalidTime));
    r.traffic_status = TrafficValidity::Expired;
    validate_route(&r).unwrap();
    r.traffic_window = None;
    assert_eq!(validate_route(&r), Err(ContractError::InvalidTime));
    r.traffic_status = TrafficValidity::Missing;
    validate_route(&r).unwrap();
}

#[test]
fn invalid_timestamp_and_inverted_window_fail_closed() {
    for t in [i64::MIN, 0, i64::MAX] {
        let mut r = route();
        r.evaluated_at_ms = t;
        assert_eq!(validate_route(&r), Err(ContractError::InvalidTime));
    }
    let mut r = route();
    let w = r.traffic_window.as_mut().unwrap();
    w.expires_at_ms = w.as_of_ms;
    assert_eq!(validate_route(&r), Err(ContractError::InvalidTime));
}

#[test]
fn comparison_requires_same_workload_scenario_route_and_data_label() {
    let baseline = experiment();
    baseline.require_comparable(&baseline.clone()).unwrap();
    let mut challenger = baseline.clone();
    challenger.scenario_sha256 = hash('d');
    assert_eq!(
        baseline.require_comparable(&challenger),
        Err(ContractError::Incomparable)
    );
    let mut challenger = baseline.clone();
    challenger.workload_sha256 = hash('d');
    assert_eq!(
        baseline.require_comparable(&challenger),
        Err(ContractError::Incomparable)
    );
    let mut challenger = baseline.clone();
    challenger.graph_sha256 = Some(hash('e'));
    assert_eq!(
        baseline.require_comparable(&challenger),
        Err(ContractError::Incomparable)
    );
    let mut challenger = baseline.clone();
    challenger.source = WorkloadSource::OperatorReplay;
    assert_eq!(
        baseline.require_comparable(&challenger),
        Err(ContractError::Incomparable)
    );
}

#[test]
fn experiment_rejects_production_and_ambiguous_graph() {
    let mut e = experiment();
    e.runtime_mode = RuntimeMode::Production;
    assert_eq!(e.validate(), Err(ContractError::InvalidExperiment));
    let mut e = experiment();
    e.graph_sha256 = None;
    assert_eq!(e.validate(), Err(ContractError::InvalidExperiment));
    e.route_basis = ExperimentRouteBasis::AssumedMatrix;
    e.validate().unwrap();
    e.graph_sha256 = Some(hash('a'));
    assert_eq!(e.validate(), Err(ContractError::InvalidExperiment));
}

#[test]
fn manifest_has_no_implicit_graph_or_readiness() {
    let m = serde_json::to_value(ContractManifest::new(RuntimeMode::Sandbox, None)).unwrap();
    assert_eq!(m["schema_version"], SCHEMA_VERSION);
    assert_eq!(m["runtime_mode"], "sandbox");
    assert!(m["graph_sha256"].is_null());
    assert_eq!(m["coordinate_order"], json!(["lon", "lat"]));
    assert_eq!(m["money_unit"], "halala");
    assert!(m.get("ready").is_none());
    assert!(m.get("token").is_none());
}
