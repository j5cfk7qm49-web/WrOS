use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde::{Deserialize, Serialize};

use crate::graph::OperationId;
use crate::graph::taxonomy::RelationId;

/// Identifies which independent hierarchy graph a cycle conflict belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CycleGraphKind {
    TypeExtension,
    TagParentage,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CycleConflictReason {
    SelfCycle,
    Cycle,
}

/// A live hierarchy edge candidate (`child -> parent`) that was withheld from
/// the visible acyclic graph because admitting it would close a cycle.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CycleConflict<N> {
    pub id: RelationId,
    pub child: N,
    pub parent: N,
    pub origin: OperationId,
    pub reason: CycleConflictReason,
    /// Deterministic path demonstrating the cycle that would have been formed
    /// (`[child]` for a self-cycle, or `[child, parent, ..., child]`).
    pub blocking_path: Vec<N>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct EdgeCandidate<N> {
    pub id: RelationId,
    pub child: N,
    pub parent: N,
    pub origin: OperationId,
}

/// Deterministic acyclic projection of either the type-extension or
/// tag-parentage graph.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ResolvedGraph<N: Ord> {
    pub parents: BTreeMap<N, BTreeSet<N>>,
    pub children: BTreeMap<N, BTreeSet<N>>,
    pub admitted: Vec<EdgeCandidate<N>>,
    pub conflicts: Vec<CycleConflict<N>>,
}

impl<N: Ord> Default for ResolvedGraph<N> {
    fn default() -> Self {
        Self {
            parents: BTreeMap::new(),
            children: BTreeMap::new(),
            admitted: Vec::new(),
            conflicts: Vec::new(),
        }
    }
}

impl<N: Copy + Ord> ResolvedGraph<N> {
    /// Admit candidates in descending `(origin, id)` order, checking each edge
    /// against already admitted edges. Rejected candidates remain preserved in
    /// `conflicts` and in the underlying assignment table.
    pub(crate) fn resolve(mut candidates: Vec<EdgeCandidate<N>>) -> Self {
        candidates.sort_by_key(|candidate| std::cmp::Reverse((candidate.origin, candidate.id)));

        let mut graph = Self::default();
        for candidate in candidates {
            if candidate.child == candidate.parent {
                graph.conflicts.push(CycleConflict {
                    id: candidate.id,
                    child: candidate.child,
                    parent: candidate.parent,
                    origin: candidate.origin,
                    reason: CycleConflictReason::SelfCycle,
                    blocking_path: vec![candidate.child],
                });
                continue;
            }

            if let Some(mut path) = graph.find_parent_path(candidate.parent, candidate.child) {
                let mut blocking_path = Vec::with_capacity(path.len() + 1);
                blocking_path.push(candidate.child);
                blocking_path.append(&mut path);
                graph.conflicts.push(CycleConflict {
                    id: candidate.id,
                    child: candidate.child,
                    parent: candidate.parent,
                    origin: candidate.origin,
                    reason: CycleConflictReason::Cycle,
                    blocking_path,
                });
                continue;
            }

            graph
                .parents
                .entry(candidate.child)
                .or_default()
                .insert(candidate.parent);
            graph
                .children
                .entry(candidate.parent)
                .or_default()
                .insert(candidate.child);
            graph.admitted.push(candidate);
        }
        graph
    }

    pub(crate) fn direct_parents(&self, node: N) -> BTreeSet<N> {
        self.parents.get(&node).cloned().unwrap_or_default()
    }

    pub(crate) fn direct_children(&self, node: N) -> BTreeSet<N> {
        self.children.get(&node).cloned().unwrap_or_default()
    }

    /// Strict ancestors reachable by following `child -> parent` edges.
    pub(crate) fn ancestors(&self, node: N) -> BTreeSet<N> {
        walk_reachable(&self.parents, node)
    }

    /// Strict descendants reachable by following `parent -> child` edges.
    pub(crate) fn descendants(&self, node: N) -> BTreeSet<N> {
        walk_reachable(&self.children, node)
    }

    /// Returns a shortest deterministic path `[from, ..., to]` along admitted
    /// `child -> parent` edges if `to` is reachable from `from`.
    pub(crate) fn find_parent_path(&self, from: N, to: N) -> Option<Vec<N>> {
        if from == to {
            return Some(vec![from]);
        }
        let mut queue = VecDeque::new();
        let mut predecessor: BTreeMap<N, N> = BTreeMap::new();
        let mut visited = BTreeSet::new();
        visited.insert(from);
        queue.push_back(from);

        while let Some(current) = queue.pop_front() {
            let Some(next_nodes) = self.parents.get(&current) else {
                continue;
            };
            for &next in next_nodes {
                if !visited.insert(next) {
                    continue;
                }
                predecessor.insert(next, current);
                if next == to {
                    let mut path = vec![to];
                    let mut cursor = to;
                    while let Some(&prev) = predecessor.get(&cursor) {
                        path.push(prev);
                        cursor = prev;
                    }
                    path.reverse();
                    return Some(path);
                }
                queue.push_back(next);
            }
        }
        None
    }

    /// Enumerate all simple paths `[from, ..., to]` along admitted
    /// `child -> parent` edges (useful for diamond inheritance inspection).
    pub(crate) fn all_parent_paths(&self, from: N, to: N) -> Vec<Vec<N>> {
        let mut results = Vec::new();
        let mut current = vec![from];
        self.collect_paths(from, to, &mut current, &mut results);
        results
    }

    fn collect_paths(&self, node: N, target: N, current: &mut Vec<N>, results: &mut Vec<Vec<N>>) {
        if node == target {
            results.push(current.clone());
            return;
        }
        let Some(next_nodes) = self.parents.get(&node) else {
            return;
        };
        for &next in next_nodes {
            if current.contains(&next) {
                continue;
            }
            current.push(next);
            self.collect_paths(next, target, current, results);
            current.pop();
        }
    }
}

fn walk_reachable<N: Copy + Ord>(adjacency: &BTreeMap<N, BTreeSet<N>>, start: N) -> BTreeSet<N> {
    let mut visited = BTreeSet::new();
    let mut queue = VecDeque::new();
    if let Some(neighbors) = adjacency.get(&start) {
        for &neighbor in neighbors {
            if visited.insert(neighbor) {
                queue.push_back(neighbor);
            }
        }
    }
    while let Some(current) = queue.pop_front() {
        if let Some(neighbors) = adjacency.get(&current) {
            for &neighbor in neighbors {
                if visited.insert(neighbor) {
                    queue.push_back(neighbor);
                }
            }
        }
    }
    visited
}
