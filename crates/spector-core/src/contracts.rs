//! Versioned, transport-neutral integration contracts for Maps, Mobility Core
//! and Mobility Hub. No map algorithm, runtime clock, storage or HTTP dependency.
//! These are compatibility/evidence types, not proof of authorization or accuracy.
use crate::{RuntimeMode, API_VERSION};
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const SCHEMA_VERSION: u32 = 1;
pub const CAPABILITY: &str = "unified_contracts_rest_v1";
pub const BUSINESS_TIME_ZONE: &str = "Asia/Riyadh";
const MAX_UTC_MS: i64 = 253_402_300_799_999; // year 9999, JSON/JS safe integer

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum ContractError {
    #[error("unsupported contract schema")]
    UnsupportedSchema,
    #[error("invalid lower-case SHA-256 fingerprint")]
    InvalidFingerprint,
    #[error("graph release mismatch")]
    GraphMismatch,
    #[error("invalid policy identity or version")]
    InvalidPolicy,
    #[error("decision policy or schema mismatch")]
    PolicyMismatch,
    #[error("invalid UTC timestamp or traffic evidence")]
    InvalidTime,
    #[error("invalid experiment metadata")]
    InvalidExperiment,
    #[error("comparison inputs differ")]
    Incomparable,
}

/// Hash identity, not a verifier of possession or authenticity of an artifact.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String")]
pub struct Sha256Hex(String);

impl TryFrom<String> for Sha256Hex {
    type Error = ContractError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        if value.len() == 64
            && value
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            Ok(Self(value))
        } else {
            Err(ContractError::InvalidFingerprint)
        }
    }
}

impl Sha256Hex {
    pub fn parse(value: &str) -> Result<Self, ContractError> {
        // Check length before copying arbitrary text.
        if value.len() != 64 {
            return Err(ContractError::InvalidFingerprint);
        }
        Self::try_from(value.to_owned())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

pub fn require_schema(version: u32) -> Result<(), ContractError> {
    if version == SCHEMA_VERSION {
        Ok(())
    } else {
        Err(ContractError::UnsupportedSchema)
    }
}

pub fn valid_utc_ms(value: i64) -> bool {
    (1..=MAX_UTC_MS).contains(&value)
}

/// Policy ID is independent of contract schema (several policies can be
/// compared using the same inputs and units). A name/version isn't a code hash.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PolicyIdentity {
    pub id: String,
    pub schema_version: u32,
}

impl PolicyIdentity {
    pub fn validate(&self) -> Result<(), ContractError> {
        if !(1..=96).contains(&self.id.len())
            || !self.id.as_bytes()[0].is_ascii_lowercase()
            || !self
                .id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
            || self.schema_version == 0
        {
            return Err(ContractError::InvalidPolicy);
        }
        Ok(())
    }

    pub fn require(&self, id: &str, schema: u32) -> Result<(), ContractError> {
        self.validate()?;
        if self.id != id || self.schema_version != schema {
            Err(ContractError::PolicyMismatch)
        } else {
            Ok(())
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrafficValidity {
    Missing,
    Fresh,
    Expired,
    NotYetValid,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrafficWindow {
    pub graph_sha256: Sha256Hex,
    pub as_of_ms: i64,
    /// Exclusive end: at exactly expires_at_ms the generation is expired.
    pub expires_at_ms: i64,
}

/// Maps produces the native ETA types. Core projects their identity and
/// timestamps here before trusting costs; no second route/ETA wire payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RouteEvaluation {
    pub schema_version: u32,
    pub policy: PolicyIdentity,
    pub graph_sha256: Sha256Hex,
    pub evaluated_at_ms: i64,
    pub traffic_status: TrafficValidity,
    pub traffic_window: Option<TrafficWindow>,
}

impl RouteEvaluation {
    pub fn require(
        &self,
        graph: &Sha256Hex,
        policy: &str,
        policy_schema: u32,
    ) -> Result<(), ContractError> {
        require_schema(self.schema_version)?;
        self.policy.require(policy, policy_schema)?;
        if &self.graph_sha256 != graph {
            return Err(ContractError::GraphMismatch);
        }
        if !valid_utc_ms(self.evaluated_at_ms) {
            return Err(ContractError::InvalidTime);
        }
        let expected = match &self.traffic_window {
            None => TrafficValidity::Missing,
            Some(window) => {
                if window.graph_sha256 != self.graph_sha256 {
                    return Err(ContractError::GraphMismatch);
                }
                if !valid_utc_ms(window.as_of_ms)
                    || !valid_utc_ms(window.expires_at_ms)
                    || window.as_of_ms >= window.expires_at_ms
                {
                    return Err(ContractError::InvalidTime);
                }
                if self.evaluated_at_ms < window.as_of_ms {
                    TrafficValidity::NotYetValid
                } else if self.evaluated_at_ms >= window.expires_at_ms {
                    TrafficValidity::Expired
                } else {
                    TrafficValidity::Fresh
                }
            }
        };
        if self.traffic_status == expected {
            Ok(())
        } else {
            Err(ContractError::InvalidTime)
        }
    }
}

/// Data labels for the Hub's virtual-time workload. Replay is a declaration by
/// a trusted caller, not consent, anonymization or proof of data access rights.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkloadSource {
    Synthetic,
    OperatorReplay,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExperimentRouteBasis {
    AssumedMatrix,
    PinnedGraph,
}

/// Identity of the inputs shared by all experimental strategies. Scenario hash
/// includes assumptions (clock, fleet, tariff, zone and cost model); workload
/// hash identifies the realized arrivals. Policy identity belongs to the result,
/// not this input, so baseline and challenger may differ.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExperimentInput {
    pub schema_version: u32,
    pub runtime_mode: RuntimeMode,
    pub source: WorkloadSource,
    pub scenario_sha256: Sha256Hex,
    pub workload_sha256: Sha256Hex,
    pub route_basis: ExperimentRouteBasis,
    pub graph_sha256: Option<Sha256Hex>,
}

impl ExperimentInput {
    pub fn validate(&self) -> Result<(), ContractError> {
        require_schema(self.schema_version)?;
        if self.runtime_mode != RuntimeMode::Sandbox
            || (self.route_basis == ExperimentRouteBasis::PinnedGraph)
                != self.graph_sha256.is_some()
        {
            return Err(ContractError::InvalidExperiment);
        }
        Ok(())
    }

    pub fn require_comparable(&self, other: &Self) -> Result<(), ContractError> {
        self.validate()?;
        other.validate()?;
        if self == other {
            Ok(())
        } else {
            Err(ContractError::Incomparable)
        }
    }
}

/// Read-only, operator-scoped discovery metadata. Presence of a graph is not
/// proof that a map pack, data quality, traffic, or dispatch is ready.
#[derive(Debug, Clone, Serialize)]
pub struct ContractManifest {
    pub schema_version: u32,
    pub api_version: &'static str,
    pub runtime_mode: RuntimeMode,
    pub graph_sha256: Option<Sha256Hex>,
    pub business_time_zone: &'static str,
    pub timestamp_unit: &'static str,
    pub coordinate_order: [&'static str; 2],
    pub distance_unit: &'static str,
    pub duration_unit: &'static str,
    pub money_unit: &'static str,
    pub currency: &'static str,
    pub contract_ids: [&'static str; 3],
}

impl ContractManifest {
    pub fn new(runtime_mode: RuntimeMode, graph_sha256: Option<Sha256Hex>) -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            api_version: API_VERSION,
            runtime_mode,
            graph_sha256,
            business_time_zone: BUSINESS_TIME_ZONE,
            timestamp_unit: "unix_utc_ms",
            coordinate_order: ["lon", "lat"],
            distance_unit: "meter",
            duration_unit: "second",
            money_unit: "halala",
            currency: "SAR",
            contract_ids: [
                "route_evaluation_v1",
                "experiment_input_v1",
                "contract_manifest_v1",
            ],
        }
    }
}
