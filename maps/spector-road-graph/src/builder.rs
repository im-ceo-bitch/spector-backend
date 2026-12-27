//! Build an OSM road graph from a pinned, verified Block 02 snapshot.
use crate::{
    model::{
        Artifact, BuildLimits, Coordinate, Direction, Edge, ForbiddenTurn, GraphStats, Node,
        PathRestriction, Provenance, GRAPH_SCHEMA,
    },
    policy::{self, Exclusion, Tags, WayPolicy},
    region::{RegionContext, RegionPolicy, INTERNATIONAL_SCHEMA},
    restriction::{self, Decision, Rule, ViaRule},
};
use anyhow::{bail, ensure, Context, Result};
use petgraph::unionfind::UnionFind;
use spector_map_data::{
    model::{Provider, Record},
    Snapshot,
};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

struct RawNode {
    node: Node,
    blocked: bool,
}
struct Road {
    refs: Vec<i64>,
    tags: Tags,
    policy: WayPolicy,
}
struct Builder {
    region: RegionContext,
    limits: BuildLimits,
    stats: GraphStats,
    raw_nodes: HashMap<i64, RawNode>,
    roads: BTreeMap<i64, Road>,
    rules: Vec<Rule>,
    quarantine: BTreeSet<i64>,
    quarantine_nodes: BTreeSet<i64>,
    via_rules: Vec<ViaRule>,
    source_refs: usize,
}
impl Builder {
    fn new(limits: BuildLimits, region: RegionContext) -> Self {
        Self {
            region,
            limits,
            stats: GraphStats::default(),
            raw_nodes: HashMap::new(),
            roads: BTreeMap::new(),
            rules: Vec::new(),
            quarantine: BTreeSet::new(),
            quarantine_nodes: BTreeSet::new(),
            via_rules: Vec::new(),
            source_refs: 0,
        }
    }
    fn add(&mut self, mut r: Record) -> Result<()> {
        if self.region.motorcar() {
            let other_mode_only = policy::motorcar_tags(&mut r.properties);
            if r.kind == "relation" && other_mode_only {
                self.stats.restriction_relations += 1;
                self.stats.ignored_mode_restrictions += 1;
                return Ok(());
            }
        }
        match r.kind.as_str() {
            "node" => {
                self.stats.source_nodes += 1;
                ensure!(
                    self.raw_nodes.len() < self.limits.max_source_nodes,
                    "source-node budget exceeded; use a smaller regional extract"
                );
                let id: i64 = r.id.parse()?;
                let p = r
                    .geometry
                    .as_ref()
                    .and_then(|g| g.get("coordinates"))
                    .and_then(|v| v.as_array())
                    .context("OSM node coordinates missing")?;
                ensure!(p.len() >= 2, "OSM node coordinates malformed");
                let coordinate = Coordinate::new(
                    p[0].as_f64().context("invalid longitude")?,
                    p[1].as_f64().context("invalid latitude")?,
                )?;
                let raw = RawNode {
                    node: Node {
                        osm_id: id,
                        coordinate,
                        traffic_signal: policy::tag(&r.properties, "highway")
                            == Some("traffic_signals"),
                    },
                    blocked: policy::node_blocked(&r.properties),
                };
                ensure!(
                    self.raw_nodes.insert(id, raw).is_none(),
                    "duplicate OSM node"
                );
            }
            "way" => {
                self.stats.source_ways += 1;
                if !r.properties.contains_key("highway") {
                    return Ok(());
                }
                let p = match policy::way_policy(&r.properties) {
                    Ok(p) => p,
                    Err(e) => {
                        match e {
                            Exclusion::Access => self.stats.excluded_access += 1,
                            Exclusion::Conditional => self.stats.excluded_conditional += 1,
                            Exclusion::Unsupported => self.stats.excluded_unsupported_road += 1,
                        }
                        return Ok(());
                    }
                };
                ensure!(
                    self.roads.len() < self.limits.max_ways,
                    "road-way budget exceeded"
                );
                self.stats.road_candidates += 1;
                self.count_refs(r.references.len())?;
                let id = r.id.parse()?;
                let refs = r
                    .references
                    .iter()
                    .map(|v| {
                        ensure!(v.kind == "node", "OSM way has invalid node member");
                        Ok(v.id.parse::<i64>()?)
                    })
                    .collect::<Result<Vec<_>>>()?;
                ensure!(
                    self.roads
                        .insert(
                            id,
                            Road {
                                refs,
                                tags: retained_tags(r.properties),
                                policy: p
                            }
                        )
                        .is_none(),
                    "duplicate OSM way"
                );
            }
            "relation" => {
                let ty = policy::tag(&r.properties, "type").unwrap_or("");
                if ty != "restriction" && !ty.starts_with("restriction:") {
                    return Ok(());
                }
                self.stats.restriction_relations += 1;
                self.count_refs(r.references.len())?;
                ensure!(
                    self.stats.restriction_relations <= self.limits.max_ways as u64,
                    "restriction budget exceeded"
                );
                if r.references
                    .iter()
                    .any(|m| m.kind == "way" && m.role.as_deref() == Some("via"))
                {
                    self.stats.via_way_relations += 1;
                }
                match restriction::decide(&r) {
                    Decision::Ignore => self.stats.ignored_mode_restrictions += 1,
                    Decision::Rule(rule) => self.rules.push(rule),
                    Decision::Via(rule) => {
                        ensure!(
                            self.via_rules.len() < crate::path_rules::MAX_VIA_RULES,
                            "via-way relation budget exceeded"
                        );
                        self.via_rules.push(rule);
                    }
                    Decision::Quarantine { ways, nodes } => {
                        ensure!(
                            !ways.is_empty() || !nodes.is_empty(),
                            "cannot safely localize unsupported restriction {}",
                            r.id
                        );
                        self.stats.quarantined_restrictions += 1;
                        self.quarantine.extend(ways);
                        self.quarantine_nodes.extend(nodes);
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }
    fn count_refs(&mut self, n: usize) -> Result<()> {
        self.source_refs = self
            .source_refs
            .checked_add(n)
            .context("source refs overflow")?;
        ensure!(
            self.source_refs <= self.limits.max_source_refs,
            "road-reference budget exceeded"
        );
        Ok(())
    }
    fn finish(mut self, source: Provenance) -> Result<Artifact> {
        // A rule with a malformed junction on an eligible road is not safe to ignore.
        let mut valid = Vec::new();
        for rule in self.rules.drain(..) {
            let bad = !self.raw_nodes.contains_key(&rule.via)
                || rule.from.iter().chain(&rule.to).any(|id| {
                    self.roads
                        .get(id)
                        .is_some_and(|w| !w.refs.contains(&rule.via))
                });
            if bad {
                self.stats.unresolved_restrictions += 1;
                self.quarantine
                    .extend(rule.from.iter().chain(&rule.to).copied());
            } else {
                valid.push(rule);
            }
        }

        // Compile via-way candidates before emitting any edges. A failed or
        // ambiguous via chain quarantines its member ways. Iterate to a fixed
        // point because quarantining one rule may invalidate another only path.
        self.stats.quarantined_junctions = self.quarantine_nodes.len() as u64;
        for id in &self.quarantine_nodes {
            if let Some(node) = self.raw_nodes.get_mut(id) {
                node.blocked = true;
            }
        }
        let mut pending = std::mem::take(&mut self.via_rules);
        let mut passes = 0;
        let paths = loop {
            passes += 1;
            ensure!(
                passes <= crate::path_rules::MAX_QUARANTINE_PASSES,
                "via-way quarantine propagation budget exceeded"
            );
            let mut compiled = Vec::new();
            let mut next = Vec::new();
            let mut changed = false;
            for rule in pending {
                if let Some(keys) = compile_via(
                    &rule,
                    &self.roads,
                    &self.raw_nodes,
                    &self.quarantine,
                    &self.region,
                ) {
                    compiled.push((rule.only, keys));
                    next.push(rule);
                } else {
                    self.stats.quarantined_restrictions += 1;
                    self.quarantine.extend(
                        std::iter::once(rule.from)
                            .chain(rule.via.iter().copied())
                            .chain(std::iter::once(rule.to)),
                    );
                    changed = true;
                }
            }
            if !changed {
                break compiled;
            }
            pending = next;
        };
        self.stats.compiled_via_way_relations = paths.len() as u64;
        let mut nodes = Vec::new();
        let mut indices = HashMap::new();
        let mut edges = Vec::new();
        for (id, road) in self.roads {
            if self.quarantine.contains(&id) {
                self.stats.quarantined_ways += 1;
                continue;
            }
            if road.refs.len() < 2 || road.refs.iter().any(|id| !self.raw_nodes.contains_key(id)) {
                self.stats.excluded_missing_nodes += 1;
                continue; // no phantom connections across absent nodes
            }
            if road.refs.iter().any(|id| {
                !self
                    .region
                    .graph_contains(self.raw_nodes[id].node.coordinate)
            }) {
                self.stats.excluded_outside_envelope += 1;
                continue;
            }
            for (i, pair) in road.refs.windows(2).enumerate() {
                let a = &self.raw_nodes[&pair[0]];
                let b = &self.raw_nodes[&pair[1]];
                if a.blocked || b.blocked {
                    self.stats.blocked_segments += 1;
                    continue;
                }
                let length_m = a.node.coordinate.distance_m(b.node.coordinate);
                if pair[0] == pair[1] || !length_m.is_finite() || length_m < 0.01 {
                    self.stats.degenerate_segments += 1;
                    continue;
                }
                let a_idx = intern(&a.node, &mut nodes, &mut indices)?;
                let b_idx = intern(&b.node, &mut nodes, &mut indices)?;
                let segment = u32::try_from(i)?;
                for (direction, allowed, from, to) in [
                    (Direction::Forward, road.policy.forward, a_idx, b_idx),
                    (Direction::Reverse, road.policy.reverse, b_idx, a_idx),
                ] {
                    if !allowed {
                        continue;
                    }
                    ensure!(
                        edges.len() < self.limits.max_edges,
                        "directed-edge budget exceeded"
                    );
                    let posted = policy::speed(&road.tags, direction);
                    let baseline = f64::from(
                        self.region
                            .baseline_kmh(road.policy.class, road.policy.is_link),
                    );
                    let copy_tag = |k| policy::tag(&road.tags, k).map(str::to_owned);
                    let suffix = if direction == Direction::Forward {
                        "forward"
                    } else {
                        "backward"
                    };
                    let lanes = policy::tag(&road.tags, &format!("lanes:{suffix}"))
                        .or_else(|| {
                            (!road.policy.forward || !road.policy.reverse)
                                .then(|| policy::tag(&road.tags, "lanes"))
                                .flatten()
                        })
                        .and_then(|v| v.parse::<u16>().ok())
                        .filter(|n| (1..=20).contains(n));
                    edges.push(Edge {
                        from,
                        to,
                        osm_way: id,
                        segment,
                        direction,
                        class: road.policy.class,
                        length_m,
                        posted_speed_kmh: posted,
                        baseline_speed_kmh: posted.map_or(baseline, |v| v.min(baseline)),
                        name: copy_tag("name"),
                        name_ar: copy_tag("name:ar"),
                        name_en: copy_tag("name:en"),
                        road_ref: copy_tag("ref"),
                        lanes,
                        bridge: policy::flag(&road.tags, "bridge"),
                        tunnel: policy::flag(&road.tags, "tunnel"),
                        toll: match direction {
                            Direction::Forward => road.policy.toll_forward,
                            Direction::Reverse => road.policy.toll_reverse,
                        },
                        roundabout: road.policy.roundabout,
                        link: road.policy.is_link,
                        surface: copy_tag("surface"),
                    });
                }
            }
        }
        ensure!(
            !edges.is_empty(),
            "no eligible roads for graph profile; check source extent and quality report"
        );
        let mut incoming: HashMap<u32, Vec<u32>> = HashMap::new();
        let mut outgoing: HashMap<u32, Vec<u32>> = HashMap::new();
        // Build adjacency only at restriction junctions; petgraph supplies runtime adjacency.
        let via_nodes: HashSet<u32> = valid
            .iter()
            .filter_map(|r| indices.get(&r.via).copied())
            .collect();
        for (i, e) in edges.iter().enumerate() {
            let id = u32::try_from(i)?;
            if via_nodes.contains(&e.to) {
                incoming.entry(e.to).or_default().push(id);
            }
            if via_nodes.contains(&e.from) {
                outgoing.entry(e.from).or_default().push(id);
            }
        }
        let mut blocked = BTreeSet::new();
        for rule in valid {
            self.stats.supported_restrictions += 1;
            let Some(via) = indices.get(&rule.via) else {
                continue;
            };
            let ins = incoming.get(via).map(Vec::as_slice).unwrap_or(&[]);
            let outs = outgoing.get(via).map(Vec::as_slice).unwrap_or(&[]);
            for i in ins {
                let a = &edges[*i as usize];
                if !rule.from.contains(&a.osm_way) {
                    continue;
                }
                for o in outs {
                    let b = &edges[*o as usize];
                    let target = rule.to.contains(&b.osm_way)
                        && (!rule.uturn_same_way
                            || a.osm_way != b.osm_way
                            || (a.segment == b.segment && a.from == b.to));
                    if target != rule.only {
                        // no*: block targets; only*: block every non-target (including inaccessible target cases).
                        blocked.insert(ForbiddenTurn {
                            incoming: *i,
                            outgoing: *o,
                        });
                        ensure!(
                            blocked.len() <= self.limits.max_turns,
                            "turn restriction budget exceeded"
                        );
                    }
                }
            }
        }
        let wanted: HashSet<EdgeKey> = paths.iter().flat_map(|(_, p)| p.iter().copied()).collect();
        let lookup: HashMap<EdgeKey, u32> = edges
            .iter()
            .enumerate()
            .filter_map(|(i, e)| {
                let k = (e.osm_way, e.segment, e.direction);
                wanted.contains(&k).then_some((k, i as u32))
            })
            .collect();
        let mut path_restrictions = BTreeSet::new();
        for (only, keys) in paths {
            let ids = keys
                .iter()
                .map(|k| {
                    lookup
                        .get(k)
                        .copied()
                        .context("compiled via-way edge missing")
                })
                .collect::<Result<Vec<_>>>()?;
            path_restrictions.insert(PathRestriction { edges: ids, only });
        }
        self.stats.path_restrictions = path_restrictions.len() as u64;
        self.stats.nodes = nodes.len() as u64;
        self.stats.directed_edges = edges.len() as u64;
        self.stats.forbidden_turns = blocked.len() as u64;
        self.stats.edges_without_posted_speed = edges
            .iter()
            .filter(|e| e.posted_speed_kmh.is_none())
            .count() as u64;
        let (count, largest, _) = components(nodes.len(), &edges);
        self.stats.weak_components = count as u64;
        self.stats.largest_component_nodes = largest as u64;
        Ok(Artifact {
            schema_version: if self.region.is_legacy() {
                GRAPH_SCHEMA
            } else {
                INTERNATIONAL_SCHEMA
            },
            profile: self.region.profile().into(),
            source,
            stats: self.stats,
            nodes,
            edges,
            forbidden_turns: blocked.into_iter().collect(),
            path_restrictions: path_restrictions.into_iter().collect(),
            region_policy: self.region.policy().cloned(),
        })
    }
}
type EdgeKey = (i64, u32, Direction);
/// Conservative topology matcher: a unique junction between adjacent ways,
/// unique entry & exit index per way, and exactly one traversable incoming
/// and outgoing segment. The source relation's via members are ordered.
fn compile_via(
    rule: &ViaRule,
    roads: &BTreeMap<i64, Road>,
    nodes: &HashMap<i64, RawNode>,
    quarantine: &BTreeSet<i64>,
    region: &RegionContext,
) -> Option<Vec<EdgeKey>> {
    let ids: Vec<i64> = std::iter::once(rule.from)
        .chain(rule.via.iter().copied())
        .chain(std::iter::once(rule.to))
        .collect();
    let ways: Vec<&Road> = ids
        .iter()
        .map(|id| {
            if quarantine.contains(id) {
                return None;
            }
            let w = roads.get(id)?;
            if w.refs.len() < 2
                || !w.refs.iter().all(|id| {
                    nodes
                        .get(id)
                        .is_some_and(|n| region.graph_contains(n.node.coordinate))
                })
            {
                return None;
            }
            Some(w)
        })
        .collect::<Option<_>>()?;
    let junctions: Vec<i64> = ways
        .windows(2)
        .map(|pair| {
            let right: HashSet<i64> = pair[1].refs.iter().copied().collect();
            let mut iter = pair[0].refs.iter().filter(|id| right.contains(id));
            let id = *iter.next()?;
            if iter.next().is_some() || pair[1].refs.iter().filter(|&&n| n == id).count() != 1 {
                return None;
            }
            Some(id)
        })
        .collect::<Option<_>>()?;
    let index = |way: &Road, id: i64| way.refs.iter().position(|&n| n == id);
    let available = |w: &Road, i: usize, d: Direction| -> bool {
        let Some(pair) = w.refs.get(i..i + 2) else {
            return false;
        };
        let (Some(a), Some(b)) = (nodes.get(&pair[0]), nodes.get(&pair[1])) else {
            return false;
        };
        pair[0] != pair[1]
            && !a.blocked
            && !b.blocked
            && a.node.coordinate.distance_m(b.node.coordinate) >= 0.01
            && match d {
                Direction::Forward => w.policy.forward,
                Direction::Reverse => w.policy.reverse,
            }
    };
    let mut path = Vec::new();
    let first = index(ways[0], junctions[0])?;
    let incoming = [
        first.checked_sub(1).map(|i| (i, Direction::Forward)),
        Some((first, Direction::Reverse)),
    ]
    .into_iter()
    .flatten()
    .filter(|&(i, d)| available(ways[0], i, d))
    .collect::<Vec<_>>();
    if incoming.len() != 1 {
        return None;
    }
    path.push((ids[0], u32::try_from(incoming[0].0).ok()?, incoming[0].1));
    for k in 1..ways.len() - 1 {
        let w = ways[k];
        let a = index(w, junctions[k - 1])?;
        let b = index(w, junctions[k])?;
        if a == b {
            return None;
        }
        // Repeated nodes and loops make the via semantics ambiguous.
        if w.refs.iter().copied().collect::<HashSet<_>>().len() != w.refs.len() {
            return None;
        }
        let mut append = |i: usize, d: Direction| -> Option<()> {
            if path.len() >= crate::path_rules::MAX_PATH_EDGES - 1 || !available(w, i, d) {
                return None;
            }
            path.push((ids[k], u32::try_from(i).ok()?, d));
            Some(())
        };
        if a < b {
            for i in a..b {
                append(i, Direction::Forward)?;
            }
        } else {
            for i in (b..a).rev() {
                append(i, Direction::Reverse)?;
            }
        }
    }
    let k = ways.len() - 1;
    let last = index(ways[k], *junctions.last()?)?;
    let outgoing = [
        Some((last, Direction::Forward)),
        last.checked_sub(1).map(|i| (i, Direction::Reverse)),
    ]
    .into_iter()
    .flatten()
    .filter(|&(i, d)| available(ways[k], i, d))
    .collect::<Vec<_>>();
    if outgoing.len() != 1 {
        return None;
    }
    path.push((ids[k], u32::try_from(outgoing[0].0).ok()?, outgoing[0].1));
    Some(path)
}
fn retained_tags(mut tags: Tags) -> Tags {
    tags.retain(|key, value| {
        (matches!(
            key.as_str(),
            "name"
                | "name:ar"
                | "name:en"
                | "ref"
                | "surface"
                | "bridge"
                | "tunnel"
                | "lanes"
                | "lanes:forward"
                | "lanes:backward"
        ) || key.starts_with("maxspeed"))
            && value.as_str().is_some_and(|v| v.len() <= 1024)
    });
    tags
}
fn intern(node: &Node, nodes: &mut Vec<Node>, indices: &mut HashMap<i64, u32>) -> Result<u32> {
    if let Some(&i) = indices.get(&node.osm_id) {
        return Ok(i);
    }
    let i = u32::try_from(nodes.len())?;
    nodes.push(node.clone());
    indices.insert(node.osm_id, i);
    Ok(i)
}
pub(crate) fn components(n: usize, edges: &[Edge]) -> (usize, usize, Vec<u32>) {
    // Validated graph node IDs are u32. Reuse the union-find backing array
    // as an immutable graph-local index, never as a serialized identifier.
    let mut uf = UnionFind::<u32>::new(n);
    for e in edges {
        uf.union(e.from, e.to);
    }
    let labels = uf.into_labeling();
    let mut sizes = HashMap::new();
    for &label in &labels {
        *sizes.entry(label).or_insert(0usize) += 1;
    }
    (
        sizes.len(),
        sizes.values().copied().max().unwrap_or(0),
        labels,
    )
}
pub fn build(snapshot: &Snapshot, dataset: &str, limits: BuildLimits) -> Result<Artifact> {
    build_with_context(snapshot, dataset, limits, RegionContext::legacy())
}
pub fn build_regional(
    snapshot: &Snapshot,
    dataset: &str,
    limits: BuildLimits,
    policy: RegionPolicy,
) -> Result<Artifact> {
    ensure!(
        policy.region_id == snapshot.meta.manifest.region,
        "region policy / map snapshot mismatch"
    );
    build_with_context(snapshot, dataset, limits, RegionContext::new(Some(policy))?)
}
fn build_with_context(
    snapshot: &Snapshot,
    dataset: &str,
    limits: BuildLimits,
    region: RegionContext,
) -> Result<Artifact> {
    let Some(input) = snapshot
        .meta
        .manifest
        .inputs
        .iter()
        .find(|i| i.dataset == dataset)
    else {
        bail!("dataset not found in pinned map release");
    };
    ensure!(
        input.provider == Provider::OpenStreetMap,
        "road graph requires an OSM PBF dataset; other providers remain separate"
    );
    ensure!(
        limits.max_edges <= u32::MAX as usize && limits.max_source_nodes <= u32::MAX as usize,
        "unsupported index budget"
    );
    let source = Provenance {
        region: snapshot.meta.manifest.region.clone(),
        map_release: snapshot.meta.manifest.release.clone(),
        manifest_sha256: snapshot.meta.manifest_sha256.clone(),
        dataset: dataset.to_owned(),
        upstream_release: input.upstream_release.clone(),
        license: input.license.clone(),
        attribution: input.attribution.clone(),
    };
    let mut builder = Builder::new(limits, region);
    snapshot.for_each_dataset(dataset, |record| builder.add(record))?;
    builder.finish(source)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn compiled_edges_keep_access_and_charge_per_direction() -> Result<()> {
        let mut b = Builder::new(BuildLimits::default(), RegionContext::legacy());
        for (id, lon) in [("1", 46.67), ("2", 46.671), ("3", 46.672)] {
            b.add(serde_json::from_value(json!({
                "dataset":"osm", "kind":"node", "id":id, "references":[], "properties":{},
                "geometry":{"type":"Point","coordinates":[lon,24.7]}
            }))?)?;
        }
        for (id, from, to, properties) in [
            (
                "20",
                "1",
                "2",
                json!({"highway":"residential","psv:forward":"no","motorcar":"yes"}),
            ),
            (
                "54",
                "2",
                "3",
                json!({"highway":"residential","toll:motorcar:forward":"yes"}),
            ),
        ] {
            b.add(serde_json::from_value(json!({
                "dataset":"osm","kind":"way","id":id,"properties":properties,
                "references":[{"kind":"node","id":from},{"kind":"node","id":to}]
            }))?)?;
        }
        let artifact = b.finish(Provenance {
            region: "synthetic".into(),
            map_release: "v1".into(),
            manifest_sha256: "0".repeat(64),
            dataset: "osm".into(),
            upstream_release: "synthetic".into(),
            license: "synthetic".into(),
            attribution: "test-only".into(),
        })?;
        let observed: Vec<_> = artifact
            .edges
            .iter()
            .map(|e| (e.osm_way, e.direction, e.toll))
            .collect();
        assert_eq!(
            observed,
            [
                (20, Direction::Reverse, false),
                (54, Direction::Forward, true),
                (54, Direction::Reverse, false),
            ]
        );
        Ok(())
    }
}
