//! Sparse regional selection over OSM snapshot PBF. Keep upstream IDs intact.
//! Osmium performs output encoding; no custom PBF parser or writer.
use crate::regional::Bounds;
use anyhow::{ensure, Result};
use osmpbf::{BlobDecode, BlobReader, Element, RelMemberType};
use serde::Serialize;
use std::{
    collections::HashSet,
    fs::OpenOptions,
    io::{BufWriter, Write},
    path::Path,
};

#[derive(Debug, Serialize)]
pub struct Selection {
    pub nodes_inside: usize,
    pub requested_nodes: usize,
    pub requested_ways: usize,
    pub requested_relations: usize,
    pub requested_restrictions: usize,
    pub max_ids: usize,
}

fn add(set: &mut HashSet<i64>, id: i64, cap: usize) -> Result<()> {
    ensure!(id > 0, "nonpositive OSM snapshot ID");
    set.insert(id);
    ensure!(
        set.len() <= cap,
        "regional ID limit exceeded; choose a smaller region"
    );
    Ok(())
}

fn scan(path: &Path, mut visit: impl FnMut(Element<'_>) -> Result<()>) -> Result<()> {
    let mut header = false;
    let mut order = 0;
    for blob in BlobReader::from_path(path)? {
        match blob?.decode()? {
            BlobDecode::OsmHeader(h) => {
                ensure!(!header, "duplicate OSM header");
                ensure!(
                    h.required_features()
                        .iter()
                        .all(|v| matches!(v.as_str(), "OsmSchema-V0.6" | "DenseNodes")),
                    "unsupported OSM snapshot feature"
                );
                header = true;
            }
            BlobDecode::OsmData(block) => {
                ensure!(header, "OSM data before header");
                for e in block.elements() {
                    let rank = match &e {
                        Element::Node(_) | Element::DenseNode(_) => 0,
                        Element::Way(_) => 1,
                        Element::Relation(_) => 2,
                    };
                    ensure!(
                        rank >= order,
                        "PBF must be type-sorted: nodes, ways, relations"
                    );
                    order = rank;
                    visit(e)?;
                }
            }
            BlobDecode::Unknown(_) => {}
        }
    }
    ensure!(header, "missing OSM header");
    Ok(())
}

fn inside(b: Bounds, lon: f64, lat: f64) -> bool {
    lon >= b.west && lon <= b.east && lat >= b.south && lat <= b.north
}

/// First identify in-box nodes and ways touching those nodes, then add directly
/// related relations and complete the node/way members of turn restrictions.
/// Other relations may be incomplete at the boundary, reported by catalog QA.
/// Ways crossing the rectangle with *no* node inside are not guaranteed here.
pub fn select(path: &Path, bounds: Bounds, output: &Path, cap: usize) -> Result<Selection> {
    let b = bounds.validate()?;
    ensure!((1..=10_000_000).contains(&cap), "ID cap outside 1..10m");
    let mut core = HashSet::new();
    let mut nodes = HashSet::new();
    let mut ways = HashSet::new();
    let mut relations = HashSet::new();
    let mut restriction_ways = HashSet::new();
    let mut restrictions = 0usize;
    scan(path, |e| {
        match e {
            Element::Node(n) if inside(b, n.lon(), n.lat()) => {
                add(&mut core, n.id(), cap)?;
                add(&mut nodes, n.id(), cap)?;
            }
            Element::DenseNode(n) if inside(b, n.lon(), n.lat()) => {
                add(&mut core, n.id(), cap)?;
                add(&mut nodes, n.id(), cap)?;
            }
            Element::Way(w) if w.refs().any(|id| core.contains(&id)) => {
                add(&mut ways, w.id(), cap)?;
                for id in w.refs() {
                    add(&mut nodes, id, cap)?;
                }
            }
            Element::Relation(r) => {
                let touches = r.members().any(|m| match m.member_type {
                    RelMemberType::Node => core.contains(&m.member_id),
                    RelMemberType::Way => ways.contains(&m.member_id),
                    RelMemberType::Relation => false,
                });
                if touches {
                    add(&mut relations, r.id(), cap)?;
                    let restriction = r.tags().any(|(k, v)| {
                        k == "type" && (v == "restriction" || v.starts_with("restriction:"))
                    });
                    if restriction {
                        restrictions += 1;
                        for m in r.members() {
                            match m.member_type {
                                RelMemberType::Node => add(&mut nodes, m.member_id, cap)?,
                                RelMemberType::Way => add(&mut restriction_ways, m.member_id, cap)?,
                                RelMemberType::Relation => {} // audited, never fabricate missing members
                            }
                        }
                    }
                }
            }
            _ => {}
        }
        Ok(())
    })?;
    ensure!(
        !core.is_empty() && !ways.is_empty(),
        "empty regional node/way selection"
    );
    let inside_count = core.len();
    drop(core);
    // A separate pass gathers way nodes required by directly relevant turn
    // restrictions. Do not expand other relations or chase remote parent chains.
    if !restriction_ways.is_empty() {
        scan(path, |e| {
            if let Element::Way(w) = e {
                if restriction_ways.contains(&w.id()) {
                    add(&mut ways, w.id(), cap)?;
                    for id in w.refs() {
                        add(&mut nodes, id, cap)?;
                    }
                }
            }
            Ok(())
        })?;
    }
    ensure!(
        restriction_ways.iter().all(|id| ways.contains(id)),
        "source lacks a way referenced by a selected turn restriction"
    );
    let result = Selection {
        nodes_inside: inside_count,
        requested_nodes: nodes.len(),
        requested_ways: ways.len(),
        requested_relations: relations.len(),
        requested_restrictions: restrictions,
        max_ids: cap,
    };
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(output)?;
    let mut out = BufWriter::new(file);
    for (prefix, ids) in [('n', nodes), ('w', ways), ('r', relations)] {
        let mut sorted: Vec<_> = ids.into_iter().collect();
        sorted.sort_unstable();
        for id in sorted {
            writeln!(out, "{prefix}{id}")?;
        }
    }
    out.flush()?;
    out.get_ref().sync_all()?;
    Ok(result)
}
