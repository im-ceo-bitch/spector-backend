//! Necessary conditions for paths between fixed interior directed stops.
//!
//! Treat a directed edge as a vertex, and a permitted turn as an arc. Ignoring
//! via-way history, toll avoidance and closures can only ADD arcs. Therefore
//! every valid default-policy trip projects to a walk in this simpler graph.
//! If A can reach B, every landmark reaching A also reaches B, and every
//! landmark reachable from B is reachable from A. A failed implication proves
//! impossibility. Passing both says nothing about actual routability.

use super::*;

const FROM_LANDMARK: u8 = 0b0101_0101;
const TO_LANDMARK: u8 = !FROM_LANDMARK;
const NONE: u32 = u32::MAX; // RoadGraph validates both sizes strictly below this.

#[derive(Default, Clone)]
pub(super) struct Reachability(Arc<[u8]>);

impl Reachability {
    pub(super) fn new(graph: &RoadGraph) -> Self {
        let a = graph.artifact();
        let count = a.edges.len();
        let mut flags = vec![0u8; count];
        let mut head = vec![NONE; a.nodes.len()];
        let mut next = vec![NONE; count];
        let mut stack = Vec::new();
        // Prevent quadratic construction at pathological high-degree junctions.
        // Discard all partial labels if the budget runs out. The fallback is A*.
        let mut budget = count.saturating_mul(48);
        for reverse in [false, true] {
            // Compact adjacency for one direction at a time. Do not materialize
            // the line graph, which can have many more arcs than road edges.
            head.fill(NONE);
            for (index, edge) in a.edges.iter().enumerate() {
                let node = if reverse { edge.to } else { edge.from };
                next[index] = std::mem::replace(&mut head[node as usize], index as u32);
            }
            for landmark in 0..4 {
                // Deterministic spread through the pinned graph's edge order.
                let root = count * landmark / 4;
                let bit = 1 << (2 * landmark + usize::from(reverse));
                stack.push(root as u32);
                flags[root] |= bit;
                while let Some(current) = stack.pop() {
                    let edge = &a.edges[current as usize];
                    let node = if reverse { edge.from } else { edge.to };
                    let mut candidate = head[node as usize];
                    while candidate != NONE {
                        if budget == 0 {
                            return Self::default();
                        }
                        budget -= 1;
                        let (i, o) = if reverse {
                            (candidate, current)
                        } else {
                            (current, candidate)
                        };
                        if flags[candidate as usize] & bit == 0
                            && graph.turn_allowed(i, o)
                            && !is_reversal(&a.edges[i as usize], &a.edges[o as usize])
                        {
                            flags[candidate as usize] |= bit;
                            stack.push(candidate);
                        }
                        candidate = next[candidate as usize];
                    }
                }
            }
        }
        Self(flags.into())
    }

    pub(super) fn excludes(&self, a: u32, b: u32) -> bool {
        if self.0.is_empty() {
            return false;
        }
        let (x, y) = (self.0[a as usize], self.0[b as usize]);
        x & !y & FROM_LANDMARK != 0 || y & !x & TO_LANDMARK != 0
    }
}

impl Router<'_> {
    pub(super) fn excludes_leg(&self, a: &Snap, b: &Snap, allow_reversals: bool) -> bool {
        // Endpoint snaps can start/end without traversing their pinned edge.
        // Explicit U-turns add arcs absent from the index. Leave both to A*.
        !allow_reversals
            && a.edge_id != b.edge_id
            && self.endpoint(a).is_none()
            && self.endpoint(b).is_none()
            && self.reachability.excludes(a.edge_id, b.edge_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use spector_map_data::Catalog;
    use spector_road_graph::{build, model::BuildLimits};
    use std::path::PathBuf;

    #[test]
    fn every_reachable_directed_fixture_pair_passes_the_filter() -> anyhow::Result<()> {
        let temp = tempfile::tempdir()?;
        let catalog = Catalog::new(temp.path().join("maps"));
        let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../maps/examples/road-graph/manifest.json");
        catalog.sync(&manifest, true)?;
        let graph = RoadGraph::new(build(
            &catalog.open("saudi-synthetic", Some("v1"))?,
            "osm",
            BuildLimits::default(),
        )?)?;
        let router = Router::new(&graph)?;
        let n = graph.artifact().edges.len() as u32;
        let mut exclusions = 0;
        for start in 0..n {
            // Oracle traverses the original graph with the real turn policy,
            // without precomputed adjacency or landmark information.
            let mut reachable = BTreeSet::from([start]);
            let mut stack = vec![start];
            while let Some(edge) = stack.pop() {
                for (next, _) in graph.outgoing(router.edge(edge).to)? {
                    if router.allowed(Some(edge), next, RouteOptions::default())
                        && reachable.insert(next)
                    {
                        stack.push(next);
                    }
                }
            }
            for end in 0..n {
                if router.reachability.excludes(start, end) {
                    assert!(!reachable.contains(&end), "{start} -> {end}");
                    exclusions += 1;
                    let interior = |edge_id| {
                        let edge = router.edge(edge_id);
                        Snap {
                            edge_id,
                            osm_way: edge.osm_way,
                            direction: edge.direction,
                            coordinate: router.node(edge.from),
                            distance_m: 0.0,
                            fraction: 0.5,
                        }
                    };
                    let mut a = interior(start);
                    let mut b = interior(end);
                    assert!(router.excludes_leg(&a, &b, false));
                    assert!(!router.excludes_leg(&a, &a, false));
                    assert!(!router.excludes_leg(&a, &b, true));
                    a.fraction = 1.0;
                    assert!(!router.excludes_leg(&a, &b, false));
                    b.fraction = 0.0;
                    assert!(!router.excludes_leg(&interior(start), &b, false));
                    assert!(!Reachability::default().excludes(start, end));
                }
            }
        }
        assert!(exclusions > 0);
        Ok(())
    }
}
