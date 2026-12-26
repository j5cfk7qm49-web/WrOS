//! Deterministic causal replay for plain and named edges, kind labels,
//! independent deletion/restoration, causal alternatives, and targeted Undo.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound;

use crate::graph::edges::{
    DirectedEdge, Direction, Edge, EdgeAlternatives, EdgeCommand, EdgeError, EdgeId, EdgeKind,
    EdgeRecord, EdgeReplay, EndpointDirectory, NamedKind,
};
use crate::graph::publication::{Domain, History, LegacyRole};
use crate::graph::query::CancelHandle;
use crate::graph::step::{StepStatus, UNBOUNDED, run_to_completion};
use crate::graph::{Creation, GraphOpId, Lifecycle, OperationId, Version};
use crate::model::{Change, NodeId, OpId};

/// Standalone causal operation log for edge replay tests and callers that
/// assemble multi-writer DAGs directly outside a full `publication::History`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EdgeGraph {
    operations: BTreeMap<OperationId, StoredEdgeOp>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct StoredEdgeOp {
    dependencies: BTreeSet<OperationId>,
    changes: Vec<EdgeCommand>,
}

impl EdgeGraph {
    pub fn insert(
        &mut self,
        operation: OperationId,
        dependencies: BTreeSet<OperationId>,
        changes: Vec<EdgeCommand>,
    ) -> Result<(), EdgeError> {
        if dependencies
            .iter()
            .any(|dependency| dependency.clock() >= operation.clock())
        {
            return Err(EdgeError::InvalidDependency(operation));
        }
        let stored = StoredEdgeOp {
            dependencies,
            changes,
        };
        if let Some(existing) = self.operations.get(&operation) {
            if *existing != stored {
                return Err(EdgeError::ReusedOperation(operation));
            }
            return Ok(());
        }
        self.operations.insert(operation, stored);
        Ok(())
    }

    pub fn replay(&self) -> Result<EdgeState, EdgeError> {
        let mut pending = BTreeSet::new();
        for (&id, op) in &self.operations {
            if op
                .dependencies
                .iter()
                .any(|dep| pending.contains(dep) || !self.operations.contains_key(dep))
            {
                pending.insert(id);
            }
        }
        let mut causal = CausalGraph::default();
        let mut decoded = BTreeMap::new();
        for (&id, op) in &self.operations {
            if pending.contains(&id) {
                continue;
            }
            causal.insert(id, op.dependencies.clone());
            decoded.insert(id, op.changes.clone());
        }
        replay_ready_operations(causal, BTreeMap::new(), decoded, pending)
    }
}

/// Replayed state of all edges and named relationship kinds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EdgeState {
    edges: BTreeMap<EdgeId, EdgeRecord>,
    kinds: BTreeMap<Creation, KindState>,
    pending: BTreeSet<OperationId>,
    /// Internal replay bookkeeping so incremental `EdgeReplay::apply_edge`
    /// shares exact causal and targeted-Undo semantics with full replay.
    causal: CausalGraph,
    tips: BTreeSet<OperationId>,
    effects: BTreeMap<OperationId, Vec<AppliedEffect>>,
    undo_targets: BTreeMap<OperationId, Vec<UndoTarget>>,
    applied_commands: BTreeMap<OperationId, Vec<EdgeCommand>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct KindState {
    kind: NamedKind,
    presence: Vec<Version<bool>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct UndoTarget {
    target: OperationId,
    edge: Option<EdgeId>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum AppliedEffect {
    EdgeFrom {
        id: EdgeId,
        prior: Vec<Version<NodeId>>,
    },
    EdgeTo {
        id: EdgeId,
        prior: Vec<Version<NodeId>>,
    },
    EdgeKind {
        id: EdgeId,
        prior: Vec<Version<EdgeKind>>,
    },
    EdgeDetails {
        id: EdgeId,
        prior: Vec<Version<Option<String>>>,
    },
    EdgePresence {
        id: EdgeId,
        prior: Vec<Version<bool>>,
        new_value: bool,
    },
    KindLabel {
        id: Creation,
        prior: Vec<Version<String>>,
    },
    KindPresence {
        id: Creation,
        prior: Vec<Version<bool>>,
        new_value: bool,
    },
}

impl AppliedEffect {
    fn matches_edge(&self, filter: Option<EdgeId>) -> bool {
        let Some(target_edge) = filter else {
            return true;
        };
        match self {
            Self::EdgeFrom { id, .. }
            | Self::EdgeTo { id, .. }
            | Self::EdgeKind { id, .. }
            | Self::EdgeDetails { id, .. }
            | Self::EdgePresence { id, .. } => *id == target_edge,
            Self::KindLabel { .. } | Self::KindPresence { .. } => false,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct CausalGraph {
    deps: BTreeMap<OperationId, BTreeSet<OperationId>>,
}

impl CausalGraph {
    fn insert(&mut self, operation: OperationId, dependencies: BTreeSet<OperationId>) {
        self.deps.insert(operation, dependencies);
    }

    #[cfg(test)]
    fn tips(&self) -> BTreeSet<OperationId> {
        let mut frontier: BTreeSet<OperationId> = self.deps.keys().copied().collect();
        for deps in self.deps.values() {
            for dep in deps {
                frontier.remove(dep);
            }
        }
        frontier
    }

    fn depends_on(&self, operation: OperationId, target: OperationId) -> bool {
        if target.clock() >= operation.clock() {
            return false;
        }
        let Some(direct) = self.deps.get(&operation) else {
            return false;
        };
        if direct.contains(&target) {
            return true;
        }
        let mut visit: Vec<OperationId> = direct.iter().copied().collect();
        let mut seen = BTreeSet::new();
        while let Some(id) = visit.pop() {
            if id.clock() <= target.clock() || !seen.insert(id) {
                continue;
            }
            if let Some(parents) = self.deps.get(&id) {
                if parents.contains(&target) {
                    return true;
                }
                visit.extend(parents.iter().copied());
            }
        }
        false
    }
}

#[derive(Clone, Debug)]
enum LegacyEdgeAction {
    SetLink {
        from: NodeId,
        to: NodeId,
        present: bool,
    },
    AddLinks {
        from: NodeId,
        targets: BTreeSet<NodeId>,
    },
}

impl EdgeState {
    /// Deterministically replay all ready legacy link edits and `Domain::Edges`
    /// graph commands from a `publication::History`.
    pub fn replay_history(history: &History) -> Result<Self, EdgeError> {
        let mut stepper = EdgeReplayStepper::new();
        run_to_completion(UNBOUNDED, &CancelHandle::default(), |b, c| {
            stepper.step(Some(history), b, c)
        })
    }

    pub fn edge(&self, id: EdgeId) -> Option<&EdgeRecord> {
        self.edges.get(&id)
    }

    pub fn edges(&self) -> &BTreeMap<EdgeId, EdgeRecord> {
        &self.edges
    }

    pub fn named_kind(&self, id: Creation) -> Option<&NamedKind> {
        self.kinds.get(&id).map(|state| &state.kind)
    }

    pub fn named_kinds(&self) -> BTreeMap<Creation, NamedKind> {
        self.kinds
            .iter()
            .map(|(&id, state)| (id, state.kind.clone()))
            .collect()
    }

    pub fn kind_label(&self, kind: EdgeKind) -> Option<&str> {
        match kind {
            EdgeKind::Plain => None,
            EdgeKind::Named(id) => self.kinds.get(&id).and_then(|state| state.kind.label()),
        }
    }

    pub fn pending(&self) -> &BTreeSet<OperationId> {
        &self.pending
    }

    /// Return all live directed edges connected to `item` in `direction`,
    /// resolving aliases through `directory` without mutating stored endpoints.
    pub fn directed(
        &self,
        item: NodeId,
        direction: Direction,
        directory: &EndpointDirectory,
    ) -> Vec<DirectedEdge> {
        self.directed_filtered(item, direction, directory, false)
    }

    /// Return all directed edges (including `Lifecycle::Removed`) connected to
    /// `item` in `direction`, useful for recovery and deleted-edge inspection.
    pub fn directed_including_removed(
        &self,
        item: NodeId,
        direction: Direction,
        directory: &EndpointDirectory,
    ) -> Vec<DirectedEdge> {
        self.directed_filtered(item, direction, directory, true)
    }

    pub fn outgoing(&self, item: NodeId, directory: &EndpointDirectory) -> Vec<DirectedEdge> {
        self.directed(item, Direction::Outgoing, directory)
    }

    pub fn backlinks(&self, item: NodeId, directory: &EndpointDirectory) -> Vec<DirectedEdge> {
        self.directed(item, Direction::Incoming, directory)
    }

    /// Return all live edges where either endpoint is currently unavailable
    /// (deleted, pending, or missing), sorted deterministically by `EdgeId`.
    pub fn unresolved_edges(&self, directory: &EndpointDirectory) -> Vec<DirectedEdge> {
        self.edges
            .values()
            .filter(|record| record.is_live())
            .map(|record| self.build_directed(record, Direction::Outgoing, directory))
            .filter(DirectedEdge::is_unresolved)
            .collect()
    }

    /// Return all edges (live or removed) that currently carry concurrent
    /// alternatives on any editable property.
    pub fn conflicted_edges(&self) -> Vec<&EdgeRecord> {
        self.edges
            .values()
            .filter(|record| record.has_conflicts())
            .collect()
    }

    /// Apply a single edge command with explicit causal dependencies.
    pub fn apply_edge_with_dependencies(
        &mut self,
        operation: OperationId,
        dependencies: BTreeSet<OperationId>,
        command: &EdgeCommand,
    ) -> Result<(), EdgeError> {
        if let Some(existing_deps) = self.causal.deps.get(&operation) {
            let exact_duplicate = *existing_deps == dependencies
                && self
                    .applied_commands
                    .get(&operation)
                    .is_some_and(|cmds| cmds.len() == 1 && cmds[0] == *command);
            if exact_duplicate {
                return Ok(());
            }
            return Err(EdgeError::ReusedOperation(operation));
        }
        if dependencies.iter().any(|dependency| {
            dependency.clock() >= operation.clock() || !self.causal.deps.contains_key(dependency)
        }) {
            return Err(EdgeError::InvalidDependency(operation));
        }
        let previous_deps = self.causal.deps.insert(operation, dependencies.clone());
        match self.apply_command_internal(operation, command, false) {
            Ok(()) => {
                for dep in &dependencies {
                    self.tips.remove(dep);
                }
                self.tips.insert(operation);
                Ok(())
            }
            Err(error) => {
                match previous_deps {
                    Some(prev) => {
                        self.causal.deps.insert(operation, prev);
                    }
                    None => {
                        self.causal.deps.remove(&operation);
                    }
                }
                Err(error)
            }
        }
    }

    fn directed_filtered(
        &self,
        item: NodeId,
        direction: Direction,
        directory: &EndpointDirectory,
        include_removed: bool,
    ) -> Vec<DirectedEdge> {
        let canonical = directory.resolve_alias(item);
        let mut results: Vec<_> = self
            .edges
            .values()
            .filter(|record| include_removed || record.is_live())
            .filter_map(|record| {
                let view = self.build_directed(record, direction, directory);
                let matched = match direction {
                    Direction::Outgoing => view.from.resolved == canonical,
                    Direction::Incoming => view.to.resolved == canonical,
                };
                matched.then_some(view)
            })
            .collect();
        results.sort_by(|left, right| {
            let left_other = match direction {
                Direction::Outgoing => left.to.resolved,
                Direction::Incoming => left.from.resolved,
            };
            let right_other = match direction {
                Direction::Outgoing => right.to.resolved,
                Direction::Incoming => right.from.resolved,
            };
            (left.record.edge.kind, left_other, left.record.edge.id).cmp(&(
                right.record.edge.kind,
                right_other,
                right.record.edge.id,
            ))
        });
        results
    }

    fn build_directed(
        &self,
        record: &EdgeRecord,
        direction: Direction,
        directory: &EndpointDirectory,
    ) -> DirectedEdge {
        let from = directory.resolve_endpoint(record.edge.from);
        let to = directory.resolve_endpoint(record.edge.to);
        let (kind_label, kind_conflict) = match record.edge.kind {
            EdgeKind::Plain => (None, false),
            EdgeKind::Named(id) => match self.kinds.get(&id) {
                Some(state) => (
                    state.kind.label().map(str::to_owned),
                    state.kind.has_label_conflict(),
                ),
                None => (None, false),
            },
        };
        let provisional = record.has_conflicts() || kind_conflict;
        DirectedEdge {
            direction,
            record: record.clone(),
            from,
            to,
            kind_label,
            provisional,
        }
    }

    fn apply_legacy_link(
        &mut self,
        operation: OperationId,
        from: NodeId,
        to: NodeId,
        present: bool,
    ) {
        let id = EdgeId::Legacy { from, to };
        let empty = BTreeSet::new();
        let record = self.edges.entry(id).or_insert_with(|| EdgeRecord {
            edge: Edge {
                id,
                from,
                to,
                kind: EdgeKind::Plain,
                details: None,
                lifecycle: Lifecycle::Removed,
            },
            alternatives: EdgeAlternatives::default(),
        });
        let prior = assign_register(
            &mut record.alternatives.presence,
            &self.causal,
            operation,
            present,
            &empty,
        );
        record.edge.lifecycle = lifecycle(presence_live(&record.alternatives.presence));
        self.effects
            .entry(operation)
            .or_default()
            .push(AppliedEffect::EdgePresence {
                id,
                prior,
                new_value: present,
            });
    }

    fn reconstruct_undone_legacy_if_needed(
        &mut self,
        operation: OperationId,
        command: &EdgeCommand,
        undone_legacy_pairs: &BTreeMap<EdgeId, BTreeSet<OperationId>>,
    ) {
        let id = match command {
            EdgeCommand::DeleteEdge { id, .. } | EdgeCommand::SetDetails { id, .. } => *id,
            _ => return,
        };
        let EdgeId::Legacy { from, to } = id else {
            return;
        };
        if self.edges.contains_key(&id) {
            return;
        }
        let Some(origins) = undone_legacy_pairs.get(&id) else {
            return;
        };
        if !origins
            .iter()
            .any(|&origin| self.causal.depends_on(operation, origin))
        {
            return;
        }
        self.edges.insert(
            id,
            EdgeRecord {
                edge: Edge {
                    id,
                    from,
                    to,
                    kind: EdgeKind::Plain,
                    details: None,
                    lifecycle: Lifecycle::Removed,
                },
                alternatives: EdgeAlternatives::default(),
            },
        );
    }

    fn apply_command_internal(
        &mut self,
        operation: OperationId,
        command: &EdgeCommand,
        cancelled_undo: bool,
    ) -> Result<(), EdgeError> {
        match command {
            EdgeCommand::CreateKind { id, label } => {
                if let OperationId::Graph(graph_op) = operation
                    && id.operation != graph_op
                {
                    return Err(EdgeError::InvalidCreationId(*id, operation));
                }
                if label.trim().is_empty() {
                    return Err(EdgeError::EmptyKindLabel);
                }
                if self.kinds.contains_key(id) {
                    return Err(EdgeError::DuplicateKind(*id));
                }
                let state = KindState {
                    kind: NamedKind {
                        id: *id,
                        labels: vec![Version {
                            origin: operation,
                            value: label.clone(),
                        }],
                        lifecycle: Lifecycle::Live,
                    },
                    presence: vec![Version {
                        origin: operation,
                        value: true,
                    }],
                };
                self.kinds.insert(*id, state);
                let effects = self.effects.entry(operation).or_default();
                effects.push(AppliedEffect::KindLabel {
                    id: *id,
                    prior: Vec::new(),
                });
                effects.push(AppliedEffect::KindPresence {
                    id: *id,
                    prior: Vec::new(),
                    new_value: true,
                });
            }
            EdgeCommand::RenameKind {
                id,
                label,
                resolves,
            } => {
                if label.trim().is_empty() {
                    return Err(EdgeError::EmptyKindLabel);
                }
                let state = self.kinds.get_mut(id).ok_or(EdgeError::UnknownKind(*id))?;
                let prior = assign_register(
                    &mut state.kind.labels,
                    &self.causal,
                    operation,
                    label.clone(),
                    resolves,
                );
                self.effects
                    .entry(operation)
                    .or_default()
                    .push(AppliedEffect::KindLabel { id: *id, prior });
            }
            EdgeCommand::RetireKind { id, observed } => {
                let state = self.kinds.get_mut(id).ok_or(EdgeError::UnknownKind(*id))?;
                let prior = assign_register(
                    &mut state.presence,
                    &self.causal,
                    operation,
                    false,
                    observed,
                );
                state.kind.lifecycle = lifecycle(presence_live(&state.presence));
                self.effects
                    .entry(operation)
                    .or_default()
                    .push(AppliedEffect::KindPresence {
                        id: *id,
                        prior,
                        new_value: false,
                    });
            }
            EdgeCommand::RestoreKind { id, observed } => {
                let state = self.kinds.get_mut(id).ok_or(EdgeError::UnknownKind(*id))?;
                let prior =
                    assign_register(&mut state.presence, &self.causal, operation, true, observed);
                state.kind.lifecycle = lifecycle(presence_live(&state.presence));
                self.effects
                    .entry(operation)
                    .or_default()
                    .push(AppliedEffect::KindPresence {
                        id: *id,
                        prior,
                        new_value: true,
                    });
            }
            EdgeCommand::CreateEdge {
                id,
                from,
                to,
                kind,
                details,
            } => match *id {
                EdgeId::Legacy {
                    from: legacy_from,
                    to: legacy_to,
                } => {
                    if *from != legacy_from || *to != legacy_to || *kind != EdgeKind::Plain {
                        return Err(EdgeError::InvalidLegacyEdge(*id));
                    }
                    let empty = BTreeSet::new();
                    let record = self.edges.entry(*id).or_insert_with(|| EdgeRecord {
                        edge: Edge {
                            id: *id,
                            from: *from,
                            to: *to,
                            kind: EdgeKind::Plain,
                            details: None,
                            lifecycle: Lifecycle::Removed,
                        },
                        alternatives: EdgeAlternatives::default(),
                    });
                    let prior_presence = assign_register(
                        &mut record.alternatives.presence,
                        &self.causal,
                        operation,
                        true,
                        &empty,
                    );
                    record.edge.lifecycle = lifecycle(presence_live(&record.alternatives.presence));
                    let effects = self.effects.entry(operation).or_default();
                    effects.push(AppliedEffect::EdgePresence {
                        id: *id,
                        prior: prior_presence,
                        new_value: true,
                    });
                    if details.is_some() {
                        let prior_details = assign_register(
                            &mut record.alternatives.details,
                            &self.causal,
                            operation,
                            details.clone(),
                            &empty,
                        );
                        record.edge.details =
                            winner(&record.alternatives.details).cloned().flatten();
                        effects.push(AppliedEffect::EdgeDetails {
                            id: *id,
                            prior: prior_details,
                        });
                    }
                }
                EdgeId::Created(creation) => {
                    if let OperationId::Graph(graph_op) = operation
                        && creation.operation != graph_op
                    {
                        return Err(EdgeError::InvalidCreationId(creation, operation));
                    }
                    if self.edges.contains_key(id) {
                        return Err(EdgeError::DuplicateEdge(*id));
                    }
                    let record = EdgeRecord {
                        edge: Edge {
                            id: *id,
                            from: *from,
                            to: *to,
                            kind: *kind,
                            details: details.clone(),
                            lifecycle: Lifecycle::Live,
                        },
                        alternatives: EdgeAlternatives {
                            from: vec![Version {
                                origin: operation,
                                value: *from,
                            }],
                            to: vec![Version {
                                origin: operation,
                                value: *to,
                            }],
                            kind: vec![Version {
                                origin: operation,
                                value: *kind,
                            }],
                            details: vec![Version {
                                origin: operation,
                                value: details.clone(),
                            }],
                            presence: vec![Version {
                                origin: operation,
                                value: true,
                            }],
                        },
                    };
                    self.edges.insert(*id, record);
                    self.effects
                        .entry(operation)
                        .or_default()
                        .push(AppliedEffect::EdgePresence {
                            id: *id,
                            prior: Vec::new(),
                            new_value: true,
                        });
                }
            },
            EdgeCommand::SetFrom { id, from, resolves } => {
                if matches!(id, EdgeId::Legacy { .. }) {
                    return Err(EdgeError::ImmutableLegacyProperty(*id));
                }
                let record = self.edges.get_mut(id).ok_or(EdgeError::UnknownEdge(*id))?;
                let prior = assign_register(
                    &mut record.alternatives.from,
                    &self.causal,
                    operation,
                    *from,
                    resolves,
                );
                if let Some(&winner) = winner(&record.alternatives.from) {
                    record.edge.from = winner;
                }
                self.effects
                    .entry(operation)
                    .or_default()
                    .push(AppliedEffect::EdgeFrom { id: *id, prior });
            }
            EdgeCommand::SetTo { id, to, resolves } => {
                if matches!(id, EdgeId::Legacy { .. }) {
                    return Err(EdgeError::ImmutableLegacyProperty(*id));
                }
                let record = self.edges.get_mut(id).ok_or(EdgeError::UnknownEdge(*id))?;
                let prior = assign_register(
                    &mut record.alternatives.to,
                    &self.causal,
                    operation,
                    *to,
                    resolves,
                );
                if let Some(&winner) = winner(&record.alternatives.to) {
                    record.edge.to = winner;
                }
                self.effects
                    .entry(operation)
                    .or_default()
                    .push(AppliedEffect::EdgeTo { id: *id, prior });
            }
            EdgeCommand::SetKind { id, kind, resolves } => {
                if matches!(id, EdgeId::Legacy { .. }) {
                    return Err(EdgeError::ImmutableLegacyProperty(*id));
                }
                let record = self.edges.get_mut(id).ok_or(EdgeError::UnknownEdge(*id))?;
                let prior = assign_register(
                    &mut record.alternatives.kind,
                    &self.causal,
                    operation,
                    *kind,
                    resolves,
                );
                if let Some(&winner) = winner(&record.alternatives.kind) {
                    record.edge.kind = winner;
                }
                self.effects
                    .entry(operation)
                    .or_default()
                    .push(AppliedEffect::EdgeKind { id: *id, prior });
            }
            EdgeCommand::SetDetails {
                id,
                details,
                resolves,
            } => {
                let record = self.edges.get_mut(id).ok_or(EdgeError::UnknownEdge(*id))?;
                let prior = assign_register(
                    &mut record.alternatives.details,
                    &self.causal,
                    operation,
                    details.clone(),
                    resolves,
                );
                record.edge.details = winner(&record.alternatives.details).cloned().flatten();
                self.effects
                    .entry(operation)
                    .or_default()
                    .push(AppliedEffect::EdgeDetails { id: *id, prior });
            }
            EdgeCommand::DeleteEdge { id, observed } => {
                let record = self.edges.get_mut(id).ok_or(EdgeError::UnknownEdge(*id))?;
                let prior = assign_register(
                    &mut record.alternatives.presence,
                    &self.causal,
                    operation,
                    false,
                    observed,
                );
                record.edge.lifecycle = lifecycle(presence_live(&record.alternatives.presence));
                self.effects
                    .entry(operation)
                    .or_default()
                    .push(AppliedEffect::EdgePresence {
                        id: *id,
                        prior,
                        new_value: false,
                    });
            }
            EdgeCommand::RestoreEdge { id, observed } => {
                let record = self.edges.get_mut(id).ok_or(EdgeError::UnknownEdge(*id))?;
                let prior = assign_register(
                    &mut record.alternatives.presence,
                    &self.causal,
                    operation,
                    true,
                    observed,
                );
                record.edge.lifecycle = lifecycle(presence_live(&record.alternatives.presence));
                self.effects
                    .entry(operation)
                    .or_default()
                    .push(AppliedEffect::EdgePresence {
                        id: *id,
                        prior,
                        new_value: true,
                    });
            }
            EdgeCommand::Undo { target, edge } => {
                if !self.causal.depends_on(operation, *target) {
                    return Err(EdgeError::UnobservedUndo(operation, *target));
                }
                self.undo_targets
                    .entry(operation)
                    .or_default()
                    .push(UndoTarget {
                        target: *target,
                        edge: *edge,
                    });
                if !cancelled_undo {
                    // Undoing another Undo is handled via `cancelled_undos` in full
                    // replay; for direct incremental `apply_edge` calls, invert the
                    // recorded effects of the target undo operation if present.
                    if let Some(target_effects) = self.effects.get(target).cloned() {
                        self.invert_effects(operation, *target, *edge, &target_effects);
                    }
                }
            }
        }
        self.applied_commands
            .entry(operation)
            .or_default()
            .push(command.clone());
        Ok(())
    }

    fn invert_effects(
        &mut self,
        undo_op: OperationId,
        target: OperationId,
        edge_filter: Option<EdgeId>,
        target_effects: &[AppliedEffect],
    ) {
        for effect in target_effects {
            if !effect.matches_edge(edge_filter) {
                continue;
            }
            match effect {
                AppliedEffect::EdgePresence {
                    id,
                    prior,
                    new_value: _,
                } => {
                    let Some(record) = self.edges.get_mut(id) else {
                        continue;
                    };
                    if newer_observed_edit_exists(
                        &record.alternatives.presence,
                        &self.causal,
                        target,
                        undo_op,
                    ) {
                        continue;
                    }
                    let inverse = match prior.as_slice() {
                        [] => false,
                        [single] => single.value,
                        multiple => presence_live(multiple),
                    };
                    let undo_prior = if prior.len() > 1 {
                        restore_multiple_versions(
                            &mut record.alternatives.presence,
                            &self.causal,
                            target,
                            prior,
                        )
                    } else {
                        // Scope the inverse write to `target` so concurrent alternatives
                        // observed by the Undo remain intact.
                        let target_only = BTreeSet::from([target]);
                        assign_register(
                            &mut record.alternatives.presence,
                            &self.causal,
                            undo_op,
                            inverse,
                            &target_only,
                        )
                    };
                    record.edge.lifecycle = lifecycle(presence_live(&record.alternatives.presence));
                    self.effects
                        .entry(undo_op)
                        .or_default()
                        .push(AppliedEffect::EdgePresence {
                            id: *id,
                            prior: undo_prior,
                            new_value: inverse,
                        });
                }
                AppliedEffect::EdgeFrom { id, prior } => {
                    let Some(record) = self.edges.get_mut(id) else {
                        continue;
                    };
                    if newer_observed_edit_exists(
                        &record.alternatives.from,
                        &self.causal,
                        target,
                        undo_op,
                    ) {
                        continue;
                    }
                    let undo_prior = invert_register(
                        &mut record.alternatives.from,
                        &self.causal,
                        undo_op,
                        target,
                        prior,
                        None,
                    );
                    if let Some(&w) = winner(&record.alternatives.from) {
                        record.edge.from = w;
                    }
                    self.effects
                        .entry(undo_op)
                        .or_default()
                        .push(AppliedEffect::EdgeFrom {
                            id: *id,
                            prior: undo_prior,
                        });
                }
                AppliedEffect::EdgeTo { id, prior } => {
                    let Some(record) = self.edges.get_mut(id) else {
                        continue;
                    };
                    if newer_observed_edit_exists(
                        &record.alternatives.to,
                        &self.causal,
                        target,
                        undo_op,
                    ) {
                        continue;
                    }
                    let undo_prior = invert_register(
                        &mut record.alternatives.to,
                        &self.causal,
                        undo_op,
                        target,
                        prior,
                        None,
                    );
                    if let Some(&w) = winner(&record.alternatives.to) {
                        record.edge.to = w;
                    }
                    self.effects
                        .entry(undo_op)
                        .or_default()
                        .push(AppliedEffect::EdgeTo {
                            id: *id,
                            prior: undo_prior,
                        });
                }
                AppliedEffect::EdgeKind { id, prior } => {
                    let Some(record) = self.edges.get_mut(id) else {
                        continue;
                    };
                    if newer_observed_edit_exists(
                        &record.alternatives.kind,
                        &self.causal,
                        target,
                        undo_op,
                    ) {
                        continue;
                    }
                    let undo_prior = invert_register(
                        &mut record.alternatives.kind,
                        &self.causal,
                        undo_op,
                        target,
                        prior,
                        None,
                    );
                    if let Some(&w) = winner(&record.alternatives.kind) {
                        record.edge.kind = w;
                    }
                    self.effects
                        .entry(undo_op)
                        .or_default()
                        .push(AppliedEffect::EdgeKind {
                            id: *id,
                            prior: undo_prior,
                        });
                }
                AppliedEffect::EdgeDetails { id, prior } => {
                    let Some(record) = self.edges.get_mut(id) else {
                        continue;
                    };
                    if newer_observed_edit_exists(
                        &record.alternatives.details,
                        &self.causal,
                        target,
                        undo_op,
                    ) {
                        continue;
                    }
                    let undo_prior = invert_register(
                        &mut record.alternatives.details,
                        &self.causal,
                        undo_op,
                        target,
                        prior,
                        Some(None),
                    );
                    record.edge.details = winner(&record.alternatives.details).cloned().flatten();
                    self.effects
                        .entry(undo_op)
                        .or_default()
                        .push(AppliedEffect::EdgeDetails {
                            id: *id,
                            prior: undo_prior,
                        });
                }
                AppliedEffect::KindLabel { id, prior } => {
                    let Some(state) = self.kinds.get_mut(id) else {
                        continue;
                    };
                    if newer_observed_edit_exists(&state.kind.labels, &self.causal, target, undo_op)
                    {
                        continue;
                    }
                    let undo_prior = invert_register(
                        &mut state.kind.labels,
                        &self.causal,
                        undo_op,
                        target,
                        prior,
                        None,
                    );
                    self.effects
                        .entry(undo_op)
                        .or_default()
                        .push(AppliedEffect::KindLabel {
                            id: *id,
                            prior: undo_prior,
                        });
                }
                AppliedEffect::KindPresence {
                    id,
                    prior,
                    new_value: _,
                } => {
                    let Some(state) = self.kinds.get_mut(id) else {
                        continue;
                    };
                    if newer_observed_edit_exists(&state.presence, &self.causal, target, undo_op) {
                        continue;
                    }
                    let inverse = match prior.as_slice() {
                        [] => false,
                        [single] => single.value,
                        multiple => presence_live(multiple),
                    };
                    let undo_prior = if prior.len() > 1 {
                        restore_multiple_versions(&mut state.presence, &self.causal, target, prior)
                    } else {
                        // Scope the inverse write to `target` so concurrent alternatives
                        // observed by the Undo remain intact.
                        let target_only = BTreeSet::from([target]);
                        assign_register(
                            &mut state.presence,
                            &self.causal,
                            undo_op,
                            inverse,
                            &target_only,
                        )
                    };
                    state.kind.lifecycle = lifecycle(presence_live(&state.presence));
                    self.effects
                        .entry(undo_op)
                        .or_default()
                        .push(AppliedEffect::KindPresence {
                            id: *id,
                            prior: undo_prior,
                            new_value: inverse,
                        });
                }
            }
        }
    }
}

impl EdgeReplay for EdgeState {
    type Command = EdgeCommand;
    type Error = EdgeError;

    fn apply_edge(
        &mut self,
        operation: OperationId,
        command: &Self::Command,
    ) -> Result<(), Self::Error> {
        // Use stored dependencies when checking a replayed operation ID for
        // idempotency; derive dependencies from current tips only for new ops.
        let deps = self
            .causal
            .deps
            .get(&operation)
            .cloned()
            .unwrap_or_else(|| self.tips.clone());
        self.apply_edge_with_dependencies(operation, deps, command)
    }
}

#[derive(Clone, Debug)]
enum EdgeReplayStage {
    CopyLegacyPending {
        cursor: Option<OpId>,
    },
    CopyGraphPending {
        cursor: Option<GraphOpId>,
    },
    ScanUndoneLegacy {
        cursor: Option<OpId>,
    },
    ScanLegacy {
        cursor: Option<OpId>,
    },
    ScanCommands {
        cursor: Option<GraphOpId>,
    },
    CollectUndoOps {
        cursor: Option<OperationId>,
    },
    ScanCancelledUndos {
        cursor: Option<OperationId>,
    },
    ComputeTips {
        op_cursor: Option<OperationId>,
        dep_cursor: Option<OperationId>,
    },
    ApplyOps {
        cursor: Option<OperationId>,
    },
    Done,
}

/// Bounded, resumable stepper for deterministic edge replay.
pub(crate) struct EdgeReplayStepper {
    stage: EdgeReplayStage,
    pending: BTreeSet<OperationId>,
    undone_legacy: BTreeSet<OpId>,
    undone_legacy_pairs: BTreeMap<EdgeId, BTreeSet<OperationId>>,
    causal: CausalGraph,
    legacy_actions: BTreeMap<OperationId, LegacyEdgeAction>,
    graph_actions: BTreeMap<OperationId, Vec<EdgeCommand>>,
    undo_ops: BTreeSet<OperationId>,
    cancelled_undos: BTreeSet<OperationId>,
    tips_non_tips: BTreeSet<OperationId>,
    state: EdgeState,
}

impl EdgeReplayStepper {
    pub(crate) fn new() -> Self {
        Self {
            stage: EdgeReplayStage::CopyLegacyPending { cursor: None },
            pending: BTreeSet::new(),
            undone_legacy: BTreeSet::new(),
            undone_legacy_pairs: BTreeMap::new(),
            causal: CausalGraph::default(),
            legacy_actions: BTreeMap::new(),
            graph_actions: BTreeMap::new(),
            undo_ops: BTreeSet::new(),
            cancelled_undos: BTreeSet::new(),
            tips_non_tips: BTreeSet::new(),
            state: EdgeState::default(),
        }
    }

    fn from_ready(
        causal: CausalGraph,
        legacy_actions: BTreeMap<OperationId, LegacyEdgeAction>,
        graph_actions: BTreeMap<OperationId, Vec<EdgeCommand>>,
        pending: BTreeSet<OperationId>,
    ) -> Self {
        Self {
            stage: EdgeReplayStage::CollectUndoOps { cursor: None },
            pending,
            undone_legacy: BTreeSet::new(),
            undone_legacy_pairs: BTreeMap::new(),
            causal,
            legacy_actions,
            graph_actions,
            undo_ops: BTreeSet::new(),
            cancelled_undos: BTreeSet::new(),
            tips_non_tips: BTreeSet::new(),
            state: EdgeState::default(),
        }
    }

    #[cfg(test)]
    pub(crate) fn stage_name(&self) -> &'static str {
        match self.stage {
            EdgeReplayStage::CopyLegacyPending { .. } => "CopyLegacyPending",
            EdgeReplayStage::CopyGraphPending { .. } => "CopyGraphPending",
            EdgeReplayStage::ScanUndoneLegacy { .. } => "ScanUndoneLegacy",
            EdgeReplayStage::ScanLegacy { .. } => "ScanLegacy",
            EdgeReplayStage::ScanCommands { .. } => "ScanCommands",
            EdgeReplayStage::CollectUndoOps { .. } => "CollectUndoOps",
            EdgeReplayStage::ScanCancelledUndos { .. } => "ScanCancelledUndos",
            EdgeReplayStage::ComputeTips { .. } => "ComputeTips",
            EdgeReplayStage::ApplyOps { .. } => "ApplyOps",
            EdgeReplayStage::Done => "Done",
        }
    }

    pub(crate) fn step(
        &mut self,
        history: Option<&History>,
        budget: usize,
        cancel: &CancelHandle,
    ) -> Result<StepStatus<EdgeState>, EdgeError> {
        self.step_inner(history, budget, cancel, |_| {})
    }

    #[cfg(test)]
    pub(crate) fn step_with_unit_hook(
        &mut self,
        history: Option<&History>,
        budget: usize,
        cancel: &CancelHandle,
        on_unit: impl FnMut(usize),
    ) -> Result<StepStatus<EdgeState>, EdgeError> {
        self.step_inner(history, budget, cancel, on_unit)
    }

    fn step_inner(
        &mut self,
        history: Option<&History>,
        budget: usize,
        cancel: &CancelHandle,
        mut on_unit: impl FnMut(usize),
    ) -> Result<StepStatus<EdgeState>, EdgeError> {
        assert!(budget >= 1, "a step budget must be at least 1");
        if cancel.is_cancelled() {
            return Ok(StepStatus::More { units: 0 });
        }

        let mut units = 0;
        while units < budget {
            if cancel.is_cancelled() {
                return Ok(StepStatus::More { units });
            }
            let units_before = units;

            match self.stage {
                EdgeReplayStage::CopyLegacyPending { ref mut cursor } => {
                    let Some(history) = history else {
                        self.stage = EdgeReplayStage::CollectUndoOps { cursor: None };
                        continue;
                    };
                    let bound = match *cursor {
                        Some(last) => (Bound::Excluded(last), Bound::Unbounded),
                        None => (Bound::Unbounded, Bound::Unbounded),
                    };
                    if let Some(&id) = history.legacy_pending.range(bound).next() {
                        self.pending.insert(OperationId::Legacy(id));
                        *cursor = Some(id);
                        units += 1;
                    } else {
                        self.stage = EdgeReplayStage::CopyGraphPending { cursor: None };
                    }
                }
                EdgeReplayStage::CopyGraphPending { ref mut cursor } => {
                    let Some(history) = history else {
                        self.stage = EdgeReplayStage::CollectUndoOps { cursor: None };
                        continue;
                    };
                    let bound = match *cursor {
                        Some(last) => (Bound::Excluded(last), Bound::Unbounded),
                        None => (Bound::Unbounded, Bound::Unbounded),
                    };
                    if let Some(&id) = history.graph_pending.range(bound).next() {
                        self.pending.insert(OperationId::Graph(id));
                        *cursor = Some(id);
                        units += 1;
                    } else {
                        self.stage = EdgeReplayStage::ScanUndoneLegacy { cursor: None };
                    }
                }
                EdgeReplayStage::ScanUndoneLegacy { ref mut cursor } => {
                    let Some(history) = history else {
                        self.stage = EdgeReplayStage::CollectUndoOps { cursor: None };
                        continue;
                    };
                    let bound = match *cursor {
                        Some(last) => (Bound::Unbounded, Bound::Excluded(last)),
                        None => (Bound::Unbounded, Bound::Unbounded),
                    };
                    if let Some((&id, edit)) = history.legacy.range(bound).next_back() {
                        *cursor = Some(id);
                        units += 1;
                        if !history.legacy_pending.contains(&id)
                            && !self.undone_legacy.contains(&id)
                            && let Change::Undo { target } = edit.change
                        {
                            self.undone_legacy.insert(target);
                        }
                    } else {
                        self.stage = EdgeReplayStage::ScanLegacy { cursor: None };
                    }
                }
                EdgeReplayStage::ScanLegacy { ref mut cursor } => {
                    let Some(history) = history else {
                        self.stage = EdgeReplayStage::CollectUndoOps { cursor: None };
                        continue;
                    };
                    let bound = match *cursor {
                        Some(last) => (Bound::Excluded(last), Bound::Unbounded),
                        None => (Bound::Unbounded, Bound::Unbounded),
                    };
                    if let Some((&id, edit)) = history.legacy.range(bound).next() {
                        *cursor = Some(id);
                        units += 1;
                        if history.legacy_pending.contains(&id) {
                            on_unit(units);
                            continue;
                        }
                        let op_id = OperationId::Legacy(id);
                        let deps = edit
                            .dependencies
                            .iter()
                            .copied()
                            .map(OperationId::Legacy)
                            .collect();
                        self.causal.insert(op_id, deps);

                        if let Some(&(_, role)) = history.members.get(&id)
                            && matches!(role, LegacyRole::Mirror | LegacyRole::CompatibilityOnly)
                        {
                            // Canonical meaning lives in the graph command; skip mirrors.
                            on_unit(units);
                            continue;
                        }
                        if self.undone_legacy.contains(&id) {
                            match &edit.change {
                                Change::SetLink { node, target, .. } => {
                                    self.undone_legacy_pairs
                                        .entry(EdgeId::Legacy {
                                            from: *node,
                                            to: *target,
                                        })
                                        .or_default()
                                        .insert(op_id);
                                }
                                Change::NoteCards {
                                    node, added_links, ..
                                } => {
                                    for &target in added_links {
                                        self.undone_legacy_pairs
                                            .entry(EdgeId::Legacy {
                                                from: *node,
                                                to: target,
                                            })
                                            .or_default()
                                            .insert(op_id);
                                    }
                                }
                                _ => {}
                            }
                            on_unit(units);
                            continue;
                        }
                        match &edit.change {
                            Change::SetLink {
                                node,
                                target,
                                present,
                            } => {
                                self.legacy_actions.insert(
                                    op_id,
                                    LegacyEdgeAction::SetLink {
                                        from: *node,
                                        to: *target,
                                        present: *present,
                                    },
                                );
                            }
                            Change::NoteCards {
                                node, added_links, ..
                            } if !added_links.is_empty() => {
                                self.legacy_actions.insert(
                                    op_id,
                                    LegacyEdgeAction::AddLinks {
                                        from: *node,
                                        targets: added_links.clone(),
                                    },
                                );
                            }
                            _ => {}
                        }
                    } else {
                        self.stage = EdgeReplayStage::ScanCommands { cursor: None };
                    }
                }
                EdgeReplayStage::ScanCommands { ref mut cursor } => {
                    let Some(history) = history else {
                        self.stage = EdgeReplayStage::ScanCancelledUndos { cursor: None };
                        continue;
                    };
                    let bound = match *cursor {
                        Some(last) => (Bound::Excluded(last), Bound::Unbounded),
                        None => (Bound::Unbounded, Bound::Unbounded),
                    };
                    if let Some((&id, command)) = history.commands.range(bound).next() {
                        *cursor = Some(id);
                        units += 1;
                        if history.graph_pending.contains(&id) {
                            on_unit(units);
                            continue;
                        }
                        let op_id = OperationId::Graph(id);
                        let mut deps = command.dependencies.clone();
                        for member in &command.legacy {
                            deps.insert(OperationId::Legacy(member.id));
                        }
                        self.causal.insert(op_id, deps);

                        let mut edge_commands = Vec::new();
                        for subchange in &command.changes {
                            if subchange.domain == Domain::Edges {
                                edge_commands.push(EdgeCommand::from_subchange(subchange)?);
                            }
                        }
                        if !edge_commands.is_empty() {
                            if edge_commands
                                .iter()
                                .any(|cmd| matches!(cmd, EdgeCommand::Undo { .. }))
                            {
                                self.undo_ops.insert(op_id);
                            }
                            self.graph_actions.insert(op_id, edge_commands);
                        }
                    } else {
                        self.stage = EdgeReplayStage::ScanCancelledUndos { cursor: None };
                    }
                }
                EdgeReplayStage::CollectUndoOps { ref mut cursor } => {
                    let bound = match *cursor {
                        Some(last) => (Bound::Excluded(last), Bound::Unbounded),
                        None => (Bound::Unbounded, Bound::Unbounded),
                    };
                    if let Some((&op, cmds)) = self.graph_actions.range(bound).next() {
                        *cursor = Some(op);
                        units += 1;
                        if cmds
                            .iter()
                            .any(|cmd| matches!(cmd, EdgeCommand::Undo { .. }))
                        {
                            self.undo_ops.insert(op);
                        }
                    } else {
                        self.stage = EdgeReplayStage::ScanCancelledUndos { cursor: None };
                    }
                }
                EdgeReplayStage::ScanCancelledUndos { ref mut cursor } => {
                    let bound = match *cursor {
                        Some(last) => (Bound::Unbounded, Bound::Excluded(last)),
                        None => (Bound::Unbounded, Bound::Unbounded),
                    };
                    if let Some((&op, cmds)) = self.graph_actions.range(bound).next_back() {
                        *cursor = Some(op);
                        units += 1;
                        if !self.cancelled_undos.contains(&op) {
                            for cmd in cmds {
                                // Only an unfiltered Redo cancels the whole earlier Undo. A Redo
                                // filtered to one edge inverts just that edge's effects when it
                                // is applied, so the earlier Undo must still run in full.
                                if let EdgeCommand::Undo { target, edge: None } = cmd
                                    && self.undo_ops.contains(target)
                                    && self.causal.depends_on(op, *target)
                                {
                                    self.cancelled_undos.insert(*target);
                                }
                            }
                        }
                    } else {
                        self.state = EdgeState {
                            pending: std::mem::take(&mut self.pending),
                            ..EdgeState::default()
                        };
                        self.stage = EdgeReplayStage::ComputeTips {
                            op_cursor: None,
                            dep_cursor: None,
                        };
                    }
                }
                EdgeReplayStage::ComputeTips {
                    ref mut op_cursor,
                    ref mut dep_cursor,
                } => {
                    let next_dep = op_cursor.and_then(|op| {
                        let deps = self.causal.deps.get(&op)?;
                        let dep_bound = match *dep_cursor {
                            Some(last) => (Bound::Excluded(last), Bound::Unbounded),
                            None => (Bound::Unbounded, Bound::Unbounded),
                        };
                        deps.range(dep_bound).next().copied()
                    });
                    if let Some(dep) = next_dep {
                        *dep_cursor = Some(dep);
                        units += 1;
                        self.tips_non_tips.insert(dep);
                        self.state.tips.remove(&dep);
                    } else {
                        let op_bound = match *op_cursor {
                            Some(last) => (Bound::Excluded(last), Bound::Unbounded),
                            None => (Bound::Unbounded, Bound::Unbounded),
                        };
                        if let Some((&next_op, _)) = self.causal.deps.range(op_bound).next() {
                            *op_cursor = Some(next_op);
                            *dep_cursor = None;
                            units += 1;
                            if !self.tips_non_tips.contains(&next_op) {
                                self.state.tips.insert(next_op);
                            }
                        } else if let Some(_removed) = self.tips_non_tips.pop_first() {
                            units += 1;
                        } else {
                            self.state.causal = std::mem::take(&mut self.causal);
                            self.stage = EdgeReplayStage::ApplyOps { cursor: None };
                        }
                    }
                }
                EdgeReplayStage::ApplyOps { ref mut cursor } => {
                    let bound = match *cursor {
                        Some(last) => (Bound::Excluded(last), Bound::Unbounded),
                        None => (Bound::Unbounded, Bound::Unbounded),
                    };
                    let next_legacy = self.legacy_actions.range(bound).next().map(|(&op, _)| op);
                    let next_graph = self.graph_actions.range(bound).next().map(|(&op, _)| op);
                    let next_op = match (next_legacy, next_graph) {
                        (Some(a), Some(b)) => Some(a.min(b)),
                        (Some(a), None) => Some(a),
                        (None, Some(b)) => Some(b),
                        (None, None) => None,
                    };

                    if let Some(op) = next_op {
                        *cursor = Some(op);
                        units += 1;
                        if let Some(action) = self.legacy_actions.get(&op) {
                            match action {
                                LegacyEdgeAction::SetLink { from, to, present } => {
                                    self.state.apply_legacy_link(op, *from, *to, *present);
                                }
                                LegacyEdgeAction::AddLinks { from, targets } => {
                                    for &target in targets {
                                        self.state.apply_legacy_link(op, *from, target, true);
                                    }
                                }
                            }
                        }
                        if let Some(commands) = self.graph_actions.get(&op) {
                            let is_cancelled_undo = self.cancelled_undos.contains(&op);
                            for command in commands {
                                let skip_undo = is_cancelled_undo
                                    && matches!(command, EdgeCommand::Undo { .. });
                                self.state.reconstruct_undone_legacy_if_needed(
                                    op,
                                    command,
                                    &self.undone_legacy_pairs,
                                );
                                self.state.apply_command_internal(op, command, skip_undo)?;
                            }
                        }
                    } else {
                        self.stage = EdgeReplayStage::Done;
                        return Ok(StepStatus::Done {
                            value: std::mem::take(&mut self.state),
                            units,
                        });
                    }
                }
                EdgeReplayStage::Done => {
                    return Ok(StepStatus::Done {
                        value: std::mem::take(&mut self.state),
                        units,
                    });
                }
            }
            if units > units_before {
                on_unit(units);
            }
        }

        Ok(StepStatus::More { units })
    }
}

fn replay_ready_operations(
    causal: CausalGraph,
    legacy_actions: BTreeMap<OperationId, LegacyEdgeAction>,
    graph_actions: BTreeMap<OperationId, Vec<EdgeCommand>>,
    pending: BTreeSet<OperationId>,
) -> Result<EdgeState, EdgeError> {
    let mut stepper = EdgeReplayStepper::from_ready(causal, legacy_actions, graph_actions, pending);
    run_to_completion(UNBOUNDED, &CancelHandle::default(), |b, c| {
        stepper.step(None, b, c)
    })
}

fn assign_register<T: Clone>(
    versions: &mut Vec<Version<T>>,
    causal: &CausalGraph,
    operation: OperationId,
    value: T,
    resolves: &BTreeSet<OperationId>,
) -> Vec<Version<T>> {
    versions.retain(|existing| existing.origin != operation);
    let mut kept = Vec::with_capacity(versions.len() + 1);
    let mut superseded = Vec::new();
    for existing in versions.drain(..) {
        let should_supersede = if resolves.is_empty() {
            causal.depends_on(operation, existing.origin)
        } else {
            resolves.contains(&existing.origin) && causal.depends_on(operation, existing.origin)
        };
        if should_supersede {
            superseded.push(existing);
        } else {
            kept.push(existing);
        }
    }
    kept.push(Version {
        origin: operation,
        value,
    });
    kept.sort_by_key(|version| version.origin);
    *versions = kept;
    superseded
}

fn newer_observed_edit_exists<T>(
    versions: &[Version<T>],
    causal: &CausalGraph,
    target: OperationId,
    undo_op: OperationId,
) -> bool {
    versions.iter().any(|version| {
        version.origin != target
            && causal.depends_on(version.origin, target)
            && causal.depends_on(undo_op, version.origin)
    })
}

fn restore_multiple_versions<T: Clone>(
    versions: &mut Vec<Version<T>>,
    causal: &CausalGraph,
    target: OperationId,
    prior: &[Version<T>],
) -> Vec<Version<T>> {
    let mut removed = Vec::new();
    versions.retain(|v| {
        if v.origin == target {
            removed.push(v.clone());
            false
        } else {
            true
        }
    });
    for restored in prior {
        let dominated = versions
            .iter()
            .any(|v| causal.depends_on(v.origin, restored.origin));
        if !dominated && !versions.iter().any(|v| v.origin == restored.origin) {
            versions.push(restored.clone());
        }
    }
    versions.sort_by_key(|v| v.origin);
    removed
}

fn invert_register<T: Clone>(
    versions: &mut Vec<Version<T>>,
    causal: &CausalGraph,
    undo_op: OperationId,
    target: OperationId,
    prior: &[Version<T>],
    empty_fallback: Option<T>,
) -> Vec<Version<T>> {
    // Supersede only the target's own version: alternatives the target did
    // not change stay, so a partial resolution's undo keeps the conflict.
    let target_only = BTreeSet::from([target]);
    match prior {
        [] => match empty_fallback {
            Some(fallback) => assign_register(versions, causal, undo_op, fallback, &target_only),
            None => Vec::new(),
        },
        [single] => assign_register(
            versions,
            causal,
            undo_op,
            single.value.clone(),
            &target_only,
        ),
        multiple => restore_multiple_versions(versions, causal, target, multiple),
    }
}

fn winner<T>(versions: &[Version<T>]) -> Option<&T> {
    versions.last().map(|version| &version.value)
}

fn presence_live(versions: &[Version<bool>]) -> bool {
    versions.iter().any(|version| version.value)
}

fn lifecycle(live: bool) -> Lifecycle {
    if live {
        Lifecycle::Live
    } else {
        Lifecycle::Removed
    }
}

#[cfg(test)]
mod step_tests;

#[cfg(test)]
mod rc36_tests {
    use super::*;

    #[test]
    fn rc36_cr250_004() {
        let mut graph = EdgeGraph::default();
        let op1 = OperationId::Graph(GraphOpId {
            clock: 1,
            device: 1,
        });
        let op2 = OperationId::Graph(GraphOpId {
            clock: 2,
            device: 1,
        });
        let edge_id = EdgeId::Created(Creation {
            operation: GraphOpId {
                clock: 1,
                device: 1,
            },
            slot: 0,
        });
        let a = NodeId::Note(OpId {
            clock: 1,
            device: 1,
        });
        let b = NodeId::Note(OpId {
            clock: 2,
            device: 1,
        });
        graph
            .insert(
                op1,
                BTreeSet::new(),
                vec![EdgeCommand::CreateEdge {
                    id: edge_id,
                    from: a,
                    to: b,
                    kind: EdgeKind::Plain,
                    details: None,
                }],
            )
            .expect("insert create");

        let mut state = graph.replay().expect("replay");
        assert!(state.edge(edge_id).expect("edge exists").is_live());

        state
            .apply_edge(
                op2,
                &EdgeCommand::DeleteEdge {
                    id: edge_id,
                    observed: BTreeSet::new(),
                },
            )
            .expect("apply_edge delete");
        assert!(
            !state.edge(edge_id).expect("edge exists").is_live(),
            "deleting a replayed edge via apply_edge must supersede the create"
        );
    }

    #[test]
    fn rc36_cr250_011() {
        let mut state = EdgeState::default();
        let a = NodeId::Note(OpId {
            clock: 1,
            device: 1,
        });
        let missing = NodeId::Note(OpId {
            clock: 99,
            device: 1,
        });
        let kind_op = GraphOpId {
            clock: 1,
            device: 1,
        };
        let kind_id = Creation {
            operation: kind_op,
            slot: 0,
        };
        state
            .apply_edge(
                OperationId::Graph(kind_op),
                &EdgeCommand::CreateKind {
                    id: kind_id,
                    label: "cites".into(),
                },
            )
            .expect("create kind");

        // Lower EdgeId with Named kind (higher in EdgeKind ordering than Plain).
        let op_low = GraphOpId {
            clock: 2,
            device: 1,
        };
        let edge_low = EdgeId::Created(Creation {
            operation: op_low,
            slot: 0,
        });
        state
            .apply_edge(
                OperationId::Graph(op_low),
                &EdgeCommand::CreateEdge {
                    id: edge_low,
                    from: a,
                    to: missing,
                    kind: EdgeKind::Named(kind_id),
                    details: None,
                },
            )
            .expect("create named edge");

        // Higher EdgeId with Plain kind (lower in EdgeKind ordering than Named).
        let op_high = GraphOpId {
            clock: 3,
            device: 1,
        };
        let edge_high = EdgeId::Created(Creation {
            operation: op_high,
            slot: 0,
        });
        state
            .apply_edge(
                OperationId::Graph(op_high),
                &EdgeCommand::CreateEdge {
                    id: edge_high,
                    from: a,
                    to: missing,
                    kind: EdgeKind::Plain,
                    details: None,
                },
            )
            .expect("create plain edge");

        assert!(edge_low < edge_high);
        let dir = EndpointDirectory::default();
        let ids: Vec<EdgeId> = state
            .unresolved_edges(&dir)
            .into_iter()
            .map(|e| e.record.edge.id)
            .collect();
        assert_eq!(ids, vec![edge_low, edge_high]);
    }

    #[test]
    fn rc36_cr250_003() {
        let mut state = EdgeState::default();
        let a = NodeId::Note(OpId {
            clock: 1,
            device: 1,
        });
        let b = NodeId::Note(OpId {
            clock: 2,
            device: 1,
        });
        let create_op = OperationId::Graph(GraphOpId {
            clock: 1,
            device: 1,
        });
        let missing_op = OperationId::Graph(GraphOpId {
            clock: 2,
            device: 2,
        });
        let delete_op = OperationId::Graph(GraphOpId {
            clock: 3,
            device: 1,
        });
        let edge_id = EdgeId::Created(Creation {
            operation: GraphOpId {
                clock: 1,
                device: 1,
            },
            slot: 0,
        });
        state
            .apply_edge_with_dependencies(
                create_op,
                BTreeSet::new(),
                &EdgeCommand::CreateEdge {
                    id: edge_id,
                    from: a,
                    to: b,
                    kind: EdgeKind::Plain,
                    details: None,
                },
            )
            .expect("create edge");

        let delete_cmd = EdgeCommand::DeleteEdge {
            id: edge_id,
            observed: BTreeSet::new(),
        };
        let err = state.apply_edge_with_dependencies(
            delete_op,
            BTreeSet::from([create_op, missing_op]),
            &delete_cmd,
        );
        assert!(
            matches!(err, Err(EdgeError::InvalidDependency(op)) if op == delete_op),
            "delete with missing dependency must be rejected, got {err:?}"
        );
        assert!(
            state.edge(edge_id).expect("edge exists").is_live(),
            "edge must stay live when delete is rejected for missing dependency"
        );

        // Once the missing operation arrives, retrying the same delete succeeds.
        let kind_id = Creation {
            operation: GraphOpId {
                clock: 2,
                device: 2,
            },
            slot: 0,
        };
        state
            .apply_edge_with_dependencies(
                missing_op,
                BTreeSet::new(),
                &EdgeCommand::CreateKind {
                    id: kind_id,
                    label: "note".into(),
                },
            )
            .expect("apply missing op");
        state
            .apply_edge_with_dependencies(
                delete_op,
                BTreeSet::from([create_op, missing_op]),
                &delete_cmd,
            )
            .expect("retry delete once dependency is ready");
        assert!(!state.edge(edge_id).expect("edge exists").is_live());
    }

    #[test]
    fn rc36_cr250_012() {
        let mut state = EdgeState::default();
        let a = NodeId::Note(OpId {
            clock: 1,
            device: 1,
        });
        let b = NodeId::Note(OpId {
            clock: 2,
            device: 1,
        });
        let op1 = OperationId::Graph(GraphOpId {
            clock: 1,
            device: 1,
        });
        let edge_id = EdgeId::Created(Creation {
            operation: GraphOpId {
                clock: 1,
                device: 1,
            },
            slot: 0,
        });
        let create_cmd = EdgeCommand::CreateEdge {
            id: edge_id,
            from: a,
            to: b,
            kind: EdgeKind::Plain,
            details: None,
        };
        state
            .apply_edge_with_dependencies(op1, BTreeSet::new(), &create_cmd)
            .expect("create edge");

        // Exact duplicate retry is accepted without mutating state.
        state
            .apply_edge_with_dependencies(op1, BTreeSet::new(), &create_cmd)
            .expect("exact duplicate retry should be accepted");
        assert!(state.edge(edge_id).expect("edge exists").is_live());

        // Reusing the same operation ID with a different command must fail with ReusedOperation.
        let delete_cmd = EdgeCommand::DeleteEdge {
            id: edge_id,
            observed: BTreeSet::new(),
        };
        let err = state.apply_edge_with_dependencies(op1, BTreeSet::new(), &delete_cmd);
        assert!(
            matches!(err, Err(EdgeError::ReusedOperation(op)) if op == op1),
            "reusing operation ID with different command must return ReusedOperation, got {err:?}"
        );
        assert!(
            state.edge(edge_id).expect("edge exists").is_live(),
            "edge must stay live after rejected operation reuse"
        );
    }

    #[test]
    fn rc36_cr250_013() {
        let mut state = EdgeState::default();
        let a = NodeId::Note(OpId {
            clock: 1,
            device: 1,
        });
        let b = NodeId::Note(OpId {
            clock: 2,
            device: 1,
        });
        let kind_op = GraphOpId {
            clock: 1,
            device: 1,
        };
        let kind_id = Creation {
            operation: kind_op,
            slot: 0,
        };
        state
            .apply_edge(
                OperationId::Graph(kind_op),
                &EdgeCommand::CreateKind {
                    id: kind_id,
                    label: "links".into(),
                },
            )
            .expect("create kind");

        let edge_op = GraphOpId {
            clock: 2,
            device: 1,
        };
        let edge_id = EdgeId::Created(Creation {
            operation: edge_op,
            slot: 0,
        });
        state
            .apply_edge(
                OperationId::Graph(edge_op),
                &EdgeCommand::CreateEdge {
                    id: edge_id,
                    from: a,
                    to: b,
                    kind: EdgeKind::Named(kind_id),
                    details: None,
                },
            )
            .expect("create edge");

        // Restore an already-live edge, then undo that Restore: edge must stay live.
        let restore_edge_op = OperationId::Graph(GraphOpId {
            clock: 3,
            device: 1,
        });
        state
            .apply_edge(
                restore_edge_op,
                &EdgeCommand::RestoreEdge {
                    id: edge_id,
                    observed: BTreeSet::new(),
                },
            )
            .expect("restore live edge");
        state
            .apply_edge(
                OperationId::Graph(GraphOpId {
                    clock: 4,
                    device: 1,
                }),
                &EdgeCommand::Undo {
                    target: restore_edge_op,
                    edge: None,
                },
            )
            .expect("undo restore edge");
        assert!(
            state.edge(edge_id).expect("edge exists").is_live(),
            "undoing Restore of an already-live edge must keep it live"
        );

        // Restore an already-live kind, then undo that Restore: kind must stay live.
        let restore_kind_op = OperationId::Graph(GraphOpId {
            clock: 5,
            device: 1,
        });
        state
            .apply_edge(
                restore_kind_op,
                &EdgeCommand::RestoreKind {
                    id: kind_id,
                    observed: BTreeSet::new(),
                },
            )
            .expect("restore live kind");
        state
            .apply_edge(
                OperationId::Graph(GraphOpId {
                    clock: 6,
                    device: 1,
                }),
                &EdgeCommand::Undo {
                    target: restore_kind_op,
                    edge: None,
                },
            )
            .expect("undo restore kind");
        assert_eq!(
            state.named_kind(kind_id).expect("kind exists").lifecycle,
            Lifecycle::Live,
            "undoing Restore of an already-live kind must keep it live"
        );

        // Undoing a creation (no prior value) must still tombstone it.
        let edge2_op = GraphOpId {
            clock: 7,
            device: 1,
        };
        let edge2_id = EdgeId::Created(Creation {
            operation: edge2_op,
            slot: 0,
        });
        state
            .apply_edge(
                OperationId::Graph(edge2_op),
                &EdgeCommand::CreateEdge {
                    id: edge2_id,
                    from: b,
                    to: a,
                    kind: EdgeKind::Plain,
                    details: None,
                },
            )
            .expect("create edge 2");
        state
            .apply_edge(
                OperationId::Graph(GraphOpId {
                    clock: 8,
                    device: 1,
                }),
                &EdgeCommand::Undo {
                    target: OperationId::Graph(edge2_op),
                    edge: None,
                },
            )
            .expect("undo create edge 2");
        assert!(
            !state.edge(edge2_id).expect("edge 2 exists").is_live(),
            "undoing CreateEdge must still tombstone it"
        );
    }
}
