//! Deterministic causal replay for plain and named edges, kind labels,
//! independent deletion/restoration, causal alternatives, and targeted Undo.

use std::collections::{BTreeMap, BTreeSet};

use crate::graph::edges::{
    DirectedEdge, Direction, Edge, EdgeAlternatives, EdgeCommand, EdgeError, EdgeId, EdgeKind,
    EdgeRecord, EdgeReplay, EndpointDirectory, NamedKind,
};
use crate::graph::publication::{Domain, History, LegacyRole};
use crate::graph::{Creation, Lifecycle, OperationId, Version};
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
        let mut pending = BTreeSet::new();
        pending.extend(
            history
                .legacy_pending
                .iter()
                .copied()
                .map(OperationId::Legacy),
        );
        pending.extend(
            history
                .graph_pending
                .iter()
                .copied()
                .map(OperationId::Graph),
        );

        // Walk ready v1 edits backwards to resolve v1 Undo (and Undo-of-Undo),
        // matching `model::Model::snapshot`.
        let mut undone_legacy = BTreeSet::<OpId>::new();
        for (&id, edit) in history.legacy.iter().rev() {
            if history.legacy_pending.contains(&id) || undone_legacy.contains(&id) {
                continue;
            }
            if let Change::Undo { target } = edit.change {
                undone_legacy.insert(target);
            }
        }

        let mut causal = CausalGraph::default();
        let mut legacy_actions = BTreeMap::new();
        for (&id, edit) in &history.legacy {
            if history.legacy_pending.contains(&id) {
                continue;
            }
            let op_id = OperationId::Legacy(id);
            let deps = edit
                .dependencies
                .iter()
                .copied()
                .map(OperationId::Legacy)
                .collect();
            causal.insert(op_id, deps);

            if undone_legacy.contains(&id) {
                continue;
            }
            if let Some(&(_, role)) = history.members.get(&id)
                && matches!(role, LegacyRole::Mirror | LegacyRole::CompatibilityOnly)
            {
                // Canonical meaning lives in the graph command; skip mirrors.
                continue;
            }
            match &edit.change {
                Change::SetLink {
                    node,
                    target,
                    present,
                } => {
                    legacy_actions.insert(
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
                    legacy_actions.insert(
                        op_id,
                        LegacyEdgeAction::AddLinks {
                            from: *node,
                            targets: added_links.clone(),
                        },
                    );
                }
                _ => {}
            }
        }

        let mut graph_actions = BTreeMap::new();
        for (&id, command) in &history.commands {
            if history.graph_pending.contains(&id) {
                continue;
            }
            let op_id = OperationId::Graph(id);
            let mut deps = command.dependencies.clone();
            for member in &command.legacy {
                deps.insert(OperationId::Legacy(member.id));
            }
            causal.insert(op_id, deps);

            let mut edge_commands = Vec::new();
            for subchange in &command.changes {
                if subchange.domain == Domain::Edges {
                    edge_commands.push(EdgeCommand::from_subchange(subchange)?);
                }
            }
            if !edge_commands.is_empty() {
                graph_actions.insert(op_id, edge_commands);
            }
        }

        replay_ready_operations(causal, legacy_actions, graph_actions, pending)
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
        let mut results: Vec<_> = self
            .edges
            .values()
            .filter(|record| record.is_live())
            .map(|record| self.build_directed(record, Direction::Outgoing, directory))
            .filter(DirectedEdge::is_unresolved)
            .collect();
        results.sort_by(|left, right| {
            (
                left.record.edge.kind,
                left.from.resolved,
                left.to.resolved,
                left.record.edge.id,
            )
                .cmp(&(
                    right.record.edge.kind,
                    right.from.resolved,
                    right.to.resolved,
                    right.record.edge.id,
                ))
        });
        results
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
        if dependencies
            .iter()
            .any(|dependency| dependency.clock() >= operation.clock())
        {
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
                if cancelled_undo {
                    return Ok(());
                }
                // Undoing another Undo is handled via `cancelled_undos` in full
                // replay; for direct incremental `apply_edge` calls, invert the
                // recorded effects of the target undo operation if present.
                if let Some(target_effects) = self.effects.get(target).cloned() {
                    self.invert_effects(operation, *target, *edge, &target_effects);
                }
            }
        }
        Ok(())
    }

    fn invert_effects(
        &mut self,
        undo_op: OperationId,
        target: OperationId,
        edge_filter: Option<EdgeId>,
        target_effects: &[AppliedEffect],
    ) {
        let empty = BTreeSet::new();
        for effect in target_effects {
            if !effect.matches_edge(edge_filter) {
                continue;
            }
            match effect {
                AppliedEffect::EdgePresence {
                    id,
                    prior,
                    new_value,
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
                    let inverse = !*new_value;
                    let undo_prior = if prior.len() > 1 {
                        restore_multiple_versions(
                            &mut record.alternatives.presence,
                            &self.causal,
                            target,
                            prior,
                        )
                    } else {
                        assign_register(
                            &mut record.alternatives.presence,
                            &self.causal,
                            undo_op,
                            inverse,
                            &empty,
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
                    new_value,
                } => {
                    let Some(state) = self.kinds.get_mut(id) else {
                        continue;
                    };
                    if newer_observed_edit_exists(&state.presence, &self.causal, target, undo_op) {
                        continue;
                    }
                    let inverse = !*new_value;
                    let undo_prior = if prior.len() > 1 {
                        restore_multiple_versions(&mut state.presence, &self.causal, target, prior)
                    } else {
                        assign_register(&mut state.presence, &self.causal, undo_op, inverse, &empty)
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
        let deps = self.tips.clone();
        self.apply_edge_with_dependencies(operation, deps, command)
    }
}

fn replay_ready_operations(
    causal: CausalGraph,
    legacy_actions: BTreeMap<OperationId, LegacyEdgeAction>,
    graph_actions: BTreeMap<OperationId, Vec<EdgeCommand>>,
    pending: BTreeSet<OperationId>,
) -> Result<EdgeState, EdgeError> {
    // Identify Undo operations that target another Undo (Redo) by walking in
    // reverse OperationId order, so Undo-of-Undo cleanly restores the original.
    let undo_ops: BTreeSet<OperationId> = graph_actions
        .iter()
        .filter_map(|(&op, cmds)| {
            cmds.iter()
                .any(|cmd| matches!(cmd, EdgeCommand::Undo { .. }))
                .then_some(op)
        })
        .collect();
    let mut cancelled_undos = BTreeSet::new();
    for (&op, cmds) in graph_actions.iter().rev() {
        if cancelled_undos.contains(&op) {
            continue;
        }
        for cmd in cmds {
            // Only an unfiltered Redo cancels the whole earlier Undo. A Redo
            // filtered to one edge inverts just that edge's effects when it
            // is applied, so the earlier Undo must still run in full.
            if let EdgeCommand::Undo { target, edge: None } = cmd
                && undo_ops.contains(target)
                && causal.depends_on(op, *target)
            {
                cancelled_undos.insert(*target);
            }
        }
    }

    let mut all_ops = BTreeSet::new();
    all_ops.extend(legacy_actions.keys().copied());
    all_ops.extend(graph_actions.keys().copied());

    let mut state = EdgeState {
        causal,
        pending,
        ..EdgeState::default()
    };

    for op in all_ops {
        if let Some(action) = legacy_actions.get(&op) {
            match action {
                LegacyEdgeAction::SetLink { from, to, present } => {
                    state.apply_legacy_link(op, *from, *to, *present);
                }
                LegacyEdgeAction::AddLinks { from, targets } => {
                    for &target in targets {
                        state.apply_legacy_link(op, *from, target, true);
                    }
                }
            }
        }
        if let Some(commands) = graph_actions.get(&op) {
            let is_cancelled_undo = cancelled_undos.contains(&op);
            for command in commands {
                let skip_undo = is_cancelled_undo && matches!(command, EdgeCommand::Undo { .. });
                state.apply_command_internal(op, command, skip_undo)?;
            }
        }
    }

    Ok(state)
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
