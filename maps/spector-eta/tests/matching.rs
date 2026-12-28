//! Manual opt-in adapter using invented, tenant-scoped sample records.
use spector_core::TenantId;
use spector_eta::matching::{MatchingGrant, MatchingSession};
use spector_road_graph::RoadGraph;
use spector_routing::{matching::MatchState, Router};
use spector_telemetry::*;
use uuid::Uuid;

const START: i64 = 1_800_000_000_000;

fn fixture() -> (Router<'static>, MatchingGrant, Record, Record) {
    let temp = tempfile::tempdir().unwrap();
    let catalog = spector_map_data::Catalog::new(temp.path());
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../maps/examples/road-graph/manifest.json");
    catalog.sync(&path, true).unwrap();
    let graph = RoadGraph::new(
        spector_road_graph::build(
            &catalog.open("saudi-synthetic", Some("v1")).unwrap(),
            "osm",
            Default::default(),
        )
        .unwrap(),
    )
    .unwrap();
    let grant = MatchingGrant {
        tenant: TenantId::new(Uuid::new_v4()).unwrap(),
        vehicle_id: Uuid::new_v4(),
        session_id: Uuid::new_v4(),
        starts_at_ms: START,
        expires_at_ms: START + 60_000,
    };
    let data = graph.artifact();
    let edge = data
        .edges
        .iter()
        .max_by(|a, b| a.length_m.total_cmp(&b.length_m))
        .unwrap();
    let a = data.nodes[edge.from as usize].coordinate;
    let b = data.nodes[edge.to as usize].coordinate;
    let sample = |second: i64| {
        let t = START + second * 1000;
        classify(
            grant.vehicle_id,
            Fix {
                sample_id: Uuid::new_v4(),
                recorded_at_ms: t,
                coordinate: a
                    .between(b, 0.37 + (second as f64) * 10. / edge.length_m)
                    .unwrap(),
                accuracy_m: 2.,
                speed_mps: Some(10.),
                heading_deg: Some(a.bearing_deg(b)),
            },
            t,
            None,
        )
    };
    let one = sample(1);
    let two = sample(2);
    (Router::from_shared(graph.into()).unwrap(), grant, one, two)
}

#[test]
fn confirmed_sample_is_local_and_scope_loss_is_terminal() {
    let (r, g, a, b) = fixture();
    let mut session = MatchingSession::begin(&r, g, START).unwrap();
    let first = session.accept(&r, Some(g), &a, a.received_at_ms).unwrap();
    assert_eq!(first.state, MatchState::Acquiring);
    let next = session.accept(&r, Some(g), &b, b.received_at_ms).unwrap();
    assert_eq!(next.state, MatchState::Matched);
    assert_eq!(next.graph_sha256, r.graph_sha256());
    assert!(session.accept(&r, Some(g), &b, b.received_at_ms).is_err());
    for wrong in [
        None,
        Some(MatchingGrant {
            session_id: Uuid::new_v4(),
            ..g
        }),
        Some(MatchingGrant {
            tenant: TenantId::new(Uuid::new_v4()).unwrap(),
            ..g
        }),
        Some(MatchingGrant {
            vehicle_id: Uuid::new_v4(),
            ..g
        }),
    ] {
        let mut session = MatchingSession::begin(&r, g, START).unwrap();
        assert!(session.accept(&r, wrong, &a, a.received_at_ms).is_err());
        assert!(session.accept(&r, Some(g), &a, a.received_at_ms).is_err());
    }
}

#[test]
fn restrict_dates_and_dispositions_and_clear_on_revocation() {
    let (r, g, a, b) = fixture();
    for disposition in [
        Disposition::Historical,
        Disposition::LowAccuracy,
        Disposition::ImplausibleJump,
    ] {
        let mut record = a.clone();
        record.disposition = disposition;
        let mut session = MatchingSession::begin(&r, g, START).unwrap();
        assert!(session
            .accept(&r, Some(g), &record, a.received_at_ms)
            .is_err());
        assert_eq!(
            session
                .accept(&r, Some(g), &b, b.received_at_ms)
                .unwrap()
                .state,
            MatchState::Acquiring
        );
    }
    assert!(MatchingSession::begin(&r, g, g.expires_at_ms).is_err());
    assert!(MatchingSession::begin(&r, g, START - 1).is_err());
    for now in [START, a.received_at_ms + 8_001, g.expires_at_ms] {
        let mut session = MatchingSession::begin(&r, g, START).unwrap();
        assert!(session.accept(&r, Some(g), &a, now).is_err());
    }
    let mut session = MatchingSession::begin(&r, g, START).unwrap();
    session.accept(&r, Some(g), &a, a.received_at_ms).unwrap();
    session.revoke();
    assert!(session.accept(&r, Some(g), &b, b.received_at_ms).is_err());
}
