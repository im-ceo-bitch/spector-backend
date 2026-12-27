//! Block 05: bounded rectangular, directed route matrices on one immutable graph.
//! Reuses the routing crate's prepared edge-state Dijkstra search; no external API.
pub mod fleet;
pub mod region;
pub mod spatial;
use serde::{Deserialize, Serialize};
use spector_road_graph::{
    model::{Coordinate, Provenance},
    RoadGraph,
};
use spector_routing::{
    model::{RouteOptions, SearchLimits},
    RouteError, Router, TargetRow,
};
pub use spector_routing::{TargetCell, TargetMetrics};
use std::collections::HashMap;
use thiserror::Error;

pub const MATRIX_SCHEMA: u32 = 1;
pub const MAX_AXIS: usize = 128;
pub const MAX_CELLS: usize = 8192;

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MatrixRequest {
    pub origins: Vec<Coordinate>,
    pub destinations: Vec<Coordinate>,
    #[serde(default)]
    pub options: RouteOptions,
}

/// Operator-owned limits, deliberately not accepted from input JSON.
#[derive(Debug, Clone, Copy)]
pub struct MatrixLimits {
    pub per_origin: SearchLimits,
    pub max_total_expanded: usize,
    pub max_total_examined: usize,
}
impl Default for MatrixLimits {
    fn default() -> Self {
        Self {
            per_origin: SearchLimits::default(),
            max_total_expanded: 1_000_000,
            max_total_examined: 8_000_000,
        }
    }
}
#[derive(Debug, Error)]
pub enum MatrixError {
    #[error("invalid matrix request or limits: {0}")]
    Invalid(&'static str),
    #[error("matrix global work budget exhausted; no matrix returned")]
    Budget,
    #[error("prepare matrix targets: {0}")]
    Prepare(#[source] RouteError),
    #[error("matrix row at original origin index {origin_index}: {source}")]
    Row {
        origin_index: usize,
        #[source]
        source: RouteError,
    },
    #[error("construct matrix router: {0}")]
    Router(#[source] RouteError),
}
#[derive(Debug, Default, Clone, Serialize)]
pub struct MatrixStats {
    pub unique_origins: usize,
    pub unique_destinations: usize,
    pub searches: usize,
    pub expanded_states: usize,
    pub examined_transitions: usize,
    pub reachable_cells: usize,
    pub unreachable_cells: usize,
    pub no_origin_snap_cells: usize,
    pub no_destination_snap_cells: usize,
}

#[derive(Debug, Serialize)]
pub struct Matrix {
    pub schema_version: u32,
    pub cost_model: &'static str,
    pub graph_sha256: String,
    pub graph_profile: String,
    pub source: Provenance,
    pub options: RouteOptions,
    pub origins: Vec<Coordinate>,
    pub destinations: Vec<Coordinate>,
    /// Row i -> column j means origins[i] -> destinations[j], not its reverse.
    pub rows: Vec<Vec<TargetCell>>,
    pub stats: MatrixStats,
    /// Mapping into unique_rows, which counts actual work rather than duplicate rows.
    pub origin_row_indices: Vec<usize>,
    pub unique_rows: Vec<RowStats>,
}
#[derive(Debug, Serialize)]
pub struct RowStats {
    pub first_origin_index: usize,
    pub searched: bool,
    pub search: spector_routing::model::SearchStats,
}
#[derive(Clone)]
pub struct MatrixEngine<'g> {
    source: Provenance,
    graph_profile: String,
    router: Router<'g>,
}
impl MatrixEngine<'static> {
    pub fn from_shared(graph: std::sync::Arc<RoadGraph>) -> Result<Self, MatrixError> {
        Ok(Self {
            source: graph.artifact().source.clone(),
            graph_profile: graph.artifact().profile.clone(),
            router: Router::from_shared(graph).map_err(MatrixError::Router)?,
        })
    }
}
impl<'g> MatrixEngine<'g> {
    pub fn router(&self) -> &Router<'g> {
        &self.router
    }
    pub fn new(graph: &'g RoadGraph) -> Result<Self, MatrixError> {
        Ok(Self {
            source: graph.artifact().source.clone(),
            graph_profile: graph.artifact().profile.clone(),
            router: Router::new(graph).map_err(MatrixError::Router)?,
        })
    }
    pub fn matrix(&self, request: MatrixRequest) -> Result<Matrix, MatrixError> {
        self.matrix_with_limits(request, MatrixLimits::default())
    }
    pub fn matrix_with_limits(
        &self,
        request: MatrixRequest,
        limits: MatrixLimits,
    ) -> Result<Matrix, MatrixError> {
        self.compute(request, limits, false)
    }
    fn spatial_matrix(&self, request: MatrixRequest) -> Result<Matrix, MatrixError> {
        self.compute(request, MatrixLimits::default(), true)
    }
    fn compute(
        &self,
        request: MatrixRequest,
        limits: MatrixLimits,
        prune_disconnected: bool,
    ) -> Result<Matrix, MatrixError> {
        validate(&self.router, &request, limits)?;
        let (origins, origin_row_indices, first_origins) = unique(&request.origins);
        let (destinations, destination_indices, _) = unique(&request.destinations);
        let prepared = self
            .router
            .prepare_targets(&destinations, request.options)
            .map_err(MatrixError::Prepare)?;
        let mut stats = MatrixStats {
            unique_origins: origins.len(),
            unique_destinations: destinations.len(),
            ..MatrixStats::default()
        };
        let mut unique_rows = Vec::with_capacity(origins.len());
        let mut distinct_rows: Vec<TargetRow> = Vec::with_capacity(origins.len());
        // Sequential unique rows bound peak search memory to one traversal.
        // Shared global ceilings are enforced before every row and during its search.
        for (i, &origin) in origins.iter().enumerate() {
            let remaining_expanded = limits.max_total_expanded - stats.expanded_states;
            let remaining_examined = limits.max_total_examined - stats.examined_transitions;
            if remaining_expanded == 0 || remaining_examined == 0 {
                return Err(MatrixError::Budget);
            }
            let limit = SearchLimits {
                max_expanded: limits.per_origin.max_expanded.min(remaining_expanded),
                max_examined: limits.per_origin.max_examined.min(remaining_examined),
                ..limits.per_origin
            };
            let row = if prune_disconnected {
                prepared.search_pruning_disconnected(origin, limit)
            } else {
                prepared.search(origin, limit)
            }
            .map_err(|source| MatrixError::Row {
                origin_index: first_origins[i],
                source,
            })?;
            stats.searches += usize::from(row.searched);
            stats.expanded_states += row.search.expanded_states;
            stats.examined_transitions += row.search.examined_transitions;
            unique_rows.push(RowStats {
                first_origin_index: first_origins[i],
                searched: row.searched,
                search: row.search,
            });
            distinct_rows.push(row);
        }
        let mut rows = Vec::with_capacity(request.origins.len());
        for &i in &origin_row_indices {
            let mut row = Vec::with_capacity(request.destinations.len());
            for &j in &destination_indices {
                let cell = distinct_rows[i].cells[j].clone();
                match &cell {
                    TargetCell::Reachable { .. } => stats.reachable_cells += 1,
                    TargetCell::Unreachable => stats.unreachable_cells += 1,
                    TargetCell::NoOriginSnap => stats.no_origin_snap_cells += 1,
                    TargetCell::NoDestinationSnap => stats.no_destination_snap_cells += 1,
                }
                row.push(cell);
            }
            rows.push(row);
        }
        Ok(Matrix {
            schema_version: MATRIX_SCHEMA,
            cost_model: self.router.static_cost_model(),
            graph_sha256: self.router.graph_sha256().into(),
            graph_profile: self.graph_profile.clone(),
            source: self.source.clone(),
            options: request.options,
            origins: request.origins,
            destinations: request.destinations,
            rows,
            stats,
            origin_row_indices,
            unique_rows,
        })
    }
}
fn validate(
    router: &Router<'_>,
    request: &MatrixRequest,
    limits: MatrixLimits,
) -> Result<(), MatrixError> {
    let (m, n) = (request.origins.len(), request.destinations.len());
    if !(1..=MAX_AXIS).contains(&m) || !(1..=MAX_AXIS).contains(&n) || m * n > MAX_CELLS {
        return Err(MatrixError::Invalid(
            "1..128 points per axis and at most 8192 cells",
        ));
    }
    if request
        .origins
        .iter()
        .chain(&request.destinations)
        .any(|p| !router.contains(*p))
    {
        return Err(MatrixError::Invalid("point outside pinned region coverage"));
    }
    let s = limits.per_origin;
    if !(1..=1_000_000).contains(&s.max_expanded)
        || !(1..=10_000_000).contains(&s.max_examined)
        || !(1..=100_000).contains(&s.max_segments)
        || !(1..=4_000_000).contains(&limits.max_total_expanded)
        || !(1..=32_000_000).contains(&limits.max_total_examined)
    {
        return Err(MatrixError::Invalid("operator work limit out of range"));
    }
    Ok(())
}

/// Preserve first occurrence order. Do not round or merge neighboring points.
fn unique(points: &[Coordinate]) -> (Vec<Coordinate>, Vec<usize>, Vec<usize>) {
    let mut map = HashMap::new();
    let mut unique = Vec::new();
    let mut indexes = Vec::with_capacity(points.len());
    let mut first = Vec::new();
    for (i, &p) in points.iter().enumerate() {
        let index = *map
            .entry((p.lon.to_bits(), p.lat.to_bits()))
            .or_insert_with(|| {
                let index = unique.len();
                unique.push(p);
                first.push(i);
                index
            });
        indexes.push(index);
    }
    (unique, indexes, first)
}
