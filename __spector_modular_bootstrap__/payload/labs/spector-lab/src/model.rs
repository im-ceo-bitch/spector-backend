use crate::scenarios::{self, GenerationManifest, GenerationRef};
use serde::{Deserialize, Serialize};
use spector_simulation::{
    BenchmarkPlan, CommercialPlan, RouteInput, Scenario, SpatialPlan, TwinConfig,
    MAX_SCENARIO_BYTES,
};
use sqlx::types::Json;
use uuid::Uuid;

pub const MAX_PENDING: i64 = 8;
pub const MAX_RETAINED: i64 = 128;
pub const MAX_BODY: usize = MAX_SCENARIO_BYTES + 8192;
pub const BUILD_ID: &str = match option_env!("SPECTOR_LAB_BUILD_ID") {
    Some(id) => id,
    None => "unversioned-local-build",
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Submit {
    pub run_id: Uuid,
    pub scenario: Scenario,
    #[serde(default)]
    pub generation: Option<GenerationRef>,
    #[serde(default)]
    pub twin: Option<TwinConfig>,
    #[serde(default)]
    pub spatial: Option<SpatialPlan>,
    #[serde(default)]
    pub benchmark: Option<BenchmarkPlan>,
    #[serde(default)]
    pub commercial: Option<CommercialPlan>,
}

impl Submit {
    pub fn validate(&self) -> Result<String, &'static str> {
        if self.run_id.is_nil() {
            return Err("run_id must be a non-nil UUID");
        }
        // Validate before calling aggregate helpers (untrusted input can overflow).
        if let Some(twin) = &self.twin {
            twin.validate()
                .map_err(|_| "invalid hybrid twin configuration")?;
        }
        self.scenario
            .validate()
            .map_err(|_| "scenario violates simulation constraints")?;
        match (&self.scenario.routes, &self.spatial) {
            (RouteInput::Assumed { .. }, None) => {}
            (RouteInput::PinnedGraph, Some(plan)) => {
                if self.generation.is_some() {
                    return Err("spatial input cannot carry assumed generator attestation");
                }
                plan.validate(&self.scenario)
                    .map_err(|_| "invalid pinned spatial plan")?;
            }
            _ => return Err("route mode and spatial plan must agree"),
        }
        if serde_json::to_vec(&self.scenario)
            .map_err(|_| "scenario encoding failed")?
            .len()
            > MAX_SCENARIO_BYTES
        {
            return Err("scenario exceeds 128 KiB");
        }
        if let Some(b) = &self.benchmark {
            b.total_requests(&self.scenario)
                .map_err(|_| "invalid or oversized paired benchmark")?;
            spector_simulation::parity_cases()
                .map_err(|_| "Core-05 benchmark parity unavailable")?;
        }
        if let Some(c) = &self.commercial {
            c.validate().map_err(|_| "invalid commercial assumptions")?;
        }
        self.scenario
            .fingerprint()
            .map_err(|_| "scenario fingerprint failed")
    }
    pub fn total_requests(&self) -> Result<u64, &'static str> {
        match &self.benchmark {
            Some(b) => b
                .total_requests(&self.scenario)
                .map_err(|_| "invalid benchmark workload"),
            None => Ok(self.scenario.total_requests()),
        }
    }

    pub fn verified_generation(
        &self,
        fingerprint: &str,
    ) -> Result<Option<GenerationManifest>, &'static str> {
        self.generation
            .as_ref()
            .map(|r| scenarios::attest(r, fingerprint))
            .transpose()
    }
}

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct Run {
    pub run_id: Uuid,
    pub scenario_name: String,
    pub scenario_sha256: String,
    pub seed: i64,
    pub fleet_size: i32,
    pub total_requests: i64,
    pub processed_requests: i64,
    pub status: String,
    pub cancellation_requested: bool,
    pub created_at_ms: i64,
    pub started_at_ms: Option<i64>,
    pub finished_at_ms: Option<i64>,
    pub submitted_build: String,
    pub execution_build: Option<String>,
    pub error_code: Option<String>,
    pub generation: Option<Json<GenerationManifest>>,
    pub twin: Option<Json<TwinConfig>>,
    pub spatial: Option<Json<SpatialPlan>>,
    pub benchmark: Option<Json<BenchmarkPlan>>,
    pub commercial: Option<Json<CommercialPlan>>,
}

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct Detail {
    #[sqlx(flatten)]
    #[serde(flatten)]
    pub run: Run,
    pub scenario: Json<Scenario>,
    pub report: Option<Json<serde_json::Value>>,
}

#[derive(sqlx::FromRow)]
pub struct Claimed {
    pub submitted_build: String,
    pub run_id: Uuid,
    pub attempt: Uuid,
    pub scenario: Json<Scenario>,
    pub scenario_sha256: String,
    pub total_requests: i64,
    pub generation: Option<Json<GenerationManifest>>,
    pub twin: Option<Json<TwinConfig>>,
    pub spatial: Option<Json<SpatialPlan>>,
    pub benchmark: Option<Json<BenchmarkPlan>>,
    pub commercial: Option<Json<CommercialPlan>>,
}

pub const RUN_FIELDS: &str = "run_id,scenario_name,scenario_sha256,seed,fleet_size,total_requests,processed_requests,status,cancellation_requested,created_at_ms,started_at_ms,finished_at_ms,submitted_build,execution_build,error_code,generation,twin,spatial,benchmark,commercial";

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Submit {
        Submit {
            run_id: Uuid::new_v4(),
            generation: None,
            twin: None,
            spatial: None,
            benchmark: None,
            commercial: None,
            scenario: serde_json::from_str(include_str!(
                "../../../labs/examples/simulation/riyadh-airport.json"
            ))
            .unwrap(),
        }
    }
    #[test]
    fn validation_before_arithmetic() {
        let mut s = sample();
        assert!(s.validate().is_ok());
        s.scenario.zones[0].initial_vehicles = u32::MAX;
        assert!(s.validate().is_err());
    }
    #[test]
    fn no_pinned_graph_or_nil() {
        let mut s = sample();
        s.run_id = Uuid::nil();
        assert!(s.validate().is_err());
        s.run_id = Uuid::new_v4();
        s.scenario.routes = RouteInput::PinnedGraph;
        assert!(s.validate().is_err());
        s.spatial = Some(SpatialPlan {
            network_sha256: "a".repeat(64),
            corridor: None,
        });
        assert!(s.validate().is_ok()); // admission separately verifies operator network
        s.spatial.as_mut().unwrap().network_sha256 = "invalid".into();
        assert!(s.validate().is_err());
    }
}
