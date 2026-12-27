//! Small bounded prefix automaton over directed edge IDs. No process-global
//! mutable state. Failure links preserve overlapping restrictions.
use crate::model::PathRestriction;
use anyhow::{ensure, Result};
use std::collections::{BTreeMap, VecDeque};

pub const MAX_PATH_EDGES: usize = 256;
pub const MAX_VIA_RULES: usize = 4096;
pub const MAX_QUARANTINE_PASSES: usize = 64;
pub const MAX_PATH_STATES: usize = 1_000_000;
#[derive(Default)]
struct Prefix {
    children: BTreeMap<u32, u32>,
    failure: u32,
    forbidden: bool,
    only_next: Option<u32>,
    conflicting_only: bool,
}
pub(crate) struct Machine {
    nodes: Vec<Prefix>,
}
impl Machine {
    pub(crate) fn new(rules: &[PathRestriction]) -> Result<Self> {
        let mut nodes = vec![Prefix::default()];
        for rule in rules {
            ensure!(
                (3..=MAX_PATH_EDGES).contains(&rule.edges.len()),
                "invalid path restriction length"
            );
            let mut cursor = 0usize;
            for (i, &edge) in rule.edges.iter().enumerate() {
                if rule.only && i > 0 {
                    match nodes[cursor].only_next {
                        Some(old) if old != edge => nodes[cursor].conflicting_only = true,
                        _ => nodes[cursor].only_next = Some(edge),
                    }
                }
                let next = if let Some(&n) = nodes[cursor].children.get(&edge) {
                    n
                } else {
                    ensure!(
                        nodes.len() < MAX_PATH_STATES,
                        "via-way automaton state budget exceeded"
                    );
                    let n = u32::try_from(nodes.len())?;
                    nodes.push(Prefix::default());
                    nodes[cursor].children.insert(edge, n);
                    n
                };
                cursor = next as usize;
            }
            if !rule.only {
                nodes[cursor].forbidden = true;
            }
        }
        let mut queue = VecDeque::from_iter(nodes[0].children.values().copied());
        while let Some(parent) = queue.pop_front() {
            let children = nodes[parent as usize].children.clone();
            for (edge, child) in children {
                let mut fallback = nodes[parent as usize].failure;
                while fallback != 0 && !nodes[fallback as usize].children.contains_key(&edge) {
                    fallback = nodes[fallback as usize].failure;
                }
                nodes[child as usize].failure = nodes[fallback as usize]
                    .children
                    .get(&edge)
                    .copied()
                    .unwrap_or(0);
                queue.push_back(child);
            }
        }
        Ok(Self { nodes })
    }
    pub(crate) fn step(&self, state: u32, edge: u32) -> Option<u32> {
        if state as usize >= self.nodes.len() {
            return None;
        }
        let mut cursor = state;
        // Every active suffix must obey any only-path obligation.
        loop {
            let node = &self.nodes[cursor as usize];
            if node.conflicting_only || node.only_next.is_some_and(|required| required != edge) {
                return None;
            }
            if cursor == 0 {
                break;
            }
            cursor = node.failure;
        }
        cursor = state;
        while cursor != 0 && !self.nodes[cursor as usize].children.contains_key(&edge) {
            cursor = self.nodes[cursor as usize].failure;
        }
        let next = self.nodes[cursor as usize]
            .children
            .get(&edge)
            .copied()
            .unwrap_or(0);
        cursor = next;
        loop {
            let node = &self.nodes[cursor as usize];
            if node.forbidden {
                return None;
            }
            if cursor == 0 {
                break;
            }
            cursor = node.failure;
        }
        Some(next)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn overlapping_no_and_only() {
        let m = Machine::new(&[
            PathRestriction {
                edges: vec![1, 2, 3, 4],
                only: false,
            },
            PathRestriction {
                edges: vec![2, 3, 5],
                only: true,
            },
        ])
        .unwrap();
        let a = m.step(0, 1).unwrap();
        let b = m.step(a, 2).unwrap();
        assert!(m.step(b, 9).is_none());
        let c = m.step(b, 3).unwrap();
        assert!(m.step(c, 4).is_none());
        assert!(m.step(c, 5).is_some());
        assert!(m.step(0, 4).is_some());
        assert!(m.step(0, 3).is_some());
    }
    #[test]
    fn no_path_does_not_ban_unrelated_exit() {
        let m = Machine::new(&[PathRestriction {
            edges: vec![1, 2, 3],
            only: false,
        }])
        .unwrap();
        assert!(m.step(m.step(0, 2).unwrap(), 3).is_some());
        assert!(m
            .step(m.step(m.step(0, 1).unwrap(), 2).unwrap(), 3)
            .is_none());
    }
}
