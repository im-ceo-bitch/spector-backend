//! Revalidate the exact user selections before routing. A graph position is
//! derived from trusted data. No road edge or stop permission from the client
//! is accepted as evidence.
use crate::{
    endpoint::{EndpointRequest, EndpointRole, FallbackReason},
    model::PickupCandidate,
    Engine,
};
use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use spector_road_graph::model::Coordinate;
use spector_routing::model::{DirectedPoint, JourneyRequest, StopPair, StopRef};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StopSelection {
    pub request: EndpointRequest,
    pub selection_id: String,
}

#[derive(Debug, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum StopCheck {
    /// Both selections qualify for a road calculation. This is not evidence
    /// of a through-route, a safe pedestrian crossing, or permission to stop.
    Ready {
        stops: Box<SelectedStops>,
    },
    Reselect {
        role: EndpointRole,
    },
    Review {
        role: EndpointRole,
        reasons: Vec<FallbackReason>,
    },
}

#[derive(Debug, Serialize)]
pub struct SelectedStop {
    pub selection_id: String,
    pub requested: Coordinate,
    pub road: DirectedPoint,
    pub source_place_id: Option<String>,
    pub requires_local_confirmation: bool,
}

#[derive(Debug, Serialize)]
pub struct SelectedStops {
    graph_sha256: String,
    pickup: SelectedStop,
    dropoff: SelectedStop,
}

impl SelectedStops {
    /// Preserve both passenger intent and directed projections. Only after
    /// validate_stops and a fresh operator check may a server use this pair.
    pub fn pair(&self) -> StopPair<'_> {
        fn view(stop: &SelectedStop) -> StopRef<'_> {
            StopRef {
                selection_id: &stop.selection_id,
                requested: stop.requested,
                road: stop.road,
                requires_local_confirmation: stop.requires_local_confirmation,
            }
        }
        StopPair {
            graph_sha256: &self.graph_sha256,
            pickup: view(&self.pickup),
            dropoff: view(&self.dropoff),
        }
    }
    pub fn graph_sha256(&self) -> &str {
        &self.graph_sha256
    }
    pub fn pickup(&self) -> &SelectedStop {
        &self.pickup
    }
    pub fn dropoff(&self) -> &SelectedStop {
        &self.dropoff
    }
    /// Driver, history and policy must be bound to this graph by the caller.
    pub fn journey_request<'a>(
        &'a self,
        driver: Option<DirectedPoint>,
        preceding_edges: &'a [u32],
    ) -> JourneyRequest<'a> {
        JourneyRequest {
            graph_sha256: &self.graph_sha256,
            driver,
            pickup: self.pickup.road,
            dropoff: self.dropoff.road,
            preceding_edges,
        }
    }
}

impl Engine<'_> {
    /// Check both original pins and candidate projections against current
    /// operator rules. Only the selected candidate's evidence is considered.
    /// Previous approach hints are deliberately discarded: geometry must now
    /// be evaluated with a single directed search, using the current driver.
    pub fn validate_stops(
        &self,
        pickup: StopSelection,
        dropoff: StopSelection,
        allowed: impl Fn(EndpointRole, Coordinate, &PickupCandidate) -> bool,
    ) -> Result<StopCheck> {
        ensure!(
            pickup.request.role == EndpointRole::Pickup
                && dropoff.request.role == EndpointRole::Dropoff,
            "invalid journey stop roles"
        );
        let verify =
            |input: StopSelection| -> Result<std::result::Result<SelectedStop, StopCheck>> {
                let mut request = input.request;
                let role = request.role;
                let requested = request.coordinate;
                request.approach_origin = None;
                ensure!((1..=12).contains(&request.limit), "invalid stop limit");
                // Recheck the full shortlist even when the original UI showed
                // only one item and the ranking changed at assignment.
                request.limit = 12;
                let fresh =
                    self.resolve_endpoint_with_policy(request, |c| allowed(role, requested, c))?;
                let Some(item) = fresh.selection(&input.selection_id) else {
                    return Ok(Err(StopCheck::Reselect { role }));
                };
                if !item.fallback_reasons.is_empty() {
                    return Ok(Err(StopCheck::Review {
                        role,
                        reasons: item.fallback_reasons.clone(),
                    }));
                }
                let candidate = &item.candidate;
                Ok(Ok(SelectedStop {
                    selection_id: input.selection_id,
                    requested,
                    road: DirectedPoint {
                        coordinate: candidate.road.coordinate,
                        edge_id: candidate.road.edge_id,
                    },
                    source_place_id: candidate.source_place_id.clone(),
                    requires_local_confirmation: candidate.requires_local_confirmation,
                }))
            };
        let pickup = match verify(pickup)? {
            Ok(s) => s,
            Err(status) => return Ok(status),
        };
        let dropoff = match verify(dropoff)? {
            Ok(s) => s,
            Err(status) => return Ok(status),
        };
        Ok(StopCheck::Ready {
            stops: Box::new(SelectedStops {
                graph_sha256: self.graph.fingerprint().to_owned(),
                pickup,
                dropoff,
            }),
        })
    }
}

/// Selection consumers can reuse the exact route and navigation types that
/// validate geocoded stops. A preview carries no authority to board a passenger.
pub use spector_routing::{navigation, RouteError, Router};
