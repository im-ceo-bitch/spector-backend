//! Conservative OSM taxi profile. Unknown access/conditional restrictions fail closed.
use crate::model::{Direction, RoadClass};
use serde_json::{Map, Value};
pub type Tags = Map<String, Value>;
pub fn tag<'a>(tags: &'a Tags, name: &str) -> Option<&'a str> {
    tags.get(name).and_then(Value::as_str)
}
/// Project mode-specific OSM tags before applying the same conservative rules.
/// Return true only for clearly taxi/PSV-only turn relations. Do not drop a
/// generic restriction just because a taxi exception is present.
pub(crate) fn motorcar_tags(t: &mut Tags) -> bool {
    let specific = t.keys().any(|k| {
        matches!(
            k.as_str(),
            "restriction:taxi"
                | "restriction:psv"
                | "restriction:taxi:conditional"
                | "restriction:psv:conditional"
        )
    });
    t.retain(|k, _| !k.split(':').any(|v| matches!(v, "taxi" | "psv")));
    if let Some(Value::String(exceptions)) = t.get_mut("except") {
        *exceptions = exceptions
            .split(';')
            .map(str::trim)
            .filter(|m| !matches!(*m, "taxi" | "psv"))
            .collect::<Vec<_>>()
            .join(";");
    }
    specific
        && !t
            .keys()
            .any(|k| k == "restriction" || k.starts_with("restriction:"))
}
const MODES: [&str; 6] = [
    "taxi",
    "psv",
    "motorcar",
    "motor_vehicle",
    "vehicle",
    "access",
];
const ONEWAY: [&str; 5] = [
    "oneway:taxi",
    "oneway:motorcar",
    "oneway:motor_vehicle",
    "oneway:vehicle",
    "oneway",
];

fn is_allowed(v: &str) -> bool {
    matches!(v, "yes" | "permissive" | "designated")
}
fn direction_name(direction: Direction) -> &'static str {
    match direction {
        Direction::Forward => "forward",
        Direction::Reverse => "backward",
    }
}
fn access(tags: &Tags, direction: Option<Direction>) -> Option<bool> {
    // motorcar_tags removes taxi and PSV rules for private cars. Direction
    // overrides the general value at the same mode, not a more specific mode.
    for mode in MODES {
        let value = direction
            .and_then(|d| tag(tags, &format!("{mode}:{}", direction_name(d))))
            .or_else(|| tag(tags, mode));
        if let Some(v) = value {
            // A PSV restriction applies unless explicitly overridden by taxi.
            // A PSV permission alone cannot lift a motorcar prohibition.
            if mode == "psv" && is_allowed(v) {
                continue;
            }
            return Some(is_allowed(v));
        }
    }
    None
}

/// Resolve once per way and direction, before the builder discards raw tags.
/// An applicable conditional charge is potentially payable: the graph has
/// no time-dependent toll model. It does not remove the road for normal use.
fn toll(tags: &Tags, direction: Direction) -> bool {
    let suffix = direction_name(direction);
    // Highest mode priority, then direction. Conflicting spellings at a tie
    // resolve conservatively in favour of the charge, independent of tag order.
    let mut best = (0, false, false);
    for (key, value) in tags {
        let mut parts = key.split(':');
        if parts.next() != Some("toll") {
            continue;
        }
        let mut mode = 0;
        let mut directed = false;
        let mut conditional = false;
        let applies = parts.all(|part| match part {
            p if p == suffix && !directed => {
                directed = true;
                true
            }
            "conditional" if !conditional => {
                conditional = true;
                true
            }
            p if mode == 0 => {
                mode = match p {
                    "taxi" => 5,
                    "psv" => 4,
                    "motorcar" => 3,
                    "motor_vehicle" => 2,
                    "vehicle" => 1,
                    _ => return false,
                };
                true
            }
            _ => false,
        });
        if applies {
            let charge = conditional || !matches!(value.as_str(), Some("no" | "false" | "0"));
            best = best.max((mode, directed, charge));
        }
    }
    best.2
}
fn conditional(tags: &Tags) -> bool {
    tags.keys().any(|key| {
        let mut p = key.split(':');
        let root = p.next().unwrap_or("");
        p.any(|i| i == "conditional" || i == "lanes")
            && (MODES.contains(&root) || root == "oneway" || root == "maxspeed")
    })
}
pub fn node_blocked(tags: &Tags) -> bool {
    // Even an access=yes barrier with conditional rules is conservatively excluded.
    if conditional(tags) {
        return true;
    }
    if let Some(v) = access(tags, None) {
        return !v;
    }
    tag(tags, "barrier")
        .is_some_and(|b| !matches!(b, "no" | "entrance" | "cattle_grid" | "toll_booth"))
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exclusion {
    Unsupported,
    Access,
    Conditional,
}
#[derive(Debug, Clone, Copy)]
pub struct WayPolicy {
    pub class: RoadClass,
    pub forward: bool,
    pub reverse: bool,
    pub toll_forward: bool,
    pub toll_reverse: bool,
    pub is_link: bool,
    pub roundabout: bool,
}
pub fn way_policy(tags: &Tags) -> Result<WayPolicy, Exclusion> {
    let highway = tag(tags, "highway").ok_or(Exclusion::Unsupported)?;
    let class = RoadClass::parse(highway).ok_or(Exclusion::Unsupported)?;
    if tag(tags, "area") == Some("yes")
        || tag(tags, "construction").is_some_and(|v| v != "no")
        || tag(tags, "proposed").is_some_and(|v| v != "no")
        || tag(tags, "impassable").is_some_and(|v| v != "no")
        || matches!(
            tag(tags, "service"),
            Some("emergency_access" | "driveway" | "drive-through" | "parking_aisle")
        )
        || tag(tags, "ford").is_some_and(|v| v != "no")
    {
        return Err(Exclusion::Access);
    }
    if conditional(tags) {
        return Err(Exclusion::Conditional);
    }
    let roundabout = tag(tags, "junction") == Some("roundabout");
    let is_link = highway.ends_with("_link");
    let explicit = ONEWAY.iter().find_map(|key| tag(tags, key));
    let (mut forward, mut reverse) = match explicit {
        Some("yes" | "1" | "true") => (true, false),
        Some("-1") => (false, true),
        Some("no" | "0" | "false") => (true, true),
        Some(_) => return Err(Exclusion::Conditional), // reversible/alternating/unknown
        None if roundabout || highway == "motorway" || highway == "motorway_link" => (true, false),
        None => (true, true),
    };
    forward &= access(tags, Some(Direction::Forward)).unwrap_or(true);
    reverse &= access(tags, Some(Direction::Reverse)).unwrap_or(true);
    if !forward && !reverse {
        return Err(Exclusion::Access);
    }
    Ok(WayPolicy {
        class,
        forward,
        reverse,
        toll_forward: toll(tags, Direction::Forward),
        toll_reverse: toll(tags, Direction::Reverse),
        is_link,
        roundabout,
    })
}
fn parse_speed(v: &str) -> Option<f64> {
    let v = v.trim();
    let kmh = if let Some(mph) = v.strip_suffix(" mph") {
        mph.trim().parse::<f64>().ok()? * 1.609_344
    } else {
        v.strip_suffix(" km/h").unwrap_or(v).trim().parse().ok()?
    };
    (kmh.is_finite() && (1.0..=250.0).contains(&kmh)).then_some(kmh)
}
pub fn speed(tags: &Tags, direction: Direction) -> Option<f64> {
    let suffix = direction_name(direction);
    // Explicit mode-specific limits override general limits; an unparsed value remains unknown.
    for key in [
        "maxspeed:taxi",
        "maxspeed:motorcar",
        "maxspeed:motor_vehicle",
        "maxspeed",
    ] {
        if let Some(v) = tag(tags, &format!("{key}:{suffix}")).or_else(|| tag(tags, key)) {
            return parse_speed(v);
        }
    }
    None
}
pub fn flag(tags: &Tags, name: &str) -> bool {
    tag(tags, name).is_some_and(|v| !matches!(v, "no" | "false" | "0"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn road(fields: Value, private_car: bool) -> Result<WayPolicy, Exclusion> {
        let Value::Object(mut tags) = fields else {
            unreachable!()
        };
        tags.insert("highway".into(), json!("residential"));
        if private_car {
            motorcar_tags(&mut tags);
        }
        way_policy(&tags)
    }

    #[test]
    fn directed_psv_prohibition_precedes_motorcar_but_not_taxi() {
        for (tags, allowed) in [
            (json!({"psv:forward":"no"}), (false, true)),
            (
                json!({"psv:backward":"private", "motorcar":"yes"}),
                (true, false),
            ),
            (json!({"psv":"no", "psv:forward":"yes"}), (true, false)),
            (
                json!({"psv:forward":"no", "taxi:forward":"yes"}),
                (true, true),
            ),
            (
                json!({"psv:forward":"no", "taxi":"designated"}),
                (true, true),
            ),
            (json!({"psv":"no", "taxi:backward":"yes"}), (false, true)),
            (
                json!({"taxi":"yes", "taxi:forward":"no", "psv":"yes"}),
                (false, true),
            ),
        ] {
            let taxi = road(tags.clone(), false).unwrap();
            assert_eq!((taxi.forward, taxi.reverse), allowed, "{tags}");
            let car = road(tags.clone(), true).unwrap();
            assert!(car.forward && car.reverse, "{tags}");
        }
        for tags in [
            json!({"psv:forward":"yes", "motorcar":"no"}),
            json!({"psv:forward":"no", "oneway":"yes"}),
            json!({"psv:backward":"no", "oneway":"-1"}),
        ] {
            assert_eq!(road(tags, false).unwrap_err(), Exclusion::Access);
        }
        let timed = json!({"psv:forward:conditional":"no @ (Mo-Fr 07:00-10:00)"});
        assert_eq!(
            road(timed.clone(), false).unwrap_err(),
            Exclusion::Conditional
        );
        assert!(road(timed, true).is_ok());
    }

    #[test]
    fn directional_toll_and_vehicle_exceptions_are_mode_local() {
        for (tags, taxi, car) in [
            (json!({"toll:forward":"yes"}), (true, false), (true, false)),
            (
                json!({"toll":"yes", "toll:backward":"no"}),
                (true, false),
                (true, false),
            ),
            (json!({"toll:motorcar":"yes"}), (true, true), (true, true)),
            (
                json!({"toll:motor_vehicle":"yes", "toll:motorcar":"no"}),
                (false, false),
                (false, false),
            ),
            (
                json!({"toll:vehicle":"yes", "toll:taxi":"no"}),
                (false, false),
                (true, true),
            ),
            (
                json!({"toll:psv:backward":"yes"}),
                (false, true),
                (false, false),
            ),
            (
                json!({"toll:forward:motorcar":"yes", "toll:taxi:forward":"no"}),
                (false, false),
                (true, false),
            ),
            (
                json!({"toll:motorcar:backward":"no", "toll:backward:motorcar":"yes"}),
                (false, true),
                (false, true),
            ),
            (
                json!({"toll:hgv":"yes", "toll:bicycle":"yes"}),
                (false, false),
                (false, false),
            ),
            (
                json!({"toll:taxi:forward:conditional":"yes @ (Mo-Fr)"}),
                (true, false),
                (false, false),
            ),
        ] {
            for (private_car, expected) in [(false, taxi), (true, car)] {
                let p = road(tags.clone(), private_car).unwrap();
                assert!(p.forward && p.reverse);
                assert_eq!((p.toll_forward, p.toll_reverse), expected, "{tags}");
            }
        }
    }
}
