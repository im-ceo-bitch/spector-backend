//! Build an OSM road graph from a pinned, verified Block 02 snapshot.
use crate::{
    model::{
        Artifact, BuildLimits, Coordinate, Direction, Edge, ForbiddenTurn, GraphStats, Node,
        Provenance, GRAPH_SCHEMA, PROFILE,
    },
    policy::{self, Exclusion, Tags, WayPolicy},
    restriction::{self, Decision, Rule},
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
    limits: BuildLimits,
    stats: GraphStats,
    raw_nodes: HashMap<i64, RawNode>,
    roads: BTreeMap<i64, Road>,
    rules: Vec<Rule>,
    quarantine: BTreeSet<i64>,
    source_refs: usize,
}
impl Builder {
    fn new(limits: BuildLimits) -> Self {
        Self {
            limits,
            stats: GraphStats::default(),
            raw_nodes: HashMap::new(),
            roads: BTreeMap::new(),
            rules: Vec::new(),
            quarantine: BTreeSet::new(),
            source_refs: 0,
        }
    }
    fn add(&mut self, r: Record) -> Result<()> {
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
                match restriction::decide(&r) {
                    Decision::Ignore => self.stats.ignored_mode_restrictions += 1,
                    Decision::Rule(rule) => self.rules.push(rule),
                    Decision::Quarantine(ways) => {
                        ensure!(
                            !ways.is_empty(),
                            "cannot safely localize unsupported restriction {}",
                            r.id
                        );
                        self.stats.quarantined_restrictions += 1;
                        self.quarantine.extend(ways);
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
            if road
                .refs
                .iter()
                .any(|id| !self.raw_nodes[id].node.coordinate.in_saudi_envelope())
            {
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
                    let baseline = f64::from(road.policy.class.baseline_kmh(road.policy.is_link));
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
                        toll: policy::flag(&road.tags, "toll"),
                        roundabout: road.policy.roundabout,
                        link: road.policy.is_link,
                        surface: copy_tag("surface"),
                    });
                }
            }
        }
        ensure!(
            !edges.is_empty(),
            "no eligible Saudi-profile taxi roads; check source extent and quality report"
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
        self.stats.nodes = nodes.len() as u64;
        self.stats.directed_edges = edges.len() as u64;
        self.stats.forbidden_turns = blocked.len() as u64;
        self.stats.edges_without_posted_speed = edges
            .iter()
            .filter(|e| e.posted_speed_kmh.is_none())
            .count() as u64;
        let (count, largest) = components(nodes.len(), &edges);
        self.stats.weak_components = count as u64;
        self.stats.largest_component_nodes = largest as u64;
        Ok(Artifact {
            schema_version: GRAPH_SCHEMA,
            profile: PROFILE.into(),
            source,
            stats: self.stats,
            nodes,
            edges,
            forbidden_turns: blocked.into_iter().collect(),
        })
    }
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
                | "toll"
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
pub(crate) fn components(n: usize, edges: &[Edge]) -> (usize, usize) {
    let mut uf = UnionFind::<usize>::new(n);
    for e in edges {
        uf.union(e.from as usize, e.to as usize);
    }
    let mut sizes = HashMap::new();
    for i in 0..n {
        *sizes.entry(uf.find(i)).or_insert(0usize) += 1;
    }
    (sizes.len(), sizes.values().copied().max().unwrap_or(0))
}
pub fn build(snapshot: &Snapshot, dataset: &str, limits: BuildLimits) -> Result<Artifact> {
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
        "Saudi graph v1 requires an OSM PBF dataset; other providers remain separate"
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
    let mut builder = Builder::new(limits);
    snapshot.for_each_dataset(dataset, |record| builder.add(record))?;
    builder.finish(source)
}
