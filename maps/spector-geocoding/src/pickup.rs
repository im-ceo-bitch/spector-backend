//! Evidence-based candidate generation. A taxi-drivable road is NOT a verified
//! stopping zone, curb side, or pedestrian route. Approach uses Block 05.
use crate::{
    endpoint::{self, EndpointRequest, EndpointRole},
    model::*,
    search::Engine,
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
    fn has_service_entrance(&self, a: &crate::access::AccessIndex, id: &str) -> bool {
        let sites = &a.data().sites;
        let Ok(i) = sites.binary_search_by(|s| s.place_id.as_str().cmp(id)) else {
            return false;
        };
        self.visible_site(id)
            && sites[i].entrances.iter().any(|&n| {
                a.entry(n)
                    .is_some_and(|entry| self.in_service(entry.coordinate))
            })
    }

    fn road_allowed(&self, s: &Snap) -> bool {
        self.graph.edge(s.edge_id).is_some_and(|e| {
            !self.excluded.contains(&e.osm_way)
                && !e.bridge
                && !e.tunnel
                && !e.link
                && !e.roundabout
                && !e.toll
                && e.posted_speed_kmh.is_none_or(|v| v <= 50.)
                && self
                    .access
                    .as_ref()
                    .is_none_or(|a| a.allows(&self.graph, s.edge_id, s.coordinate))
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
        let point = place.map_or(query, |p| p.coordinate);
        let entry_kind = place
            .and_then(|p| p.id.strip_prefix("node:")?.parse::<i64>().ok())
            .and_then(|id| self.access.as_ref()?.entry(id))
            .map(|e| e.kind);
        let mut linked_site_ids = place
            .and_then(|p| p.id.strip_prefix("node:")?.parse::<i64>().ok())
            .and_then(|id| self.access.as_ref().map(|a| a.site_ids(id)))
            .unwrap_or_default();
        linked_site_ids.retain(|id| self.visible_site(id));
        Ok(PickupCandidate {
            walking: WalkingEvidence::Unavailable,
            confidence: if evidence == Evidence::ApproximateRoad {
                PickupConfidence::ApproximateRoad
            } else {
                PickupConfidence::MappedEvidence
            },
            geometric_side: self.geometric_side(snap.edge_id, snap.coordinate, point),
            geometric_side_edge_id: snap.edge_id,
            linked_site_ids,
            entry_kind,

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
    fn geometric_side(&self, edge_id: u32, road: Coordinate, point: Coordinate) -> GeometricSide {
        let Some(edge) = self.graph.edge(edge_id) else {
            return GeometricSide::Undetermined;
        };
        let a = self.graph.artifact().nodes[edge.from as usize].coordinate;
        let b = self.graph.artifact().nodes[edge.to as usize].coordinate;
        if road.distance_m(point) < 3. || road.distance_m(a) < 4. || road.distance_m(b) < 4. {
            return GeometricSide::Undetermined;
        }
        let scale = road.lat.to_radians().cos();
        let cross = (b.lon - a.lon) * scale * (point.lat - road.lat)
            - (b.lat - a.lat) * (point.lon - road.lon) * scale;
        if cross > 0. {
            GeometricSide::Left
        } else if cross < 0. {
            GeometricSide::Right
        } else {
            GeometricSide::Undetermined
        }
    }
    // A pin far along the street may still be almost on the centre line.
    // Use the signed perpendicular offset for uncertainty, not radial distance.
    fn endpoint_side(&self, req: &EndpointRequest, c: &PickupCandidate) -> GeometricSide {
        let Some(edge) = self.graph.edge(c.road.edge_id) else {
            return GeometricSide::Undetermined;
        };
        let a = self.graph.artifact().nodes[edge.from as usize].coordinate;
        let b = self.graph.artifact().nodes[edge.to as usize].coordinate;
        let r = c.road.coordinate;
        let scale = r.lat.to_radians().cos();
        let (dx, dy) = ((b.lon - a.lon) * scale, b.lat - a.lat);
        let signed =
            |p: Coordinate| (dx * (p.lat - r.lat) - dy * (p.lon - r.lon) * scale) * 111_000.;
        let tolerance = req.horizontal_accuracy_m.unwrap_or_default().max(3.);
        if signed(req.coordinate).abs() <= tolerance * dx.hypot(dy)
            || c.mapped_point
                .is_some_and(|p| signed(p) * signed(req.coordinate) <= 0.)
        {
            return GeometricSide::Undetermined;
        }
        c.geometric_side
    }
    fn physical(&self, edge_id: u32) -> Result<(i64, u32)> {
        let e = self.graph.edge(edge_id).context("unknown graph edge")?;
        Ok((e.osm_way, e.segment))
    }
    fn collect_stops(
        &self,
        req: &PickupRequest,
        endpoint: Option<&EndpointRequest>,
    ) -> Result<(Vec<PickupCandidate>, bool)> {
        let mut candidates = Vec::new();
        let mut hints: Vec<_> = self
            .nearby(req.coordinate, req.radius_m)?
            .into_iter()
            .filter(|(i, _)| {
                let p = &self.artifact.places[*i];
                p.pickup_evidence
                    && self.access.as_ref().is_none_or(|a| {
                        p.id.strip_prefix("node:")
                            .and_then(|id| id.parse().ok())
                            .and_then(|id| a.entry(id))
                            .is_some_and(|entry| self.in_service(entry.coordinate))
                    })
            })
            .collect();
        let requested_site = req.site_id.as_ref().filter(|id| self.visible_site(id));
        hints.sort_by(|a, b| {
            let key = |i: usize| {
                if self.artifact.places[i].category == Category::TaxiStand {
                    0
                } else {
                    1
                }
            };
            let associated = |i: usize| {
                let p = &self.artifact.places[i];
                !(requested_site.is_some_and(|site| {
                    (endpoint.is_some() && site == &p.id)
                        || p.id
                            .strip_prefix("node:")
                            .and_then(|id| id.parse().ok())
                            .is_some_and(|id| {
                                self.access
                                    .as_ref()
                                    .is_some_and(|index| index.site_ids(id).contains(site))
                            })
                }))
            };
            associated(a.0)
                .cmp(&associated(b.0))
                .then(key(a.0).cmp(&key(b.0)))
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
            let mut segments = HashSet::new();
            for s in nearby.into_iter().filter(|s| {
                self.in_service(s.coordinate)
                    && self.road_allowed(s)
                    && req.coordinate.distance_m(s.coordinate) <= req.radius_m
            }) {
                // Inspect up to three distinct adjoining segments per entrance.
                // Retain only actual directed snaps, never manufacture a reverse edge.
                let segment = self.physical(s.edge_id)?;
                if segments.len() == 3 && !segments.contains(&segment) {
                    truncated = true;
                    continue;
                }
                segments.insert(segment);
                candidates.push(self.candidate(req.coordinate, &s, evidence, Some(p))?);
                if endpoint.is_none() {
                    break;
                }
            }
        }
        let nearby = self.graph.snap(req.coordinate, req.radius_m, 100)?;
        truncated |= nearby.len() == 100;
        for s in nearby {
            if self.in_service(s.coordinate) && self.road_allowed(&s) {
                candidates.push(self.candidate(
                    req.coordinate,
                    &s,
                    Evidence::ApproximateRoad,
                    None,
                )?);
            }
        }
        Ok((candidates, truncated))
    }
    fn add_walks(
        &self,
        req: &PickupRequest,
        endpoint: Option<&EndpointRequest>,
        candidates: &mut [PickupCandidate],
    ) -> Result<()> {
        if let Some(access) = &self.access {
            let mut ctx = access.walk_context(
                req.coordinate,
                endpoint.is_some_and(|e| e.role == EndpointRole::Dropoff),
            );
            for candidate in candidates {
                let via = if endpoint.is_some() {
                    candidate
                        .source_place_id
                        .as_deref()
                        .map(|s| {
                            s.strip_prefix("node:")
                                .and_then(|id| id.parse::<i64>().ok())
                                .context("invalid mapped evidence identity")
                        })
                        .transpose()?
                } else {
                    None
                };
                candidate.walking = access.walking(
                    &mut ctx,
                    &self.graph,
                    candidate.road.edge_id,
                    candidate.road.coordinate,
                    via,
                );
                if matches!(&candidate.walking, WalkingEvidence::MappedPath{geometry,..}
                    if geometry.iter().any(|&p| !self.in_service(p)))
                {
                    candidate.walking = WalkingEvidence::OutsideCoverage;
                }
                if candidate.evidence != Evidence::ApproximateRoad
                    && matches!(candidate.walking, WalkingEvidence::MappedPath { .. })
                {
                    candidate.confidence = PickupConfidence::MappedEvidenceWithPath;
                }
            }
        }
        Ok(())
    }
    fn add_approaches(
        &self,
        driver: Coordinate,
        endpoint: Option<&EndpointRequest>,
        selected: &mut [PickupCandidate],
    ) -> Result<()> {
        let matrix = self
            .matrix
            .get_or_init(|| match &self.graph {
                crate::search::GraphRef::Borrowed(g) => spector_route_matrix::MatrixEngine::new(g),
                crate::search::GraphRef::Shared(g) => {
                    spector_route_matrix::MatrixEngine::from_shared(g.clone())
                }
            })
            .as_ref()
            .map_err(|error| anyhow::anyhow!("approach engine: {error}"))?;
        let destinations: Vec<_> = selected.iter().map(|c| c.road.coordinate).collect();
        let options = RouteOptions {
            snap_radius_m: endpoint::ORIGIN_RADIUS_M,
            snap_candidates: 16,
            snap_slack_m: endpoint.map(|_| endpoint::ORIGIN_SLACK_M),
            ..RouteOptions::default()
        };
        let cells = if endpoint.is_some() {
            let edges: Vec<_> = selected.iter().map(|c| c.road.edge_id).collect();
            matrix
                .router()
                .prepare_directed_targets(&destinations, &edges, options)?
                .search_pruning_disconnected(driver, Default::default())?
                .cells
        } else {
            matrix
                .matrix(MatrixRequest {
                    origins: vec![driver],
                    destinations,
                    options,
                })?
                .rows
                .remove(0)
        };
        for (candidate, cell) in selected.iter_mut().zip(&cells) {
            candidate.approach = match cell {
                TargetCell::Reachable { metrics } => {
                    // Matrix may snap to a nearby different carriageway. Don't pass it off
                    // as reaching this suggested point; check segment and offset explicitly.
                    if self.in_service(metrics.origin_snap.coordinate)
                        && self.in_service(metrics.destination_snap.coordinate)
                        && (endpoint.is_none()
                            || (metrics.destination_snap.edge_id == candidate.road.edge_id
                                && metrics.distance_m > 0.))
                        && self.physical(metrics.destination_snap.edge_id)?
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
                            arrival_edge_id: metrics.destination_snap.edge_id,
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
        Ok(())
    }
    pub fn pickup(&self, req: PickupRequest) -> Result<PickupResponse> {
        self.pickup_impl(req, None, &|_| true)
    }
    pub(crate) fn pickup_impl(
        &self,
        req: PickupRequest,
        endpoint: Option<&EndpointRequest>,
        allowed: &dyn Fn(&PickupCandidate) -> bool,
    ) -> Result<PickupResponse> {
        ensure!(
            !self.graph.region().motorcar(),
            "taxi pickup requires a taxi graph profile"
        );
        self.check_point(req.coordinate)?;
        if let Some(driver) = req.driver_origin {
            self.check_point(driver)?;
        }
        ensure!(
            req.radius_m.is_finite() && req.radius_m > 0. && req.radius_m <= 500.,
            "pickup radius must be in (0, 500] metres"
        );
        ensure!((1..=12).contains(&req.limit), "pickup limit must be 1..12");
        ensure!(
            req.site_id.as_ref().is_none_or(|v| !v.is_empty()
                && v.len() <= 160
                && !v.chars().any(char::is_control)),
            "invalid site id"
        );
        let site_status = match (&req.site_id, &self.access) {
            (None, _) => SiteStatus::NotRequested,
            (Some(_), Some(a)) if !crate::access::in_bounds(a.data().bounds, req.coordinate) => {
                SiteStatus::OutsideAccessCoverage
            }
            (Some(id), Some(a)) if self.has_service_entrance(a, id) => SiteStatus::LinkedEntrances,
            _ => SiteStatus::NoMappedEntrances,
        };
        let (mut candidates, mut truncated) = self.collect_stops(&req, endpoint)?;
        self.add_walks(&req, endpoint, &mut candidates)?;
        let site_priority = |c: &PickupCandidate| {
            !req.site_id
                .as_ref()
                .is_some_and(|id| c.linked_site_ids.contains(id))
        };
        let walking_priority =
            |c: &PickupCandidate| !matches!(c.walking, WalkingEvidence::MappedPath { .. });
        let mut selected = Vec::new();
        if let Some(e) = endpoint {
            for c in &mut candidates {
                c.geometric_side = self.endpoint_side(e, c);
            }
            candidates.retain(allowed);
            let side = self.driving_side();
            candidates.sort_by(|a, b| endpoint::compare(e, side, a, b));
            // The manual pin and different entrances on the same street compete
            // independently. Keep both directions until road costs are known.
            let mut positions = HashSet::new();
            for c in candidates {
                let key = (self.physical(c.road.edge_id)?, c.source_place_id.clone());
                if (positions.len() >= MAX_APPROACH && !positions.contains(&key))
                    || selected.len() >= MAX_APPROACH * 2
                {
                    truncated = true;
                    continue;
                }
                positions.insert(key);
                selected.push(c);
            }
        } else {
            candidates.sort_by(|a, b| {
                site_priority(a)
                    .cmp(&site_priority(b))
                    .then(a.evidence.cmp(&b.evidence))
                    .then(walking_priority(a).cmp(&walking_priority(b)))
                    .then(
                        (a.entry_kind != Some(crate::access::EntryKind::MainEntrance))
                            .cmp(&(b.entry_kind != Some(crate::access::EntryKind::MainEntrance))),
                    )
                    .then(a.passenger_offset_m.total_cmp(&b.passenger_offset_m))
                    .then(a.road.edge_id.cmp(&b.road.edge_id))
            });
            // Keep the best evidence per physical road segment; opposite directions
            // aren't separate curb candidates. Never claim which curb is accessible.
            let mut seen = HashSet::new();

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
        }
        if let Some(driver) = req.driver_origin {
            if !selected.is_empty() {
                self.add_approaches(driver, endpoint, &mut selected)?;
                if endpoint.is_none() {
                    for c in &mut selected {
                        if let Approach::MatchedRoad {
                            arrival_edge_id, ..
                        } = c.approach
                        {
                            c.geometric_side = self.geometric_side(
                                arrival_edge_id,
                                c.road.coordinate,
                                c.mapped_point.unwrap_or(req.coordinate),
                            );
                            c.geometric_side_edge_id = arrival_edge_id;
                        }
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
                            .then(site_priority(a).cmp(&site_priority(b)))
                            .then(a.evidence.cmp(&b.evidence))
                            .then(walking_priority(a).cmp(&walking_priority(b)))
                            .then(
                                (a.entry_kind != Some(crate::access::EntryKind::MainEntrance)).cmp(
                                    &(b.entry_kind != Some(crate::access::EntryKind::MainEntrance)),
                                ),
                            )
                            .then(a.passenger_offset_m.total_cmp(&b.passenger_offset_m))
                            .then(a.road.edge_id.cmp(&b.road.edge_id))
                    });
                }
            }
        }
        if let Some(e) = endpoint {
            let side = self.driving_side();
            selected.sort_by(|a, b| endpoint::compare(e, side, a, b));
            let mut seen = HashSet::new();
            let mut unique = Vec::new();
            for c in selected {
                if seen.insert((self.physical(c.road.edge_id)?, c.source_place_id.clone())) {
                    unique.push(c);
                }
            }
            selected = unique;
            truncated |= selected.len() > req.limit;
        }
        selected.truncate(req.limit);
        let fallback_required = needs_fallback(selected.iter().map(|c| {
            // Evidence cannot be pooled across different entrances or different roads.
            // If a driver was supplied, the very same approach must be feasible.
            (
                c.confidence == PickupConfidence::MappedEvidenceWithPath,
                req.site_id.is_none() || !site_priority(c),
                req.driver_origin.is_none() || matches!(c.approach, Approach::MatchedRoad { .. }),
            )
        }));
        Ok(PickupResponse {
            pickup_version: self.artifact.pickup_version(),
            access_sha256: self.access_sha256().map(str::to_owned),
            site_status,
            fallback_required,
            schema_version: self.artifact.schema_version,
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

/// Each tuple describes exactly one visible candidate after ranking and truncation.
/// The three requirements are mapped pedestrian path, requested site and driver approach.
fn needs_fallback(mut evidence: impl Iterator<Item = (bool, bool, bool)>) -> bool {
    !evidence.any(|(path, site, driver)| path && site && driver)
}

#[cfg(test)]
mod tests {
    use super::needs_fallback;

    #[test]
    fn path_site_and_driver_must_belong_to_the_same_visible_candidate() {
        let hotel = (false, true, true);
        let unrelated = (true, false, true);
        let unreachable = (true, true, false);
        let valid = (true, true, true);
        for order in [
            [hotel, unrelated, unreachable, valid],
            [unrelated, unreachable, hotel, valid],
        ] {
            for limit in 0..=4 {
                assert_eq!(needs_fallback(order.into_iter().take(limit)), limit < 4);
            }
        }
    }
}
