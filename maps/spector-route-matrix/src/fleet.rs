//! Operator replay for fixed, directed stops and already matched vehicles.
//! The routing engine owns all searches. Row and cell order follow the input.
use crate::{MatrixEngine, MatrixLimits};
use serde::{Deserialize, Serialize};
use spector_road_graph::model::Provenance;
use spector_routing::{
    fleet::{
        FleetCell, FleetDriver, FleetLimits, FleetOrder, FleetStats, MAX_CELLS, MAX_DRIVERS,
        MAX_HISTORY, MAX_ORDERS, MAX_REVERSALS,
    },
    model::{DirectedPoint, JourneyPolicy, JourneyPriority, Objective, ScoreUnit},
    RouteError,
};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct FleetRequest {
    pub graph_sha256: String,
    pub orders: Vec<Order>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Order {
    pub order_id: String,
    pub pickup: DirectedPoint,
    pub dropoff: DirectedPoint,
    pub drivers: Vec<Driver>,
    #[serde(default)]
    pub objective: Objective,
    #[serde(default = "pickup_first")]
    pub priority: JourneyPriority,
    #[serde(default)]
    pub avoid_tolls: bool,
    #[serde(default)]
    pub permitted_reversals: Vec<(u32, u32)>,
}

fn pickup_first() -> JourneyPriority {
    JourneyPriority::PickupFirst
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Driver {
    pub vehicle_id: String,
    pub point: DirectedPoint,
    /// Oldest to newest, excluding the current directed edge.
    #[serde(default)]
    pub preceding_edges: Vec<u32>,
}

#[derive(Debug, Serialize)]
pub struct FleetReport {
    pub schema_version: u32,
    pub graph_sha256: String,
    pub graph_profile: String,
    pub source: Provenance,
    pub cost_model: &'static str,
    pub basis: &'static str,
    pub availability_verified: bool,
    pub telemetry_verified: bool,
    pub rows: Vec<Row>,
    pub stats: FleetStats,
}

#[derive(Debug, Serialize)]
pub struct Row {
    pub order_id: String,
    /// Coordinates are the actual projections used for these scores.
    pub pickup: DirectedPoint,
    pub dropoff: DirectedPoint,
    pub objective: Objective,
    /// This unit applies to both legs of this order only.
    pub road_cost_unit: ScoreUnit,
    pub priority: JourneyPriority,
    pub avoid_tolls: bool,
    pub cells: Vec<Cell>,
}

#[derive(Debug, Serialize)]
pub struct Cell {
    pub vehicle_id: String,
    /// Requested projection. A failed match has no achieved road origin.
    pub requested_driver: DirectedPoint,
    #[serde(flatten)]
    pub result: FleetCell,
}

fn valid_id(id: &str) -> bool {
    (1..=128).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
}

impl FleetRequest {
    fn validate(&self) -> Result<(), RouteError> {
        if !(1..=MAX_ORDERS).contains(&self.orders.len()) {
            return Err(RouteError::InvalidRequest("expected 1..128 fleet orders"));
        }
        let mut orders = HashSet::new();
        let mut vehicles = HashMap::new();
        let mut count = 0;
        for order in &self.orders {
            if order.drivers.len() > MAX_DRIVERS
                || order.drivers.len() > MAX_CELLS - count
                || order.permitted_reversals.len() > MAX_REVERSALS
                || order
                    .drivers
                    .iter()
                    .any(|d| d.preceding_edges.len() > MAX_HISTORY)
            {
                return Err(RouteError::InvalidRequest(
                    "fleet request exceeds size limits",
                ));
            }
            if !valid_id(&order.order_id) || !orders.insert(&order.order_id) {
                return Err(RouteError::InvalidRequest("invalid or duplicate order ID"));
            }
            count += order.drivers.len();
            let mut row = HashSet::new();
            for driver in &order.drivers {
                if !valid_id(&driver.vehicle_id) || !row.insert(&driver.vehicle_id) {
                    return Err(RouteError::InvalidRequest(
                        "invalid or duplicate vehicle ID",
                    ));
                }
                if vehicles
                    .insert(&driver.vehicle_id, driver)
                    .is_some_and(|first| first != driver)
                {
                    return Err(RouteError::InvalidRequest(
                        "conflicting vehicle observations",
                    ));
                }
            }
        }
        Ok(())
    }
}

impl MatrixEngine<'_> {
    /// Static road estimates only. A candidate appearing in several orders
    /// represents the same observation, without reserving or ranking a car.
    pub fn fleet_matrix(
        &self,
        request: &FleetRequest,
        limits: MatrixLimits,
    ) -> Result<FleetReport, RouteError> {
        request.validate()?;
        let drivers: Vec<Vec<_>> = request
            .orders
            .iter()
            .map(|order| {
                order
                    .drivers
                    .iter()
                    .map(|d| FleetDriver {
                        point: d.point,
                        preceding_edges: &d.preceding_edges,
                    })
                    .collect()
            })
            .collect();
        let orders: Vec<_> = request
            .orders
            .iter()
            .zip(&drivers)
            .map(|(o, drivers)| FleetOrder {
                pickup: o.pickup,
                dropoff: o.dropoff,
                drivers,
                policy: JourneyPolicy {
                    priority: o.priority,
                    objective: o.objective,
                    avoid_tolls: o.avoid_tolls,
                    permitted_reversals: &o.permitted_reversals,
                },
            })
            .collect();
        let matrix = self.router.fleet_matrix(
            &request.graph_sha256,
            &orders,
            FleetLimits {
                per_search: limits.per_origin,
                max_total_expanded: limits.max_total_expanded,
                max_total_examined: limits.max_total_examined,
            },
            None,
        )?;
        if matrix.rows.len() != orders.len() {
            return Err(RouteError::Invariant("fleet row count mismatch"));
        }
        let mut rows = Vec::with_capacity(orders.len());
        for (order, row) in request.orders.iter().zip(matrix.rows) {
            if row.cells.len() != order.drivers.len() {
                return Err(RouteError::Invariant("fleet cell count mismatch"));
            }
            rows.push(Row {
                order_id: order.order_id.clone(),
                pickup: DirectedPoint {
                    coordinate: row.pickup,
                    ..order.pickup
                },
                dropoff: DirectedPoint {
                    coordinate: row.dropoff,
                    ..order.dropoff
                },
                objective: order.objective,
                road_cost_unit: match order.objective {
                    Objective::Fastest => ScoreUnit::Milliseconds,
                    Objective::Shortest => ScoreUnit::Millimetres,
                },
                priority: order.priority,
                avoid_tolls: order.avoid_tolls,
                cells: order
                    .drivers
                    .iter()
                    .zip(row.cells)
                    .map(|(d, result)| Cell {
                        vehicle_id: d.vehicle_id.clone(),
                        requested_driver: d.point,
                        result,
                    })
                    .collect(),
            });
        }
        Ok(FleetReport {
            schema_version: 1,
            graph_sha256: self.router.graph_sha256().to_owned(),
            graph_profile: self.graph_profile.clone(),
            source: self.source.clone(),
            cost_model: self.router.static_cost_model(),
            basis: crate::spatial::BASIS,
            availability_verified: false,
            telemetry_verified: false,
            rows,
            stats: matrix.stats,
        })
    }
}
