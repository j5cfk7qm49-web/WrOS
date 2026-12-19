use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::convert::Infallible;

use serde::{Deserialize, Serialize};

use crate::graph::OperationId;
use crate::graph::query::CancelHandle;
use crate::graph::step::{StepStatus, UNBOUNDED, run_to_completion};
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
    pub(crate) fn resolve(candidates: Vec<EdgeCandidate<N>>) -> Self {
        let mut stepper = ResolvedGraphStepper::new(candidates);
        match run_to_completion(UNBOUNDED, &CancelHandle::default(), |b, c| {
            stepper.step(b, c)
        }) {
            Ok(graph) => graph,
            Err(never) => match never {},
        }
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
        let mut can_reach_target = walk_reachable(&self.children, to);
        can_reach_target.insert(to);
        if !can_reach_target.contains(&from) {
            return Vec::new();
        }
        let mut results = Vec::new();
        let mut current = vec![from];
        self.collect_paths(from, to, &can_reach_target, &mut current, &mut results);
        results
    }

    fn collect_paths(
        &self,
        node: N,
        target: N,
        can_reach_target: &BTreeSet<N>,
        current: &mut Vec<N>,
        results: &mut Vec<Vec<N>>,
    ) {
        if node == target {
            results.push(current.clone());
            return;
        }
        let Some(next_nodes) = self.parents.get(&node) else {
            return;
        };
        for &next in next_nodes {
            if !can_reach_target.contains(&next) || current.contains(&next) {
                continue;
            }
            current.push(next);
            self.collect_paths(next, target, can_reach_target, current, results);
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

/// Bounded, resumable stepper for deterministic acyclic graph admission.
pub(crate) struct ResolvedGraphStepper<N: Ord> {
    candidates: Vec<EdgeCandidate<N>>,
    next_index: usize,
    graph: ResolvedGraph<N>,
}

impl<N: Copy + Ord> ResolvedGraphStepper<N> {
    pub(crate) fn new(mut candidates: Vec<EdgeCandidate<N>>) -> Self {
        candidates.sort_by_key(|candidate| std::cmp::Reverse((candidate.origin, candidate.id)));
        Self {
            candidates,
            next_index: 0,
            graph: ResolvedGraph::default(),
        }
    }

    pub(crate) fn step(
        &mut self,
        budget: usize,
        cancel: &CancelHandle,
    ) -> Result<StepStatus<ResolvedGraph<N>>, Infallible> {
        assert!(budget >= 1, "a step budget must be at least 1");
        if cancel.is_cancelled() {
            return Ok(StepStatus::More { units: 0 });
        }

        let mut units = 0;
        while units < budget && self.next_index < self.candidates.len() {
            if cancel.is_cancelled() {
                return Ok(StepStatus::More { units });
            }
            let candidate = self.candidates[self.next_index];
            self.next_index += 1;
            units += 1;

            if candidate.child == candidate.parent {
                self.graph.conflicts.push(CycleConflict {
                    id: candidate.id,
                    child: candidate.child,
                    parent: candidate.parent,
                    origin: candidate.origin,
                    reason: CycleConflictReason::SelfCycle,
                    blocking_path: vec![candidate.child],
                });
                continue;
            }

            if let Some(mut path) = self
                .graph
                .find_parent_path(candidate.parent, candidate.child)
            {
                let mut blocking_path = Vec::with_capacity(path.len() + 1);
                blocking_path.push(candidate.child);
                blocking_path.append(&mut path);
                self.graph.conflicts.push(CycleConflict {
                    id: candidate.id,
                    child: candidate.child,
                    parent: candidate.parent,
                    origin: candidate.origin,
                    reason: CycleConflictReason::Cycle,
                    blocking_path,
                });
                continue;
            }

            self.graph
                .parents
                .entry(candidate.child)
                .or_default()
                .insert(candidate.parent);
            self.graph
                .children
                .entry(candidate.parent)
                .or_default()
                .insert(candidate.child);
            self.graph.admitted.push(candidate);
        }

        if self.next_index >= self.candidates.len() {
            Ok(StepStatus::Done {
                value: std::mem::take(&mut self.graph),
                units,
            })
        } else {
            Ok(StepStatus::More { units })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rc36_cr250_035() {
        let add_edge = |graph: &mut ResolvedGraph<u32>, child: u32, parent: u32| {
            graph.parents.entry(child).or_default().insert(parent);
            graph.children.entry(parent).or_default().insert(child);
        };

        let mut graph = ResolvedGraph::<u32>::default();
        // Build 20 chained diamonds: 0 -> {1,2} -> 3 -> {4,5} -> 6 -> ... -> 60.
        // Without ancestor-reachability pruning, searching for unrelated target 999
        // enumerates over 2^20 paths.
        for i in 0..20u32 {
            let base = i * 3;
            add_edge(&mut graph, base, base + 1);
            add_edge(&mut graph, base, base + 2);
            add_edge(&mut graph, base + 1, base + 3);
            add_edge(&mut graph, base + 2, base + 3);
        }
        assert!(graph.all_parent_paths(0, 999).is_empty());

        // Reachable single diamond still preserves both routes.
        let mut diamond = ResolvedGraph::<u32>::default();
        add_edge(&mut diamond, 1, 2);
        add_edge(&mut diamond, 1, 3);
        add_edge(&mut diamond, 2, 4);
        add_edge(&mut diamond, 3, 4);
        let paths = diamond.all_parent_paths(1, 4);
        assert_eq!(paths, vec![vec![1, 2, 4], vec![1, 3, 4]]);
    }
}
