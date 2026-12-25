//! Review-only same-source duplicate evidence. Does not collapse addresses,
//! footprints, entrances, road nodes or upstream features.
use super::{category::tag, is_building, is_closed_way, names::normalize, source_ref, SourceRef};
use crate::model::{Provider, Record};
use anyhow::{ensure, Result};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

const MAX_INDEX_ENTRIES: usize = 350_000;

#[derive(Debug, Serialize)]
pub(super) struct DuplicateGroup {
    kind: &'static str,
    /// Raw address strings and node sequences remain in the source catalog.
    sources: Vec<SourceRef>,
    decision: &'static str,
}

#[derive(Default, Debug, Serialize)]
pub(super) struct DuplicateStats {
    pub structured_osm_address_records_indexed: usize,
    pub closed_osm_building_ways_indexed: usize,
    pub address_review_groups: usize,
    pub address_records_in_groups: usize,
    pub building_topology_review_groups: usize,
    pub building_ways_in_groups: usize,
}

#[derive(Default)]
pub(super) struct Index {
    addresses: BTreeMap<[u8; 32], Vec<SourceRef>>,
    buildings: BTreeMap<[u8; 32], Vec<SourceRef>>,
    stats: DuplicateStats,
}

fn digest(value: &impl Serialize) -> [u8; 32] {
    Sha256::digest(serde_json::to_vec(value).expect("serializable signature")).into()
}

fn address_signature(r: &Record) -> Option<[u8; 32]> {
    let normalized = |k| {
        tag(r, k)
            .filter(|s| s.len() <= 512)
            .map(normalize)
            .filter(|s| !s.is_empty())
    };
    let street = normalized("addr:street")?;
    let house = normalized("addr:housenumber")?;
    let postcode = normalized("addr:postcode")?;
    // Require the complete three-part key; missing apartment/unit info is not
    // proof of the same occupancy. Additional address fields remain distinct.
    let optional = [
        "addr:unit",
        "addr:floor",
        "addr:door",
        "addr:city",
        "addr:district",
        "addr:suburb",
        "addr:country",
        "addr:place",
        "addr:building",
        "addr:flats",
    ]
    .map(normalized);
    if postcode.len() != 5 || !postcode.bytes().all(|x| x.is_ascii_digit()) {
        return None;
    }
    Some(digest(&(street, house, postcode, optional)))
}

fn ring_signature(r: &Record) -> Option<[u8; 32]> {
    if !is_building(r) || !is_closed_way(r) || r.references.len() > super::MAX_POLYGON_NODES {
        return None;
    }
    let ring = &r.references[..r.references.len() - 1];
    if !ring.iter().all(|x| x.kind == "node") {
        return None;
    }
    let nodes: Vec<_> = ring.iter().map(|x| x.id.as_str()).collect();
    // Simple topology only: repeated interior node IDs need a proper geometry
    // review. Ignore cyclic start and winding but preserve adjacency.
    if nodes.iter().copied().collect::<BTreeSet<_>>().len() != nodes.len() {
        return None;
    }
    let (start, _) = nodes.iter().enumerate().min_by_key(|(_, id)| *id)?;
    let fwd: Vec<_> = (0..nodes.len())
        .map(|i| nodes[(start + i) % nodes.len()])
        .collect();
    let rev: Vec<_> = (0..nodes.len())
        .map(|i| nodes[(start + nodes.len() - i) % nodes.len()])
        .collect();
    Some(digest(&fwd.min(rev)))
}

impl Index {
    pub(super) fn add(&mut self, r: &Record) -> Result<()> {
        if let Some(key) = address_signature(r) {
            self.stats.structured_osm_address_records_indexed += 1;
            self.addresses
                .entry(key)
                .or_default()
                .push(source_ref(r, Provider::OpenStreetMap));
        }
        if let Some(key) = ring_signature(r) {
            self.stats.closed_osm_building_ways_indexed += 1;
            self.buildings
                .entry(key)
                .or_default()
                .push(source_ref(r, Provider::OpenStreetMap));
        }
        ensure!(
            self.stats.structured_osm_address_records_indexed
                + self.stats.closed_osm_building_ways_indexed
                <= MAX_INDEX_ENTRIES,
            "duplicate index entry budget exceeded; partition source catalog"
        );
        Ok(())
    }
    pub(super) fn finish(mut self) -> (DuplicateStats, Vec<DuplicateGroup>) {
        let mut groups = Vec::new();
        for sources in self.addresses.into_values().filter(|v| v.len() > 1) {
            self.stats.address_review_groups += 1;
            self.stats.address_records_in_groups += sources.len();
            groups.push(DuplicateGroup {
                kind: "same_structured_address",
                sources,
                decision: "review_only",
            });
        }
        for sources in self.buildings.into_values().filter(|v| v.len() > 1) {
            self.stats.building_topology_review_groups += 1;
            self.stats.building_ways_in_groups += sources.len();
            groups.push(DuplicateGroup {
                kind: "same_closed_building_node_ring",
                sources,
                decision: "review_only",
            });
        }
        (self.stats, groups)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Reference;
    fn way(id: &str, nodes: &[&str]) -> Record {
        Record{dataset:"osm".into(),kind:"way".into(),id:id.into(),version:Some(1),geometry:None,
            properties:serde_json::from_value(serde_json::json!({"building":"yes","addr:street":"شارع الأمام","addr:postcode":"12345","addr:housenumber":"١٢٣٤"})).unwrap(),
            references:nodes.iter().map(|id|Reference{kind:"node".into(),id:(*id).into(),role:None}).collect()}
    }
    #[test]
    fn winding_start_and_arabic_digits_do_not_hide_duplicate_candidates() {
        let a = way("1", &["10", "20", "30", "40", "10"]);
        let mut b = way("2", &["30", "20", "10", "40", "30"]);
        b.properties
            .insert("addr:housenumber".into(), serde_json::json!("1234"));
        assert_eq!(ring_signature(&a), ring_signature(&b));
        assert_eq!(address_signature(&a), address_signature(&b));
        let mut index = Index::default();
        index.add(&a).unwrap();
        index.add(&b).unwrap();
        let (stats, groups) = index.finish();
        assert_eq!(stats.address_review_groups, 1);
        assert_eq!(stats.building_topology_review_groups, 1);
        assert!(groups.iter().all(|g| g.decision == "review_only"));
    }
    #[test]
    fn distinct_ring_and_unit_not_collapsed() {
        let a = way("1", &["10", "20", "30", "40", "10"]);
        let mut b = way("2", &["10", "30", "20", "40", "10"]);
        b.properties
            .insert("addr:unit".into(), serde_json::json!("1"));
        assert_ne!(ring_signature(&a), ring_signature(&b));
        assert_ne!(address_signature(&a), address_signature(&b));
        b.properties.remove("addr:postcode");
        assert!(address_signature(&b).is_none());
    }
}
