//! Exact, release-scoped identity for map taps and search results.
//! Keep an object's own mapped address separate from nearby reverse hits.
use crate::{access::EntryKind, model::*, Engine};
use anyhow::{ensure, Result};
use serde::Serialize;
use spector_road_graph::model::Coordinate;

const MAX_ENTRANCES: usize = 12;

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "status", content = "card", rename_all = "snake_case")]
pub enum Selection {
    Found(Box<Card>),
    NotFound,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AddressEvidence {
    StreetAndNumber,
    NumberOnly,
    Partial,
    Missing,
}

#[derive(Debug, Clone, Serialize)]
pub struct Door {
    pub id: String,
    pub coordinate: Coordinate,
    pub kind: EntryKind,
}

#[derive(Debug, Clone, Serialize)]
pub struct Card {
    pub id: String,
    pub source: PlaceSource,
    pub label: String,
    pub category: Category,
    pub geometry_kind: GeometryKind,
    pub coordinate: Coordinate,
    pub anchor_distance_m: f64,
    pub address: Address,
    pub address_evidence: AddressEvidence,
    pub address_verified: bool,
    pub access_sha256: Option<String>,
    pub mapped_entrances: Vec<Door>,
    pub entrances_truncated: bool,
    pub stopping_permission_verified: bool,
    pub pedestrian_access_verified: bool,
}

fn valid_id(id: &str) -> bool {
    let Some((kind, suffix)) = id.split_once(':') else {
        return false;
    };
    match kind {
        "node" | "way" | "relation" => {
            suffix.len() <= 19
                && !suffix.starts_with('0')
                && suffix.bytes().all(|b| b.is_ascii_digit())
                && suffix.parse::<i64>().is_ok_and(|n| n > 0)
        }
        "overture" => {
            (1..=128).contains(&suffix.len())
                && suffix
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        }
        _ => false,
    }
}
/// Display only compact, numeric house identifiers. Free-form source values
/// can contain a whole address, an organisation name, or even a phone number.
pub fn valid_house_number(value: &str) -> bool {
    let digit = |c: char| matches!(c, '0'..='9' | '٠'..='٩' | '۰'..='۹');
    if value.len() > 32 || value.trim() != value || !value.chars().next().is_some_and(digit) {
        return false;
    }
    let mut digits = 0;
    let mut letters = 0;
    let mut separators = 0;
    for c in value.chars() {
        if digit(c) {
            digits += 1;
        } else if c.is_alphabetic()
            && matches!(c, 'a'..='z'|'A'..='Z'|'А'..='я'|'Ё'|'ё'|'Ў'|'ў'|'Қ'|'қ'|'Ғ'|'ғ'|'Ҳ'|'ҳ'|'ء'..='ي')
        {
            letters += 1;
        } else if matches!(c, '/' | '-' | ' ') {
            separators += 1;
        } else {
            return false;
        }
    }
    digits <= 7
        && letters <= 3
        && separators <= 2
        && value
            .chars()
            .last()
            .is_some_and(|c| digit(c) || c.is_alphabetic())
}

fn evidence(a: &Address) -> AddressEvidence {
    let usable = |v: &Option<String>| v.as_ref().is_some_and(|s| !s.trim().is_empty());
    match (usable(&a.street), usable(&a.building_number)) {
        (true, true) => AddressEvidence::StreetAndNumber,
        (_, true) => AddressEvidence::NumberOnly,
        _ if a.values().any(|v| !v.trim().is_empty()) => AddressEvidence::Partial,
        _ => AddressEvidence::Missing,
    }
}

impl Engine<'_> {
    fn mapped_doors(&self, id: &str) -> (Vec<Door>, bool) {
        let mut doors = Vec::new();
        let Some(index) = self.access.as_ref() else {
            return (doors, false);
        };
        let sites = &index.data().sites;
        let Ok(i) = sites.binary_search_by(|s| s.place_id.as_str().cmp(id)) else {
            return (doors, false);
        };
        // AccessIndex has already validated the exact site → entrance links.
        // Never borrow entries from neighbouring buildings or infer road access.
        for node in &sites[i].entrances {
            if let Some(e) = index.entry(*node) {
                if e.kind == EntryKind::TaxiStand || self.check_point(e.coordinate).is_err() {
                    continue;
                }
                doors.push(Door {
                    id: format!("node:{}", e.osm_id),
                    kind: e.kind,
                    coordinate: e.coordinate,
                });
            }
        }
        doors.sort_unstable_by(|a, b| {
            (a.kind != EntryKind::MainEntrance, &a.id)
                .cmp(&(b.kind != EntryKind::MainEntrance, &b.id))
        });
        let truncated = doors.len() > MAX_ENTRANCES;
        doors.truncate(MAX_ENTRANCES);
        (doors, truncated)
    }

    pub(crate) fn card_selection(&self, req: &ReverseRequest) -> Result<Option<Selection>> {
        let Some(id) = req.selected_place_id.as_deref() else {
            return Ok(None);
        };
        ensure!(
            self.artifact.region_policy.is_some(),
            "selection requires a regional release"
        );
        ensure!(valid_id(id), "invalid selected place id");
        let Some(i) = self.index_of(id) else {
            return Ok(Some(Selection::NotFound));
        };
        let p = self.place(i);
        let distance = req.coordinate.distance_m(p.coordinate);
        if self.check_point(p.coordinate).is_err() || distance > req.radius_m {
            return Ok(Some(Selection::NotFound));
        }
        let (mapped_entrances, entrances_truncated) = self.mapped_doors(id);
        let mut address = p.address.clone();
        address.unit = None;
        // Mirror the map's display policy before deriving a label or certainty.
        address.building_number = address.building_number.filter(|n| valid_house_number(n));
        let label = if p.name.is_none()
            && p.name_ar.is_none()
            && p.name_en.is_none()
            && p.names_by_locale.is_empty()
            && p.aliases.is_empty()
        {
            let mut public = p.clone();
            public.address = address.clone();
            public.label_for_locale(req.language.locale())
        } else {
            p.label_for_locale(req.language.locale())
        };
        let card = Card {
            id: p.id.clone(),
            source: self.source(i),
            label,
            category: p.category,
            geometry_kind: p.geometry_kind,
            coordinate: p.coordinate,
            anchor_distance_m: distance,
            address_evidence: evidence(&address),
            address,
            address_verified: false,
            access_sha256: self.access_sha256().map(str::to_owned),
            mapped_entrances,
            entrances_truncated,
            stopping_permission_verified: false,
            pedestrian_access_verified: false,
        };
        Ok(Some(Selection::Found(Box::new(card))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn namespace_and_identity_are_exact() {
        for id in ["node:1", "relation:210", "way:345", "overture:123-a_b"] {
            assert!(valid_id(id));
        }
        for id in [
            "1",
            "NODE:23",
            "way:+3",
            "node:0",
            "node:001",
            "way:1/2",
            "way: 5",
            "relation:-1",
            "overture:",
            "overture:abc:123",
            "way:9223372036854775808",
        ] {
            assert!(!valid_id(id));
        }
    }
    #[test]
    fn reject_free_form_house_numbers() {
        for invalid in ["Store No. 5", "Al Muruj", "123456789", "555-555-5555", ""] {
            assert!(!valid_house_number(invalid));
        }
        for ok in ["١٢", "12Б", "37a", "2/6"] {
            assert!(valid_house_number(ok));
        }
    }
    #[test]
    fn observed_address_fields_are_not_guesses() {
        let mut a = Address::default();
        assert_eq!(evidence(&a), AddressEvidence::Missing);
        a.city = Some("City".into());
        a.street = Some(" ".into());
        assert_eq!(evidence(&a), AddressEvidence::Partial);
        a.building_number = Some("2/6".into());
        assert_eq!(evidence(&a), AddressEvidence::NumberOnly);
        a.street = Some("Street".into());
        assert_eq!(evidence(&a), AddressEvidence::StreetAndNumber);
    }
}
