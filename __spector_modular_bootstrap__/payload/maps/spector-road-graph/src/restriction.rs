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
#[derive(Debug)]
pub struct ViaRule {
    pub from: i64,
    pub via: Vec<i64>,
    pub to: i64,
    pub only: bool,
}
pub enum Decision {
    Ignore,
    Rule(Rule),
    Via(ViaRule),
    Quarantine { ways: Vec<i64>, nodes: Vec<i64> },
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
    let quarantine = || {
        // Missing role/member cardinality means the entire known junction is
        // untrustworthy. Localize node-only relations instead of aborting a
        // whole region or silently allowing an unknown turn.
        let complete = r
            .references
            .iter()
            .any(|m| m.kind == "way" && m.role.as_deref() == Some("from"))
            && r.references
                .iter()
                .any(|m| m.kind == "way" && m.role.as_deref() == Some("to"));
        let nodes = if complete {
            Vec::new()
        } else {
            r.references
                .iter()
                .filter(|m| m.kind == "node")
                .filter_map(|m| m.id.parse().ok())
                .collect()
        };
        Decision::Quarantine {
            ways: ways.clone(),
            nodes,
        }
    };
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
    if r.references
        .iter()
        .any(|m| m.kind == "way" && m.role.as_deref() == Some("via"))
    {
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
                (Some("via"), "way") => via.push(id),
                _ => return quarantine(),
            }
        }
        if from.len() != 1
            || to.len() != 1
            || via.is_empty()
            || via.len() > 16
            || via.iter().any(|id| *id == from[0] || *id == to[0])
            || via.iter().enumerate().any(|(i, id)| via[..i].contains(id))
        {
            return quarantine();
        }
        return Decision::Via(ViaRule {
            from: from[0],
            via,
            to: to[0],
            only,
        });
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use spector_map_data::model::Reference;
    fn rel(r: Vec<Reference>) -> Record {
        Record {
            dataset: "osm".into(),
            kind: "relation".into(),
            id: "99".into(),
            version: Some(1),
            geometry: None,
            properties: serde_json::from_value(
                serde_json::json!({"type":"restriction","restriction":"no_left_turn"}),
            )
            .unwrap(),
            references: r,
        }
    }
    fn member(kind: &str, role: &str, id: &str) -> Reference {
        Reference {
            kind: kind.into(),
            role: Some(role.into()),
            id: id.into(),
        }
    }
    #[test]
    fn malformed_via_node_only_is_localized() {
        let relation = rel(vec![member("node", "via", "101")]);
        match decide(&relation) {
            Decision::Quarantine { ways, nodes } => {
                assert!(ways.is_empty());
                assert_eq!(nodes, vec![101]);
            }
            _ => panic!("malformed restrictions must not be ignored"),
        }
    }
    #[test]
    fn via_way_member_order_and_conditional_quarantine() {
        let mut relation = rel(vec![
            member("way", "to", "40"),
            member("way", "via", "20"),
            member("way", "from", "10"),
            member("way", "via", "30"),
        ]);
        match decide(&relation) {
            Decision::Via(rule) => {
                assert_eq!(rule.from, 10);
                assert_eq!(rule.via, vec![20, 30]);
                assert_eq!(rule.to, 40);
            }
            _ => panic!("valid via-way must be parsed"),
        }
        relation.properties.insert(
            "restriction:conditional".into(),
            serde_json::json!("no_left_turn @ (Mo-Fr 07:00-09:00)"),
        );
        assert!(matches!(decide(&relation), Decision::Quarantine { .. }));
    }
}
