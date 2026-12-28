use super::*;
use spector_road_graph::model::RoadClass;

#[derive(Debug, Clone, Serialize)]
pub struct Endpoint {
    pub edge_id: u32,
    pub road_class: RoadClass,
    pub side: &'static str,
    pub review: &'static str,
    pub stopping_verified: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Maneuver {
    pub at_m: f64,
    pub kind: &'static str,
    pub road: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Alternative {
    pub geometry: Vec<Position>,
    pub distance_m: f64,
    pub duration_s: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Plan {
    pub geometry: Vec<Position>,
    pub distance_m: f64,
    pub duration_s: f64,
    pub origin_offset_m: f64,
    pub destination_offset_m: f64,
    pub pickup: Endpoint,
    pub dropoff: Endpoint,
    pub maneuvers: Vec<Maneuver>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alternative: Option<Alternative>,
    pub time_model: &'static str,
}

fn road(s: &RouteSegment) -> String {
    s.name
        .as_ref()
        .or(s.name_ar.as_ref())
        .or(s.name_en.as_ref())
        .or(s.road_ref.as_ref())
        .cloned()
        .unwrap_or_default()
}

fn endpoint(router: &Router<'_>, requested: Coordinate, snap: &Snap) -> Endpoint {
    let e = router.edge(snap.edge_id);
    let direction = router.node(e.from).bearing_deg(router.node(e.to));
    let lateral = (snap.coordinate.bearing_deg(requested) - direction)
        .to_radians()
        .sin()
        * snap.distance_m;
    let side = if router.endpoint(snap).is_some() || lateral.abs() < 2.0 {
        "unknown"
    } else if lateral < 0. {
        "left"
    } else {
        "right"
    };
    // These two pilots drive on the right. A projected offset is neither a
    // pedestrian path nor independent evidence that a curb is accessible.
    let review = if e.bridge
        || e.tunnel
        || e.link
        || e.roundabout
        || matches!(e.class, RoadClass::Motorway | RoadClass::Trunk)
    {
        "restricted_road"
    } else if snap.distance_m > 35. {
        "far"
    } else if side == "left" {
        "check_side"
    } else {
        "unverified"
    };
    Endpoint {
        edge_id: snap.edge_id,
        road_class: e.class,
        side,
        review,
        stopping_verified: false,
    }
}

fn turn(delta: f64) -> &'static str {
    match (delta.abs(), delta.is_sign_positive()) {
        (a, _) if a < 20.0 => "straight",
        (a, true) if a < 50.0 => "slight_right",
        (a, false) if a < 50.0 => "slight_left",
        (a, true) if a <= 125.0 => "right",
        (a, false) if a <= 125.0 => "left",
        (_, true) => "sharp_right",
        (_, false) => "sharp_left",
    }
}

// A link can start tangent to the carriageway. Sample along the same
// signed route through the next few shape points, up to the first exit
// from this link group. Never infer a lane, exit number or road sign.
fn link_delta(a: &RouteSegment, tail: &[RouteSegment], router: &Router<'_>) -> f64 {
    let mut distance = 0.;
    let mut end = tail[0].to;
    for s in tail.iter().take(12) {
        if !router.edge(s.edge_id).link || s.roundabout {
            break;
        }
        end = s.to;
        distance += s.distance_m;
        if distance >= 50.0 {
            break;
        }
    }
    (tail[0].from.bearing_deg(end) - a.from.bearing_deg(a.to) + 180.).rem_euclid(360.) - 180.
}

fn junction(
    a: &RouteSegment,
    b: &RouteSegment,
    choice: bool,
    ramp: Option<f64>,
) -> Option<&'static str> {
    if a.roundabout != b.roundabout {
        return Some(if b.roundabout {
            "roundabout"
        } else {
            "exit_roundabout"
        });
    }
    if a.roundabout {
        return None;
    }
    let delta =
        (b.from.bearing_deg(b.to) - a.from.bearing_deg(a.to) + 180.).rem_euclid(360.) - 180.;
    let changed = a.osm_way != b.osm_way && road(a) != road(b);
    if let Some(sweep) = ramp {
        if choice || sweep.abs() >= 20. {
            // A shallow fork is a decision even when both branches have
            // the same road name. Avoid overcalling a long curved ramp.
            return Some(if delta.abs() >= 20. {
                turn(delta)
            } else if sweep >= 5. {
                "slight_right"
            } else if sweep <= -5. {
                "slight_left"
            } else {
                "straight"
            });
        }
    }
    // Preserve forced turns into another street even with no legal
    // alternative. Never treat an ordinary bend as such a choice.
    if !choice && !(changed && delta.abs() >= 45.) {
        return None;
    }
    if delta.abs() < 20. && (!changed || road(b).is_empty()) {
        return None;
    }
    if !changed && delta.abs() < 40. {
        return None;
    }
    Some(turn(delta))
}

impl Plan {
    pub(super) fn build(
        router: &Router<'_>,
        r: &Route,
        alt: Option<&Route>,
        mut path_state: u32,
    ) -> Result<Self, RouteError> {
        let Some(first) = r.segments.first() else {
            return Err(RouteError::NoRoute);
        };
        let mut maneuvers = vec![Maneuver {
            at_m: 0.,
            kind: "depart",
            road: road(first),
        }];
        let mut at_m = 0.;
        for (index, pair) in r.segments.windows(2).enumerate() {
            let (a, b) = (&pair[0], &pair[1]);
            at_m += a.distance_m;
            path_state = router
                .graph
                .advance_restrictions(path_state, a.edge_id)
                .ok_or(RouteError::Invariant("invalid maneuver history"))?;
            if !router.graph.turn_allowed(a.edge_id, b.edge_id)
                || router
                    .graph
                    .advance_restrictions(path_state, b.edge_id)
                    .is_none()
            {
                return Err(RouteError::Invariant("invalid turn in navigation plan"));
            }
            let choice = router
                .graph
                .outgoing(router.edge(a.edge_id).to)
                .map_err(RouteError::Spatial)?
                .any(|(id, _)| {
                    id != b.edge_id
                        && router.allowed(Some(a.edge_id), id, RouteOptions::default())
                        && router.graph.advance_restrictions(path_state, id).is_some()
                });
            let ramp = (!router.edge(a.edge_id).link && router.edge(b.edge_id).link)
                .then(|| link_delta(a, &r.segments[index + 1..], router));
            if let Some(kind) = junction(a, b, choice, ramp) {
                maneuvers.push(Maneuver {
                    at_m,
                    kind,
                    road: road(b),
                });
            }
        }
        maneuvers.push(Maneuver {
            at_m: r.distance_m,
            kind: "arrive",
            road: String::new(),
        });
        Ok(Self {
            geometry: r.geometry.iter().copied().map(pos).collect(),
            distance_m: r.distance_m,
            duration_s: r.baseline_duration_s,
            origin_offset_m: r.origin_snap.distance_m,
            destination_offset_m: r.destination_snap.distance_m,
            pickup: endpoint(router, r.requested_origin, &r.origin_snap),
            dropoff: endpoint(router, r.requested_destination, &r.destination_snap),
            maneuvers,
            alternative: alt.map(|a| Alternative {
                geometry: a.geometry.iter().copied().map(pos).collect(),
                distance_m: a.distance_m,
                duration_s: a.baseline_duration_s,
            }),
            time_model: "static",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn signed_turns() {
        assert_eq!(turn(0.), "straight");
        assert_eq!(turn(-60.), "left");
        assert_eq!(turn(145.), "sharp_right");
    }
}
