//! MAPS-17 operator-only region registry and V2 spatial contract.
//! One immutable graph per process. No traffic, commercial state, or automatic region fallback.
use crate::{MatrixEngine, MatrixError, MatrixRequest};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use spector_road_graph::{model::Coordinate, storage, RoadGraph};
use spector_routing::{model::RouteRequest, RouteError};
use std::sync::Arc;
use std::{
    collections::BTreeSet,
    fs::File,
    io::Read,
    path::{Component, Path, PathBuf},
};

const MAX_REGISTRY_BYTES: usize = 1024 * 1024;
pub const MAX_REQUEST_BYTES: usize = 128 * 1024;
pub const V2_SCHEMA: u32 = 2;
fn token(s: &str) -> bool {
    (1..=80).contains(&s.len())
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}
fn hash(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}
pub fn read_bounded(path: &Path, limit: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)?
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= limit, "regional input exceeds budget");
    Ok(bytes)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReleasePin {
    pub schema_version: u32,
    pub region_id: String,
    pub map_release: String,
    pub graph_sha256: String,
    pub graph_profile: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GraphEntry {
    pub pin: ReleasePin,
    /// Relative to operator-owned package root; symlink escapes forbidden.
    pub graph_file: PathBuf,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Registry {
    pub schema_version: u32,
    pub entries: Vec<GraphEntry>,
}
impl Registry {
    pub fn open(path: &Path, expected_sha256: &str) -> Result<Self> {
        let bytes = read_bounded(path, MAX_REGISTRY_BYTES)?;
        ensure!(
            hash(expected_sha256) && format!("{:x}", Sha256::digest(&bytes)) == expected_sha256,
            "registry checksum mismatch"
        );
        let result: Self = serde_json::from_slice(&bytes)?;
        result.validate()?;
        Ok(result)
    }
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.schema_version == V2_SCHEMA && (1..=128).contains(&self.entries.len()),
            "unsupported registry schema or entry budget"
        );
        let mut ids = BTreeSet::new();
        for e in &self.entries {
            let p = &e.pin;
            ensure!(
                p.schema_version == V2_SCHEMA
                    && token(&p.region_id)
                    && token(&p.map_release)
                    && hash(&p.graph_sha256)
                    && matches!(
                        p.graph_profile.as_str(),
                        spector_road_graph::model::PROFILE
                            | spector_road_graph::region::INTERNATIONAL_PROFILE
                            | spector_road_graph::region::MOTORCAR_PROFILE
                    )
                    && ids.insert((&p.region_id, &p.map_release)),
                "invalid or duplicate regional release"
            );
            ensure!(
                !e.graph_file.as_os_str().is_empty()
                    && e.graph_file
                        .components()
                        .all(|c| matches!(c, Component::Normal(_))),
                "unsafe graph path"
            );
        }
        Ok(())
    }
    pub fn load(&self, root: &Path, region_id: &str, map_release: &str) -> Result<ActiveRegion> {
        self.load_scoped(root, region_id, map_release, None)
    }
    pub fn load_scoped(
        &self,
        root: &Path,
        region_id: &str,
        map_release: &str,
        bounds: Option<[f64; 4]>,
    ) -> Result<ActiveRegion> {
        self.validate()?;
        let entry = self
            .entries
            .iter()
            .find(|e| e.pin.region_id == region_id && e.pin.map_release == map_release)
            .context("REGION_RELEASE_NOT_FOUND")?;
        let root = root.canonicalize()?;
        let path = root.join(&entry.graph_file).canonicalize()?;
        ensure!(
            path.starts_with(&root) && path.is_file(),
            "graph path outside package root"
        );
        let graph = storage::load(&path)?;
        ensure!(
            graph.artifact().source.region == entry.pin.region_id
                && graph.artifact().source.map_release == entry.pin.map_release
                && graph.artifact().profile == entry.pin.graph_profile
                && graph.fingerprint() == entry.pin.graph_sha256,
            "VERSION_MISMATCH"
        );
        let graph = Arc::new(if let Some(b) = bounds {
            graph.with_snap_bounds(b)?
        } else {
            graph
        });
        let matrix = MatrixEngine::from_shared(graph.clone())?;
        Ok(ActiveRegion {
            pin: entry.pin.clone(),
            graph,
            matrix,
        })
    }
}
#[derive(Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum Operation {
    Inspect,
    Snap {
        coordinate: Coordinate,
        radius_m: f64,
        limit: usize,
    },
    Route {
        request: RouteRequest,
    },
    Matrix {
        request: MatrixRequest,
    },
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub pin: ReleasePin,
    pub operation: Operation,
}
pub struct ActiveRegion {
    pin: ReleasePin,
    graph: Arc<RoadGraph>,
    matrix: MatrixEngine<'static>,
}
fn route_status(e: &RouteError) -> &'static str {
    match e {
        RouteError::NoSnap(_) => "NO_SNAP",
        RouteError::NoRoute => "NO_ROUTE",
        RouteError::SearchBudget | RouteError::OutputBudget => "BUDGET_EXHAUSTED",
        RouteError::InvalidRequest(_) => "INVALID_REQUEST",
        _ => "DATA_UNAVAILABLE",
    }
}
fn matrix_status(e: &MatrixError) -> &'static str {
    match e {
        MatrixError::Budget => "BUDGET_EXHAUSTED",
        MatrixError::Invalid(_) => "INVALID_REQUEST",
        MatrixError::Prepare(e) | MatrixError::Row { source: e, .. } | MatrixError::Router(e) => {
            route_status(e)
        }
    }
}
impl ActiveRegion {
    pub fn matrix(&self) -> &MatrixEngine<'static> {
        &self.matrix
    }
    pub fn shared_graph(&self) -> Arc<RoadGraph> {
        self.graph.clone()
    }
    pub fn cost_model(&self) -> &'static str {
        self.matrix.router().static_cost_model()
    }
    pub fn pin(&self) -> &ReleasePin {
        &self.pin
    }
    pub fn execute(&self, request: Request) -> Result<Value> {
        let status = |status: &str| json!({"pin": self.pin, "status": status, "result": null});
        if request.pin.region_id != self.pin.region_id {
            return Ok(status("REGION_INACTIVE"));
        }
        if request.pin != self.pin {
            return Ok(status("VERSION_MISMATCH"));
        }
        let ok = |value: Value| {
            json!({"pin": self.pin, "status": "OK", "result": value,
            "traffic": "not_enabled", "cost_basis": "static_mapped_road_estimate"})
        };
        let result = match request.operation {
            Operation::Inspect => ok(json!({"graph_schema": self.graph.artifact().schema_version,
                "policy": self.graph.region().policy(), "stats": self.graph.artifact().stats,
                "capabilities": ["snap", "static_route", "static_matrix"],
                "unavailable": ["regional_search", "regional_tiles", "regional_pickup", "live_traffic", "navigation", "offline_sdk"]})),
            Operation::Snap {
                coordinate,
                radius_m,
                limit,
            } => {
                if !self.graph.contains(coordinate) {
                    return Ok(status("OUTSIDE_COVERAGE"));
                }
                if !radius_m.is_finite()
                    || radius_m <= 0.
                    || radius_m > 5000.
                    || !(1..=100).contains(&limit)
                {
                    return Ok(status("INVALID_REQUEST"));
                }
                match self.graph.snap(coordinate, radius_m, limit) {
                    Ok(v) if v.is_empty() => status("NO_SNAP"),
                    Ok(v) => ok(serde_json::to_value(v)?),
                    Err(_) => status("DATA_UNAVAILABLE"),
                }
            }
            Operation::Route { request } => {
                if !self.graph.contains(request.origin) || !self.graph.contains(request.destination)
                {
                    return Ok(status("OUTSIDE_COVERAGE"));
                }
                match self.matrix.router().route(request) {
                    Ok(r) => ok(serde_json::to_value(r)?),
                    Err(e) => status(route_status(&e)),
                }
            }
            Operation::Matrix { request } => {
                if request
                    .origins
                    .iter()
                    .chain(&request.destinations)
                    .any(|&p| !self.graph.contains(p))
                {
                    return Ok(status("OUTSIDE_COVERAGE"));
                }
                match self.matrix.matrix(request) {
                    Ok(m) => ok(serde_json::to_value(m)?),
                    Err(e) => status(matrix_status(&e)),
                }
            }
        };
        Ok(result)
    }
}
