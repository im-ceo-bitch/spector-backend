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
const MODES: [&str; 5] = ["taxi", "motorcar", "motor_vehicle", "vehicle", "access"];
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
fn access(tags: &Tags, direction: Option<Direction>) -> Option<bool> {
    // PSV can include taxis in local tagging practice. A PSV prohibition is
    // conservative unless taxi-specific permission has already applied; PSV
    // permission alone does not override a motorcar prohibition.
    for mode in MODES {
        if mode == "motorcar" && tag(tags, "psv").is_some_and(|v| !is_allowed(v)) {
            return Some(false);
        }
        if let Some(d) = direction {
            let suffix = match d {
                Direction::Forward => "forward",
                Direction::Reverse => "backward",
            };
            if let Some(value) = tag(tags, &format!("{mode}:{suffix}")) {
                return Some(is_allowed(value));
            }
        }
        if let Some(value) = tag(tags, mode) {
            return Some(is_allowed(value));
        }
    }
    None
}
fn conditional(tags: &Tags) -> bool {
    tags.keys().any(|key| {
        let mut p = key.split(':');
        let root = p.next().unwrap_or("");
        p.any(|i| i == "conditional" || i == "lanes")
            && (MODES.contains(&root) || root == "oneway" || root == "maxspeed" || root == "psv")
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
    let suffix = match direction {
        Direction::Forward => "forward",
        Direction::Reverse => "backward",
    };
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
