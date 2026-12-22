//! Normalize OSM restrictions; quarantine member ways for unsupported semantics.
use crate::policy::tag;
use spector_map_data::model::Record;

#[derive(Debug)]
pub struct Rule {
    pub via: i64,
    pub from: Vec<i64>,
    pub to: Vec<i64>,
    pub only: bool,
    pub uturn_same_way: bool,
}
pub enum Decision {
    Ignore,
    Rule(Rule),
    Quarantine(Vec<i64>),
}
pub fn decide(r: &Record) -> Decision {
    let t = &r.properties;
    // Vehicle-specific restriction takes precedence over generic.
    let value = [
        "restriction:taxi",
        "restriction:motorcar",
        "restriction:motor_vehicle",
        "restriction:vehicle",
        "restriction",
    ]
    .iter()
    .find_map(|k| tag(t, k));
    let relevant_conditional = t.keys().any(|k| {
        matches!(
            k.as_str(),
            "restriction:conditional"
                | "restriction:taxi:conditional"
                | "restriction:motorcar:conditional"
                | "restriction:motor_vehicle:conditional"
                | "restriction:vehicle:conditional"
        )
    });
    let excepted = tag(t, "except").is_some_and(|v| {
        v.split(';')
            .map(str::trim)
            .any(|v| matches!(v, "taxi" | "motorcar" | "motor_vehicle" | "vehicle"))
    });
    // A generic except cannot override a specifically tagged taxi restriction.
    if excepted
        && !relevant_conditional
        && tag(t, "restriction:taxi").is_none()
        && tag(t, "restriction:motorcar").is_none()
        && tag(t, "restriction:motor_vehicle").is_none()
        && tag(t, "restriction:vehicle").is_none()
    {
        return Decision::Ignore;
    }
    let ways: Vec<i64> = r
        .references
        .iter()
        .filter(|m| m.kind == "way")
        .filter_map(|m| m.id.parse().ok())
        .collect();
    let quarantine = || Decision::Quarantine(ways.clone());
    if relevant_conditional
        || (tag(t, "restriction:taxi").is_none()
            && t.keys()
                .any(|k| k == "restriction:psv" || k == "restriction:psv:conditional"))
    {
        return quarantine();
    }
    if value.is_none() {
        // A clearly other-mode-only relation does not apply to taxis; a malformed
        // generic relation has unknown semantics and should not be ignored.
        if t.keys().any(|k| {
            matches!(
                k.as_str(),
                "restriction:hgv"
                    | "restriction:bus"
                    | "restriction:bicycle"
                    | "restriction:motorcycle"
                    | "restriction:foot"
                    | "restriction:hgv:conditional"
                    | "restriction:bus:conditional"
                    | "restriction:bicycle:conditional"
                    | "restriction:motorcycle:conditional"
            )
        }) {
            return Decision::Ignore;
        }
        return quarantine();
    }
    let value = value.unwrap_or("");
    let only = match value {
        "only_right_turn" | "only_left_turn" | "only_straight_on" | "only_u_turn" => true,
        "no_right_turn" | "no_left_turn" | "no_straight_on" | "no_u_turn" | "no_entry"
        | "no_exit" => false,
        _ => return quarantine(),
    };
    let mut from = Vec::new();
    let mut to = Vec::new();
    let mut via = Vec::new();
    for m in &r.references {
        let Ok(id) = m.id.parse::<i64>() else {
            return quarantine();
        };
        match (m.role.as_deref(), m.kind.as_str()) {
            (Some("from"), "way") => from.push(id),
            (Some("to"), "way") => to.push(id),
            (Some("via"), "node") => via.push(id),
            _ => return quarantine(), // includes via-way and malformed member types
        }
    }
    from.sort_unstable();
    from.dedup();
    to.sort_unstable();
    to.dedup();
    if via.len() != 1
        || from.is_empty()
        || to.is_empty()
        || (from.len() != 1 && value != "no_entry")
        || (to.len() != 1 && value != "no_exit")
    {
        return quarantine();
    }
    let shared = from.iter().any(|id| to.contains(id));
    let uturn = matches!(value, "no_u_turn" | "only_u_turn");
    if shared && !uturn {
        return quarantine();
    }
    Decision::Rule(Rule {
        via: via[0],
        from,
        to,
        only,
        uturn_same_way: shared && uturn,
    })
}
