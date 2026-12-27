//! Only the exact operator-installed MAPS-03 Riyadh/RUH artifact is enabled.
//! No remote download or request-controlled file path. The graph is dropped
//! after preparing two small immutable matrices shared by the Lab worker.
use crate::scenarios::{self, GenerationInput};
use anyhow::{ensure, Context, Result};
use sha2::{Digest, Sha256};
use spector_simulation::{build_spatial_network, Anchor, Scenario, SpatialNetwork};
use std::{fs::File, io::Read, path::Path, sync::Arc};

pub const GRAPH_SHA: &str = "fdd2356050bc3d1638edfd1d5e85f90e622c92212e13e580059ef7fb6287a8e0";
pub const FILE_SHA: &str = "6a31d74faaa19d57ebd593d43784eadc8fa181fd980d3ca90144b67694e31349";
pub const SOURCE_MANIFEST_SHA: &str =
    "821b18c37fa47ebffc9df8cce561ae805f85e0c8fd74842db429fc7ef43c4268";
pub const FILE_BYTES: u64 = 21_849_443;
pub const RELEASE: &str = "2026-12-24-map01";
pub const REGION: &str = "sa-riyadh-ruh";
pub const SNAPSHOT: &str = "2026-12-24";
pub const ATTRIBUTION: &str = "© OpenStreetMap contributors; Geofabrik extract";
pub type SharedNetwork = Option<Arc<SpatialNetwork>>;

pub fn load(path: &Path) -> Result<SpatialNetwork> {
    // The path belongs to a trusted local operator, never to a HTTP client.
    let mut f = File::open(path).context("open pinned Riyadh graph")?;
    ensure!(
        f.metadata()?.len() == FILE_BYTES,
        "MAPS-03 compressed graph size differs"
    );
    let mut hash = Sha256::new();
    let mut buffer = [0u8; 65536];
    let mut bytes = 0u64;
    loop {
        let n = f.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        bytes += n as u64;
        ensure!(bytes <= FILE_BYTES, "graph file changed while reading");
        hash.update(&buffer[..n]);
    }
    ensure!(
        bytes == FILE_BYTES && format!("{:x}", hash.finalize()) == FILE_SHA,
        "MAPS-03 compressed graph checksum differs"
    );
    let graph = spector_road_graph::storage::load(path)
        .context("load MAPS-03 graph (requires MAPS-03 source overlay)")?;
    let s = &graph.artifact().source;
    ensure!(
        s.region == REGION
            && s.map_release == RELEASE
            && s.manifest_sha256 == SOURCE_MANIFEST_SHA
            && s.dataset == "osm-riyadh"
            && s.upstream_release == "geofabrik-gcc-261224"
            && s.license == "ODbL-1.0"
            && s.attribution == ATTRIBUTION,
        "graph provenance differs from LAB-04 pin"
    );
    let anchors: Vec<Anchor> = serde_json::from_str(include_str!("../data/riyadh-anchors-v1.json"))
        .context("decode anchor catalog")?;
    let network = build_spatial_network(&graph, anchors, false)?;
    ensure!(
        network.data.graph_sha256 == GRAPH_SHA
            && network.data.graph_profile == "saudi-taxi-v1"
            && network.data.cost_model == "saudi-taxi-static-v1",
        "Road graph or route-cost identity mismatch"
    );
    Ok(network)
}
pub fn preset(network: &SpatialNetwork) -> Result<Scenario> {
    let mut generated = scenarios::generate(&GenerationInput {
        region: "riyadh".into(),
        profile: "weekday".into(),
        seed: 20_261_224,
        requests: 19_000,
        fleet: 1700,
        traffic_scale_bps: 10_000,
        name: "Riyadh / RUH — pinned roads, synthetic weekday".into(),
    })
    .map_err(anyhow::Error::msg)?;
    network.pin_scenario(&mut generated.scenario)?;
    Ok(generated.scenario)
}
/// Explicit controlled, non-representative contention fixture. The chosen
/// topology has an alternative for some requests but not all; limited initial
/// stock and a short burst exercise the batch optimizer. No real volumes.
pub fn contended_preset(network: &SpatialNetwork) -> Result<Scenario> {
    let mut s = preset(network)?;
    let index = |id: &str| {
        s.zones
            .iter()
            .position(|z| z.id == id)
            .context("missing contention anchor")
    };
    let (north, center, south) = (index("north")?, index("center")?, index("south")?);
    s.name = "Riyadh — controlled contention (synthetic)".into();
    s.seed = 520;
    for (i, z) in s.zones.iter_mut().enumerate() {
        z.initial_vehicles = if i == north || i == center { 20 } else { 0 };
    }
    s.phases = vec![spector_simulation::Phase {
        name: "Controlled short burst".into(),
        duration_seconds: 1800,
        requests: 240,
        traffic_bps: 8000,
        flows: vec![
            spector_simulation::Flow {
                from: center,
                to: north,
                weight: 1,
            },
            spector_simulation::Flow {
                from: south,
                to: center,
                weight: 1,
            },
        ],
    }];
    network.verify_scenario(
        &s,
        &spector_simulation::SpatialPlan {
            network_sha256: network.network_sha256.clone(),
            corridor: None,
        },
    )?;
    Ok(s)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn controlled_contention_preset_uses_actual_pinned_matrix() {
        let n: SpatialNetwork = serde_json::from_str(include_str!(
            "../../../labs/docs/mobility-lab/lab-04-evidence/road-network.json"
        ))
        .unwrap();
        let s = contended_preset(&n).unwrap();
        assert_eq!(s.total_requests(), 240);
        assert_eq!(s.fleet_size(), 40);
        let plan = spector_simulation::BenchmarkPlan {
            version: 1,
            repetitions: 5,
            demand_bps: Some(15000),
            traffic_bps: Some(11500),
        };
        let spatial = spector_simulation::SpatialPlan {
            network_sha256: n.network_sha256.clone(),
            corridor: None,
        };
        let report = spector_simulation::run_benchmark(
            &s,
            &plan,
            None,
            Some((&n, &spatial)),
            &spector_simulation::Control::default(),
        )
        .unwrap();
        assert_eq!(report.variants.len(), 3);
        // Do not demand a favorable result; this fixture is meaningful if
        // either policy differs on at least one outcome under contention.
        assert!(report
            .variants
            .iter()
            .flat_map(|v| &v.pairs)
            .any(|p| p.baseline != p.spector));
    }
    #[test]
    fn economic_contention_uses_prior_verified_pinned_matrix() {
        use spector_simulation::{
            run_benchmark_commercial, BenchmarkPlan, CommercialPlan, Control, SpatialPlan,
        };
        let n: SpatialNetwork = serde_json::from_str(include_str!(
            "../../../labs/docs/mobility-lab/lab-04-evidence/road-network.json"
        ))
        .unwrap();
        let s = contended_preset(&n).unwrap();
        let plan = BenchmarkPlan {
            version: 1,
            repetitions: 5,
            demand_bps: Some(15000),
            traffic_bps: Some(11500),
        };
        let spatial = SpatialPlan {
            network_sha256: n.network_sha256.clone(),
            corridor: None,
        };
        let report = run_benchmark_commercial(
            &s,
            &plan,
            None,
            Some((&n, &spatial)),
            Some(&CommercialPlan::default()),
            &Control::default(),
        )
        .unwrap();
        let mut unequal = false;
        for v in &report.variants {
            for pair in &v.pairs {
                let c = pair.commercial.as_ref().unwrap();
                let delta = c.spector.cases[1].combined_contribution_halalas
                    - c.baseline.cases[1].combined_contribution_halalas;
                unequal |= delta != 0;
                println!("commercial-contention {:?} seed={} baseline_completed={} spector_completed={} delta_halalas={}",v.arm,pair.seed,pair.baseline.completed,pair.spector.completed,delta);
            }
        }
        // Signed economics can improve, worsen or tie. Do not require a win.
        assert!(unequal, "fixture must exercise a commercial difference");
    }
    #[test]
    fn tampered_file_fails_closed() {
        let path =
            std::env::temp_dir().join(format!("spector-lab-wrong-graph-{}", uuid::Uuid::new_v4()));
        std::fs::write(&path, b"not a graph").unwrap();
        assert!(load(&path).is_err());
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    #[cfg(feature = "external-graph-tests")]
    #[ignore = "requires explicit local MAPS-03 graph"]
    fn actual_graph_and_spatial_policy_repeat() {
        use spector_simulation::{
            run_spatial, run_twin_spatial, Control, CorridorStress, RouteEvidence, SpatialPlan,
            TwinConfig,
        };
        let file = std::env::var("SPECTOR_LAB_TEST_GRAPH_FILE")
            .expect("explicit local graph file required");
        let network = load(Path::new(&file)).unwrap();
        let mut s = preset(&network).unwrap();
        // Same virtual day but small workload to validate route pipeline.
        for p in &mut s.phases {
            p.requests = 15;
        }
        for z in &mut s.zones {
            z.initial_vehicles = 20;
        }
        let plan = SpatialPlan {
            network_sha256: network.network_sha256.clone(),
            corridor: Some(CorridorStress {
                from: 0,
                to: 2,
                start_phase: 6,
                end_phase: 10,
                extra_bps: 15000,
            }),
        };
        let report = run_spatial(&s, &network, &plan, &Control::default()).unwrap();
        let repeated = run_spatial(&s, &network, &plan, &Control::default()).unwrap();
        assert_eq!(
            serde_json::to_vec(&report).unwrap(),
            serde_json::to_vec(&repeated).unwrap()
        );
        assert!(matches!(
            &report.route_evidence,
            RouteEvidence::PinnedRegional { .. }
        ));
        let twin = run_twin_spatial(
            &s,
            &TwinConfig::default(),
            &network,
            &plan,
            &Control::default(),
        )
        .unwrap();
        assert_eq!(twin.od_workload_sha256, report.workload_sha256);
        assert!(report.spector.metrics.counts.assigned > 0);
        let v = serde_json::json!({"network":network,"coarse":report,"twin":twin});
        if let Ok(path) = std::env::var("SPECTOR_LAB_TEST_EVIDENCE_FILE") {
            let out = std::fs::File::options()
                .write(true)
                .create_new(true)
                .open(path)
                .unwrap();
            serde_json::to_writer_pretty(out, &v).unwrap();
        }
    }
}
