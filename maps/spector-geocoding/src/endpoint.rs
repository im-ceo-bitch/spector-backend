//! Opt-in directed pickup and drop-off. The requested pin, mapped entrance and
//! projected vehicle stop are distinct. A selection ID is not authorization.
use crate::{model::*, Engine};
use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use spector_road_graph::{
    model::{Coordinate, Provenance},
    region::DrivingSide,
};
use std::cmp::Ordering;

pub(crate) const ORIGIN_SLACK_M: f64 = 1.;
pub(crate) const ORIGIN_RADIUS_M: f64 = 20.;
pub const ENDPOINT_VERSION: &str = "directed-endpoint-v1";

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EndpointRole {
    Pickup,
    Dropoff,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct EndpointRequest {
    pub role: EndpointRole,
    pub coordinate: Coordinate,
    pub site_id: Option<String>,
    /// Omit for a manually placed pin. Accuracy is never a search radius.
    pub horizontal_accuracy_m: Option<f64>,
    #[serde(default = "pickup_radius")]
    pub radius_m: f64,
    #[serde(default = "pickup_limit")]
    pub limit: usize,
    /// Trusted operator context only. Vehicle for pickup, trip start for drop-off.
    pub approach_origin: Option<Coordinate>,
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SiteMatch {
    NotRequested,
    ExactPoint,
    LinkedEntrance,
    Unmatched,
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FallbackReason {
    NoCandidates,
    RequestedSiteUnmatched,
    NoMappedStopOrEntrance,
    AccessPathUnconfirmed,
    SideUndetermined,
    OppositeSide,
    ApproachUnconfirmed,
    AmbiguousApproachOrigin,
}

#[derive(Clone, Debug, Serialize)]
pub struct EndpointCandidate {
    pub selection_id: String,
    pub site_match: SiteMatch,
    pub fallback_reasons: Vec<FallbackReason>,
    #[serde(flatten)]
    pub candidate: PickupCandidate,
}

#[derive(Debug, Serialize)]
pub struct EndpointResponse {
    pub endpoint_version: &'static str,
    pub role: EndpointRole,
    pub requested_coordinate: Coordinate,
    pub requested_site_id: Option<String>,
    pub horizontal_accuracy_m: Option<f64>,
    pub driving_side: DrivingSide,
    /// When true the route calculation was withheld for all candidates.
    pub approach_origin_ambiguous: bool,
    pub source: Provenance,
    pub graph_sha256: String,
    pub gazetteer_sha256: String,
    pub access_sha256: Option<String>,
    pub candidate_search_truncated: bool,
    pub stopping_permission_verified: bool,
    pub pedestrian_access_verified: bool,
    pub curb_side_verified: bool,
    fallback_required: bool,
    fallback_reasons: Vec<FallbackReason>,
    candidates: Vec<EndpointCandidate>,
}

impl EndpointResponse {
    pub fn candidates(&self) -> &[EndpointCandidate] {
        &self.candidates
    }
    pub fn fallback_required(&self) -> bool {
        self.fallback_required
    }
    pub fn fallback_reasons(&self) -> &[FallbackReason] {
        &self.fallback_reasons
    }

    /// Apply regional/operator policy before displaying or checking a selection.
    /// Never preserve confidence from a removed entry or a runner-up.
    pub fn retain_candidates(&mut self, keep: impl FnMut(&EndpointCandidate) -> bool) {
        self.candidates.retain(keep);
        self.refresh();
    }
    fn refresh(&mut self) {
        self.fallback_reasons = match self.candidates.first() {
            Some(c) => c.fallback_reasons.clone(),
            None => vec![FallbackReason::NoCandidates],
        };
        self.fallback_required = !self.fallback_reasons.is_empty();
    }
    /// Call on a fresh policy-filtered result. A stale ID never selects another edge.
    /// The caller must also inspect the selected candidate's own reasons.
    pub fn selection(&self, id: &str) -> Option<&EndpointCandidate> {
        self.candidates.iter().find(|c| c.selection_id == id)
    }
}

fn site_match(req: &EndpointRequest, c: &PickupCandidate) -> SiteMatch {
    match &req.site_id {
        None => SiteMatch::NotRequested,
        Some(id) if c.source_place_id.as_ref() == Some(id) => SiteMatch::ExactPoint,
        Some(id) if c.linked_site_ids.contains(id) => SiteMatch::LinkedEntrance,
        _ => SiteMatch::Unmatched,
    }
}

fn side_rank(traffic: DrivingSide, side: GeometricSide) -> u8 {
    match (traffic, side) {
        (_, GeometricSide::Undetermined) => 1,
        (DrivingSide::Left, GeometricSide::Left) | (DrivingSide::Right, GeometricSide::Right) => 0,
        _ => 2,
    }
}

fn matched(c: &PickupCandidate) -> bool {
    matches!(c.approach, Approach::MatchedRoad {arrival_edge_id, distance_m, ..}
        if arrival_edge_id == c.road.edge_id && distance_m > 0.)
}

fn reasons(
    req: &EndpointRequest,
    side: DrivingSide,
    c: &PickupCandidate,
    ambiguous: bool,
) -> Vec<FallbackReason> {
    use FallbackReason::*;
    let mut issues = Vec::new();
    if site_match(req, c) == SiteMatch::Unmatched {
        issues.push(RequestedSiteUnmatched);
    }
    if c.evidence == Evidence::ApproximateRoad {
        issues.push(NoMappedStopOrEntrance);
    }
    if !matches!(c.walking, WalkingEvidence::MappedPath {distance_m, ..} if distance_m > 0.) {
        issues.push(AccessPathUnconfirmed);
    }
    match side_rank(side, c.geometric_side) {
        0 => (),
        1 => issues.push(SideUndetermined),
        _ => issues.push(OppositeSide),
    }
    if ambiguous {
        issues.push(AmbiguousApproachOrigin);
    } else if req.approach_origin.is_some() && !matched(c) {
        issues.push(ApproachUnconfirmed);
    }
    issues
}

/// Do not allow a faster approach to silently change the requested building.
/// With no mapped path, prioritize the user's projection over a remote stand.
pub(crate) fn compare(
    req: &EndpointRequest,
    traffic: DrivingSide,
    a: &PickupCandidate,
    b: &PickupCandidate,
) -> Ordering {
    let priority = |c: &PickupCandidate| {
        (
            site_match(req, c) == SiteMatch::Unmatched,
            c.confidence != PickupConfidence::MappedEvidenceWithPath,
            req.approach_origin.is_some() && !matched(c),
            side_rank(traffic, c.geometric_side),
        )
    };
    let walk = |c: &PickupCandidate| match c.walking {
        WalkingEvidence::MappedPath {
            distance_m,
            passenger_gap_m,
            road_gap_m,
            ..
        } if c.confidence == PickupConfidence::MappedEvidenceWithPath => {
            distance_m + passenger_gap_m + road_gap_m
        }
        _ => c.passenger_offset_m,
    };
    let duration = |c: &PickupCandidate| match c.approach {
        Approach::MatchedRoad {
            baseline_duration_s,
            ..
        } => baseline_duration_s,
        _ => f64::INFINITY,
    };
    priority(a)
        .cmp(&priority(b))
        .then_with(|| walk(a).total_cmp(&walk(b)))
        .then_with(|| duration(a).total_cmp(&duration(b)))
        .then(a.evidence.cmp(&b.evidence))
        .then(
            (a.entry_kind != Some(crate::access::EntryKind::MainEntrance))
                .cmp(&(b.entry_kind != Some(crate::access::EntryKind::MainEntrance))),
        )
        .then(a.road.edge_id.cmp(&b.road.edge_id))
        .then(a.source_place_id.cmp(&b.source_place_id))
}

impl Engine<'_> {
    pub(crate) fn driving_side(&self) -> DrivingSide {
        self.graph
            .region()
            .policy()
            .map_or(DrivingSide::Right, |p| p.driving_side)
    }

    fn ambiguous_origin(&self, origin: Coordinate) -> Result<bool> {
        self.check_point(origin)?;
        let nearby = self.graph.snap(origin, ORIGIN_RADIUS_M, 100)?;
        let Some(first) = nearby.first() else {
            return Ok(false);
        };
        // Opposite directions on one road and exact snaps at the same graph
        // node are compatible. Distinct carriageways are not interchangeable.
        let identity = |s: &spector_road_graph::Snap| -> Result<_> {
            let e = self
                .graph
                .edge(s.edge_id)
                .ok_or_else(|| anyhow::anyhow!("missing origin edge"))?;
            for n in [e.from, e.to] {
                if self.graph.artifact().nodes[n as usize]
                    .coordinate
                    .distance_m(s.coordinate)
                    < 0.001
                {
                    return Ok((Some(n), None));
                }
            }
            Ok((None, Some((e.osm_way, e.segment))))
        };
        let key = identity(first)?;
        for s in nearby
            .iter()
            .skip(1)
            .take_while(|s| s.distance_m <= first.distance_m + ORIGIN_SLACK_M)
        {
            if identity(s)? != key {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Select one endpoint. This does not establish a continuous through-route.
    pub fn resolve_endpoint(&self, req: EndpointRequest) -> Result<EndpointResponse> {
        self.resolve_endpoint_with_policy(req, |_| true)
    }

    /// Filter directed stops before the approach shortlist and the requested limit.
    /// The caller is responsible for validating the original pin and policy version.
    /// Approach is still NotRequested when the predicate runs.
    pub fn resolve_endpoint_with_policy(
        &self,
        req: EndpointRequest,
        allowed: impl Fn(&PickupCandidate) -> bool,
    ) -> Result<EndpointResponse> {
        ensure!(
            req.horizontal_accuracy_m
                .is_none_or(|m| m.is_finite() && m >= 0.),
            "invalid horizontal accuracy"
        );
        ensure!(
            req.site_id.as_deref().is_none_or(|s| s.trim() == s),
            "invalid site id"
        );
        let ambiguous = req
            .approach_origin
            .map(|c| self.ambiguous_origin(c))
            .transpose()?
            .unwrap_or(false);
        let r = self.pickup_impl(
            PickupRequest {
                coordinate: req.coordinate,
                radius_m: req.radius_m,
                limit: req.limit,
                site_id: req.site_id.clone(),
                driver_origin: req.approach_origin.filter(|_| !ambiguous),
            },
            Some(&req),
            &allowed,
        )?;
        let driving_side = self.driving_side();
        let mut candidates = Vec::with_capacity(r.candidates.len());
        for c in r.candidates {
            // Bind to immutable data, passenger intent and directed destination.
            // A change of driver alone need not invalidate the same stop.
            let identity = serde_json::to_vec(&(
                ENDPOINT_VERSION,
                &r.graph_sha256,
                &r.gazetteer_sha256,
                &r.access_sha256,
                req.role,
                req.coordinate,
                &req.site_id,
                req.horizontal_accuracy_m,
                c.road.edge_id,
                c.road.coordinate,
                &c.source_place_id,
            ))?;
            candidates.push(EndpointCandidate {
                selection_id: format!("{:x}", Sha256::digest(identity)),
                site_match: site_match(&req, &c),
                fallback_reasons: reasons(&req, driving_side, &c, ambiguous),
                candidate: c,
            });
        }
        let mut result = EndpointResponse {
            endpoint_version: ENDPOINT_VERSION,
            role: req.role,
            requested_coordinate: req.coordinate,
            requested_site_id: req.site_id,
            horizontal_accuracy_m: req.horizontal_accuracy_m,
            driving_side,
            approach_origin_ambiguous: ambiguous,
            source: r.source,
            graph_sha256: r.graph_sha256,
            gazetteer_sha256: r.gazetteer_sha256,
            access_sha256: r.access_sha256,
            candidate_search_truncated: r.candidate_search_truncated,
            stopping_permission_verified: false,
            pedestrian_access_verified: false,
            curb_side_verified: false,
            candidates,
            fallback_required: true,
            fallback_reasons: Vec::new(),
        };
        result.refresh();
        Ok(result)
    }
}

#[test]
fn traffic_preference_follows_regional_profile() {
    assert_eq!(side_rank(DrivingSide::Left, GeometricSide::Left), 0);
    assert_eq!(side_rank(DrivingSide::Left, GeometricSide::Right), 2);
    assert_eq!(
        side_rank(DrivingSide::Right, GeometricSide::Undetermined),
        1
    );
}
