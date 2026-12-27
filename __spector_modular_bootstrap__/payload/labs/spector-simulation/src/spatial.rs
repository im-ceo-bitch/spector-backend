//! LAB-04: bounded, graph-pinned two-anchor zonal network, with an explicitly
//! modeled directed corridor delay. This module never loads a caller's path.
use crate::{
    engine,
    model::{hex, RoadRows},
    twin, *,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use spector_road_graph::{
    model::{Coordinate, Provenance},
    RoadGraph,
};
use spector_route_matrix::{MatrixEngine, MatrixLimits, MatrixRequest, TargetCell};
use std::collections::BTreeSet;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Anchor {
    pub zone_id: String,
    pub pickup_osm_node: i64,
    pub dropoff_osm_node: i64,
    /// WGS84 [longitude, latitude] in 1e-7 degrees.
    pub pickup_e7: [i32; 2],
    pub dropoff_e7: [i32; 2],
}
impl Anchor {
    pub fn pickup(&self) -> Coordinate {
        coordinate(self.pickup_e7)
    }
    pub fn dropoff(&self) -> Coordinate {
        coordinate(self.dropoff_e7)
    }
}
fn coordinate(v: [i32; 2]) -> Coordinate {
    Coordinate {
        lon: f64::from(v[0]) / 1e7,
        lat: f64::from(v[1]) / 1e7,
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
pub enum SpatialCell {
    Reachable {
        leg: Leg,
        origin_snap_cm: u32,
        destination_snap_cm: u32,
        segments: u32,
        segments_without_posted_speed: u32,
    },
    NoOriginSnap,
    NoDestinationSnap,
    Unreachable,
    InvalidMetrics,
}
impl SpatialCell {
    pub fn leg(&self) -> Option<Leg> {
        match self {
            Self::Reachable { leg, .. } => Some(*leg),
            _ => None,
        }
    }
}
fn convert_cell(cell: &TargetCell) -> SpatialCell {
    match cell {
        TargetCell::Reachable { metrics: m } => {
            let valid = m.distance_m.is_finite()
                && m.baseline_duration_s.is_finite()
                && m.distance_m > 0.
                && m.baseline_duration_s > 0.
                && m.distance_m <= spector_pricing::MAX_METERS as f64
                && m.baseline_duration_s <= spector_pricing::MAX_SECONDS as f64
                && [m.origin_snap.distance_m, m.destination_snap.distance_m]
                    .iter()
                    .all(|v| v.is_finite() && *v >= 0. && *v <= 80.000001)
                && m.segment_count > 0
                && m.segment_count <= 100_000
                && m.segments_without_posted_speed <= m.segment_count;
            if !valid {
                return SpatialCell::InvalidMetrics;
            }
            SpatialCell::Reachable {
                leg: Leg {
                    meters: m.distance_m.ceil() as u32,
                    seconds: m.baseline_duration_s.ceil() as u32,
                },
                origin_snap_cm: (m.origin_snap.distance_m * 100.).ceil() as u32,
                destination_snap_cm: (m.destination_snap.distance_m * 100.).ceil() as u32,
                segments: m.segment_count as u32,
                segments_without_posted_speed: m.segments_without_posted_speed as u32,
            }
        }
        TargetCell::NoOriginSnap => SpatialCell::NoOriginSnap,
        TargetCell::NoDestinationSnap => SpatialCell::NoDestinationSnap,
        TargetCell::Unreachable => SpatialCell::Unreachable,
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpatialData {
    pub schema_version: u32,
    pub graph_sha256: String,
    pub graph_profile: String,
    pub source: Provenance,
    pub cost_model: String,
    pub avoid_tolls: bool,
    pub anchors: Vec<Anchor>,
    /// dropoff/idle anchor in row zone -> pickup anchor in column zone.
    pub pickup: Vec<Vec<SpatialCell>>,
    /// pickup anchor in row zone -> dropoff anchor in column zone.
    pub passenger: Vec<Vec<SpatialCell>>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpatialNetwork {
    pub network_sha256: String,
    pub data: SpatialData,
}
fn hash<T: Serialize>(value: &T) -> Result<String, SimulationError> {
    Ok(hex(Sha256::digest(
        serde_json::to_vec(value).map_err(|_| SimulationError::Internal)?,
    )))
}
/// Prepare once for a trusted local graph and bounded anchors. Maps MatrixEngine
/// retains turn restrictions and snap evidence. No synthetic replacement cells.
pub fn build_spatial_network(
    graph: &RoadGraph,
    anchors: Vec<Anchor>,
    avoid_tolls: bool,
) -> Result<SpatialNetwork, SimulationError> {
    if !(2..=MAX_ZONES).contains(&anchors.len()) {
        return Err(SimulationError::Invalid("spatial anchor count"));
    }
    let mut ids = BTreeSet::new();
    let mut nodes = BTreeSet::new();
    for a in &anchors {
        if a.zone_id.is_empty()
            || a.zone_id.len() > 40
            || !ids.insert(&a.zone_id)
            || !a
                .zone_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
        {
            return Err(SimulationError::Invalid("spatial zone identity"));
        }
        for (node, p) in [
            (a.pickup_osm_node, a.pickup()),
            (a.dropoff_osm_node, a.dropoff()),
        ] {
            let actual = graph
                .node_index(node)
                .and_then(|i| graph.artifact().nodes.get(i as usize))
                .ok_or(SimulationError::Invalid("anchor missing from pinned graph"))?;
            if !nodes.insert(node)
                || p.validate().is_err()
                || !p.in_saudi_envelope()
                || actual.coordinate.distance_m(p) > 0.05
            {
                return Err(SimulationError::Invalid("spatial anchor mismatch"));
            }
        }
    }
    let pickup_points: Vec<_> = anchors.iter().map(Anchor::pickup).collect();
    let dropoff_points: Vec<_> = anchors.iter().map(Anchor::dropoff).collect();
    let engine = MatrixEngine::new(graph).map_err(|_| SimulationError::Matrix)?;
    let matrix = |origins, destinations| {
        let mut request = MatrixRequest {
            origins,
            destinations,
            options: Default::default(),
        };
        request.options.avoid_tolls = avoid_tolls;
        request.options.snap_radius_m = 80.;
        let mut limits = MatrixLimits::default();
        // Bounded startup only; failure does not turn into missing-route cells.
        limits.per_origin.max_expanded = 750_000;
        limits.per_origin.max_examined = 6_000_000;
        limits.max_total_expanded = 4_000_000;
        limits.max_total_examined = 32_000_000;
        engine
            .matrix_with_limits(request, limits)
            .map_err(|_| SimulationError::Matrix)
    };
    let p = matrix(dropoff_points.clone(), pickup_points.clone())?;
    let r = matrix(pickup_points, dropoff_points)?;
    if p.graph_sha256 != r.graph_sha256 || p.source != r.source || p.cost_model != r.cost_model {
        return Err(SimulationError::Internal);
    }
    let data = SpatialData {
        schema_version: 1,
        graph_sha256: p.graph_sha256,
        graph_profile: p.graph_profile,
        source: p.source,
        cost_model: p.cost_model.into(),
        avoid_tolls,
        anchors,
        pickup: p
            .rows
            .iter()
            .map(|row| row.iter().map(convert_cell).collect())
            .collect(),
        passenger: r
            .rows
            .iter()
            .map(|row| row.iter().map(convert_cell).collect())
            .collect(),
    };
    // Every idle anchor must have a modeled, non-zero local pickup and return
    // route. Other missing directed cells remain explicit and unservable.
    for i in 0..data.anchors.len() {
        if data.pickup[i][i].leg().is_none() || data.passenger[i][i].leg().is_none() {
            return Err(SimulationError::Invalid(
                "local graph anchor pair is not routable",
            ));
        }
    }
    Ok(SpatialNetwork {
        network_sha256: hash(&data)?,
        data,
    })
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CorridorStress {
    pub from: usize,
    pub to: usize,
    /// Zero-based phase range [start_phase, end_phase), directed only.
    pub start_phase: usize,
    pub end_phase: usize,
    pub extra_bps: u32,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpatialPlan {
    pub network_sha256: String,
    pub corridor: Option<CorridorStress>,
}
impl SpatialPlan {
    pub fn fingerprint(&self) -> Result<String, SimulationError> {
        hash(self)
    }
    pub fn validate(&self, s: &Scenario) -> Result<(), SimulationError> {
        if self.network_sha256.len() != 64
            || !self
                .network_sha256
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(SimulationError::Invalid("spatial network hash"));
        }
        if let Some(c) = self.corridor {
            if c.from == c.to
                || c.from >= s.zones.len()
                || c.to >= s.zones.len()
                || c.start_phase >= c.end_phase
                || c.end_phase > s.phases.len()
                || !(10_000..=20_000).contains(&c.extra_bps)
            {
                return Err(SimulationError::Invalid("directed corridor bounds"));
            }
        }
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpatialPhase {
    pub phase: usize,
    pub traffic_bps: u32,
    pub effective_corridor_bps: Option<u32>,
    pub pickup_seconds: Vec<Vec<Option<u32>>>,
    pub passenger_seconds: Vec<Vec<Option<u32>>>,
    pub eligible_pickup_cells: u32,
}
impl SpatialNetwork {
    pub fn verify_scenario(&self, s: &Scenario, plan: &SpatialPlan) -> Result<(), SimulationError> {
        s.validate()?;
        plan.validate(s)?;
        let d = &self.data;
        let n = d.anchors.len();
        if self.network_sha256 != hash(d)?
            || self.network_sha256 != plan.network_sha256
            || d.schema_version != 1
            || !matches!(&s.routes, RouteInput::PinnedGraph)
            || s.tariff.graph_sha256 != d.graph_sha256
            || s.tariff.avoid_tolls != d.avoid_tolls
            || s.zones.len() != n
            || d.pickup.len() != n
            || d.passenger.len() != n
            || d.pickup
                .iter()
                .chain(&d.passenger)
                .any(|row| row.len() != n)
        {
            return Err(SimulationError::Invalid(
                "scenario differs from pinned spatial network",
            ));
        }
        for (i, (z, a)) in s.zones.iter().zip(&d.anchors).enumerate() {
            if z.id != a.zone_id
                || z.center.distance_m(a.pickup()) > 0.05
                || Some(z.local_pickup) != d.pickup[i][i].leg()
                || Some(z.local_ride) != d.passenger[i][i].leg()
            {
                return Err(SimulationError::Invalid(
                    "scenario zone differs from graph anchor",
                ));
            }
        }
        // Reject impossible traffic durations at admission (same exact scaling
        // used by dispatch). No clamping or fallback during execution.
        let roads = self.resolved(plan);
        for (phase, p) in s.phases.iter().enumerate() {
            for from in 0..n {
                for to in 0..n {
                    let bps = roads.factor(p.traffic_bps, phase, from, to);
                    for l in [roads.pickup[from][to], roads.passenger[from][to]]
                        .into_iter()
                        .flatten()
                    {
                        if l.scaled(bps).is_none() {
                            return Err(SimulationError::Invalid(
                                "spatial traffic duration exceeds limits",
                            ));
                        }
                    }
                }
            }
        }
        Ok(())
    }
    /// Convert only after validating all anchor IDs. Demand, seed, fleet and
    /// tariff amounts remain synthetic; graph/route inputs change explicitly.
    pub fn pin_scenario(&self, s: &mut Scenario) -> Result<(), SimulationError> {
        if s.zones.len() != self.data.anchors.len()
            || s.zones
                .iter()
                .zip(&self.data.anchors)
                .any(|(z, a)| z.id != a.zone_id)
        {
            return Err(SimulationError::Invalid(
                "only the pinned Riyadh zone layout is supported",
            ));
        }
        for (i, (z, a)) in s.zones.iter_mut().zip(&self.data.anchors).enumerate() {
            z.center = a.pickup();
            z.local_pickup = self.data.pickup[i][i]
                .leg()
                .ok_or(SimulationError::Internal)?;
            z.local_ride = self.data.passenger[i][i]
                .leg()
                .ok_or(SimulationError::Internal)?;
        }
        s.routes = RouteInput::PinnedGraph;
        s.tariff.graph_sha256 = self.data.graph_sha256.clone();
        s.tariff.avoid_tolls = self.data.avoid_tolls;
        self.verify_scenario(
            s,
            &SpatialPlan {
                network_sha256: self.network_sha256.clone(),
                corridor: None,
            },
        )
    }
    fn resolved(&self, plan: &SpatialPlan) -> engine::RoadSet {
        let legs = |rows: &Vec<Vec<SpatialCell>>| -> RoadRows {
            rows.iter()
                .map(|row| row.iter().map(SpatialCell::leg).collect())
                .collect()
        };
        engine::RoadSet {
            pickup: legs(&self.data.pickup),
            passenger: legs(&self.data.passenger),
            corridor: plan.corridor,
            regional: true,
        }
    }
    fn evidence(&self, s: &Scenario, plan: &SpatialPlan) -> Result<RouteEvidence, SimulationError> {
        let roads = self.resolved(plan);
        let mut phase_traffic = Vec::with_capacity(s.phases.len());
        let mut start = 0;
        for (phase, p) in s.phases.iter().enumerate() {
            let adjusted = engine::phase_roads_prepared(s, &roads, p.traffic_bps, phase, start)?;
            let pickup_seconds = adjusted
                .pickup
                .iter()
                .map(|row| row.iter().map(|l| l.map(|v| v.seconds)).collect())
                .collect();
            let passenger_seconds = adjusted
                .passenger
                .iter()
                .map(|row| {
                    row.iter()
                        .map(|l| l.as_ref().map(|v| v.leg.seconds))
                        .collect()
                })
                .collect();
            let eligible_pickup_cells = adjusted
                .pickup
                .iter()
                .flatten()
                .filter(|l| l.is_some_and(|v| v.seconds <= s.max_pickup_seconds))
                .count() as u32;
            let effective_corridor_bps = plan
                .corridor
                .filter(|c| (c.start_phase..c.end_phase).contains(&phase))
                .map(|c| roads.factor(p.traffic_bps, phase, c.from, c.to));
            phase_traffic.push(SpatialPhase {
                phase,
                traffic_bps: p.traffic_bps,
                effective_corridor_bps,
                pickup_seconds,
                passenger_seconds,
                eligible_pickup_cells,
            });
            start += p.duration_seconds;
        }
        Ok(RouteEvidence::PinnedRegional {
            network: Box::new(self.clone()),
            plan: plan.clone(),
            plan_sha256: plan.fingerprint()?,
            phase_traffic,
        })
    }
}
pub fn run_spatial(
    s: &Scenario,
    network: &SpatialNetwork,
    plan: &SpatialPlan,
    control: &Control,
) -> Result<Report, SimulationError> {
    control.check()?;
    network.verify_scenario(s, plan)?;
    engine::run_prepared(
        s,
        network.resolved(plan),
        network.evidence(s, plan)?,
        control,
    )
}
pub fn run_twin_spatial(
    s: &Scenario,
    c: &TwinConfig,
    network: &SpatialNetwork,
    plan: &SpatialPlan,
    control: &Control,
) -> Result<TwinReport, SimulationError> {
    control.check()?;
    network.verify_scenario(s, plan)?;
    c.validate()?;
    twin::run_prepared(
        s,
        c,
        network.resolved(plan),
        network.evidence(s, plan)?,
        control,
    )
}
