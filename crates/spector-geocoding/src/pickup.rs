//! Evidence-based candidate generation. A taxi-drivable road is NOT a verified
//! stopping zone, curb side, or pedestrian route. Approach uses Block 05.
use crate::{
    model::*,
    search::{check_point, Engine},
};
use anyhow::{ensure, Context, Result};
use spector_road_graph::{
    model::{Coordinate, RoadClass},
    Snap,
};
use spector_route_matrix::{MatrixRequest, TargetCell};
use spector_routing::model::RouteOptions;
use std::collections::HashSet;
const MAX_EVIDENCE: usize = 32;
const MAX_APPROACH: usize = 12;
const MAX_EVIDENCE_OFFSET: f64 = 30.;
impl Engine<'_> {
    fn road_allowed(&self, s: &Snap) -> bool {
        self.graph.edge(s.edge_id).is_some_and(|e| {
            !self.excluded.contains(&e.osm_way)
                && !e.bridge
                && !e.tunnel
                && !e.link
                && !e.roundabout
                && !e.toll
                && matches!(
                    e.class,
                    RoadClass::Residential
                        | RoadClass::LivingStreet
                        | RoadClass::Service
                        | RoadClass::Unclassified
                        | RoadClass::Tertiary
                )
        })
    }
    fn candidate(
        &self,
        query: Coordinate,
        snap: &Snap,
        evidence: Evidence,
        place: Option<&Place>,
    ) -> Result<PickupCandidate> {
        Ok(PickupCandidate {
            evidence,
            source_place_id: place.map(|p| p.id.clone()),
            mapped_point: place.map(|p| p.coordinate),
            road: self.road(snap)?,
            passenger_offset_m: query.distance_m(snap.coordinate),
            evidence_to_road_m: snap.distance_m,
            approach: Approach::NotRequested,
            requires_local_confirmation: true,
        })
    }
    fn physical(&self, edge_id: u32) -> Result<(i64, u32)> {
        let e = self.graph.edge(edge_id).context("unknown graph edge")?;
        Ok((e.osm_way, e.segment))
    }
    pub fn pickup(&self, req: PickupRequest) -> Result<PickupResponse> {
        check_point(req.coordinate)?;
        if let Some(driver) = req.driver_origin {
            check_point(driver)?;
        }
        ensure!(
            req.radius_m.is_finite() && req.radius_m > 0. && req.radius_m <= 500.,
            "pickup radius must be in (0, 500] metres"
        );
        ensure!((1..=12).contains(&req.limit), "pickup limit must be 1..12");
        let mut candidates = Vec::new();
        let mut hints: Vec<_> = self
            .nearby(req.coordinate, req.radius_m)?
            .into_iter()
            .filter(|(i, _)| self.artifact.places[*i].pickup_evidence)
            .collect();
        hints.sort_by(|a, b| {
            let key = |i: usize| {
                if self.artifact.places[i].category == Category::TaxiStand {
                    0
                } else {
                    1
                }
            };
            key(a.0)
                .cmp(&key(b.0))
                .then(a.1.total_cmp(&b.1))
                .then(a.0.cmp(&b.0))
        });
        let mut truncated = hints.len() > MAX_EVIDENCE;
        for (i, _) in hints.into_iter().take(MAX_EVIDENCE) {
            let p = &self.artifact.places[i];
            let evidence = if p.category == Category::TaxiStand {
                Evidence::MappedTaxiStand
            } else {
                Evidence::NearbyMappedEntrance
            };
            let nearby = self.graph.snap(p.coordinate, MAX_EVIDENCE_OFFSET, 100)?;
            truncated |= nearby.len() == 100;
            if let Some(s) = nearby.into_iter().find(|s| {
                self.road_allowed(s) && req.coordinate.distance_m(s.coordinate) <= req.radius_m
            }) {
                candidates.push(self.candidate(req.coordinate, &s, evidence, Some(p))?);
            }
        }
        let nearby = self.graph.snap(req.coordinate, req.radius_m, 100)?;
        truncated |= nearby.len() == 100;
        for s in nearby {
            if self.road_allowed(&s) {
                candidates.push(self.candidate(
                    req.coordinate,
                    &s,
                    Evidence::ApproximateRoad,
                    None,
                )?);
            }
        }
        candidates.sort_by(|a, b| {
            a.evidence
                .cmp(&b.evidence)
                .then(a.passenger_offset_m.total_cmp(&b.passenger_offset_m))
                .then(a.road.edge_id.cmp(&b.road.edge_id))
        });
        // Keep the best evidence per physical road segment; opposite directions
        // aren't separate curb candidates. Never claim which curb is accessible.
        let mut seen = HashSet::new();
        let mut selected = Vec::new();
        for c in candidates {
            if seen.insert(self.physical(c.road.edge_id)?) {
                selected.push(c);
            }
            if selected.len() > MAX_APPROACH {
                selected.pop();
                truncated = true;
                break;
            }
        }
        if let Some(driver) = req.driver_origin {
            if !selected.is_empty() {
                let matrix = self
                    .matrix
                    .get_or_init(|| match &self.graph {
                        crate::search::GraphRef::Borrowed(g) => {
                            spector_route_matrix::MatrixEngine::new(g)
                        }
                        crate::search::GraphRef::Shared(g) => {
                            spector_route_matrix::MatrixEngine::from_shared(g.clone())
                        }
                    })
                    .as_ref()
                    .map_err(|error| anyhow::anyhow!("approach engine: {error}"))?;
                let result = matrix.matrix(MatrixRequest {
                    origins: vec![driver],
                    destinations: selected.iter().map(|c| c.road.coordinate).collect(),
                    options: RouteOptions {
                        snap_radius_m: 20.,
                        snap_candidates: 16,
                        avoid_tolls: false,
                        ..RouteOptions::default()
                    },
                })?;
                for (candidate, cell) in selected.iter_mut().zip(&result.rows[0]) {
                    candidate.approach = match cell {
                        TargetCell::Reachable { metrics } => {
                            // Matrix may snap to a nearby different carriageway. Don't pass it off
                            // as reaching this suggested point; check segment and offset explicitly.
                            if self.physical(metrics.destination_snap.edge_id)?
                                == self.physical(candidate.road.edge_id)?
                                && metrics
                                    .destination_snap
                                    .coordinate
                                    .distance_m(candidate.road.coordinate)
                                    <= 1.
                            {
                                Approach::MatchedRoad {
                                    baseline_duration_s: metrics.baseline_duration_s,
                                    distance_m: metrics.distance_m,
                                }
                            } else {
                                Approach::DifferentSnap
                            }
                        }
                        TargetCell::NoOriginSnap => Approach::NoOriginSnap,
                        TargetCell::NoDestinationSnap => Approach::NoDestinationSnap,
                        TargetCell::Unreachable => Approach::Unreachable,
                    };
                }
                fn approach_class(a: &Approach) -> u8 {
                    match a {
                        Approach::MatchedRoad { .. } => 0,
                        Approach::DifferentSnap => 1,
                        _ => 2,
                    }
                }
                // When a driver is supplied, proven mapped-road approach outranks
                // a candidate for which the current routing model has no match.
                selected.sort_by(|a, b| {
                    approach_class(&a.approach)
                        .cmp(&approach_class(&b.approach))
                        .then(a.evidence.cmp(&b.evidence))
                        .then(a.passenger_offset_m.total_cmp(&b.passenger_offset_m))
                        .then(a.road.edge_id.cmp(&b.road.edge_id))
                });
            }
        }
        selected.truncate(req.limit);
        Ok(PickupResponse {
            schema_version: SCHEMA,
            source: self.artifact.source.clone(),
            graph_sha256: self.artifact.graph_sha256.clone(),
            gazetteer_sha256: self.gazetteer_sha256.clone(),
            candidate_search_truncated: truncated,
            candidates: selected,
            stopping_permission_verified: false,
            pedestrian_access_verified: false,
            curb_side_verified: false,
        })
    }
}
