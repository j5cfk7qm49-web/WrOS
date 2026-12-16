use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound;

use crate::graph::publication::{Domain, History};
use crate::graph::query::CancelHandle;
use crate::graph::step::{StepStatus, UNBOUNDED, run_to_completion};
use crate::graph::taxonomy::commands::{MismatchedRelation, TaxonomyCommand, TaxonomyError};
use crate::graph::taxonomy::cycle::{
    CycleConflict, CycleGraphKind, EdgeCandidate, ResolvedGraph, ResolvedGraphStepper,
};
use crate::graph::taxonomy::{
    Assignment, Relation, RelationId, TagDefinition, TagId, TaxonomyReplay, TypeDefinition, TypeId,
};
use crate::graph::{GraphOpId, Lifecycle, OperationId, Version};
use crate::model::NodeId;
use crate::model::legacy::LegacyLift;

/// Causal definition state for a type or tag, preserving concurrent define vs
/// retire alternatives until an edit explicitly observes them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DefinitionRecord<Id> {
    pub id: Id,
    legacy_baseline: Option<Lifecycle>,
    versions: BTreeMap<OperationId, Lifecycle>,
    superseded: BTreeSet<OperationId>,
}

impl<Id: Copy> DefinitionRecord<Id> {
    fn new(id: Id) -> Self {
        Self {
            id,
            legacy_baseline: None,
            versions: BTreeMap::new(),
            superseded: BTreeSet::new(),
        }
    }

    fn apply(
        &mut self,
        operation: OperationId,
        lifecycle: Lifecycle,
        observed: &BTreeSet<OperationId>,
    ) {
        self.versions.insert(operation, lifecycle);
        self.superseded.extend(observed.iter().copied());
    }

    fn seed(&mut self, lifecycle: Lifecycle) {
        self.legacy_baseline = Some(lifecycle);
    }

    /// Causally maximal lifecycle versions from graph operations, ordered by
    /// [`OperationId`].
    pub fn lifecycle_versions(&self) -> Vec<Version<Lifecycle>> {
        self.versions
            .iter()
            .filter(|(op, _)| !self.superseded.contains(op))
            .map(|(&origin, &value)| Version { origin, value })
            .collect()
    }

    /// Effective lifecycle: live if any causally maximal graph version is live,
    /// falling back to the legacy baseline when no graph definition operations
    /// have been applied.
    pub fn lifecycle(&self) -> Lifecycle {
        let versions = self.lifecycle_versions();
        if versions.is_empty() {
            return self.legacy_baseline.unwrap_or(Lifecycle::Removed);
        }
        if versions
            .iter()
            .any(|version| version.value == Lifecycle::Live)
        {
            Lifecycle::Live
        } else {
            Lifecycle::Removed
        }
    }

    /// True when concurrent define and retire operations remain unresolved.
    pub fn has_conflict(&self) -> bool {
        let versions = self.lifecycle_versions();
        versions.iter().any(|v| v.value == Lifecycle::Live)
            && versions.iter().any(|v| v.value == Lifecycle::Removed)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct AssignmentRecord {
    id: RelationId,
    relation: Relation,
    additions: BTreeSet<OperationId>,
    removed_additions: BTreeSet<OperationId>,
    removals: BTreeSet<OperationId>,
    superseded: BTreeSet<OperationId>,
}

impl AssignmentRecord {
    fn new(id: RelationId, relation: Relation) -> Self {
        Self {
            id,
            relation,
            additions: BTreeSet::new(),
            removed_additions: BTreeSet::new(),
            removals: BTreeSet::new(),
            superseded: BTreeSet::new(),
        }
    }

    fn from_legacy(assignment: &Assignment) -> Self {
        let mut record = Self::new(assignment.id, assignment.relation);
        for &op in &assignment.observed_additions {
            record.additions.insert(op);
        }
        for version in &assignment.presence {
            if version.value {
                record.additions.insert(version.origin);
            } else {
                record.removals.insert(version.origin);
            }
        }
        record
    }

    fn apply_add(&mut self, operation: OperationId, observed: &BTreeSet<OperationId>) {
        self.additions.insert(operation);
        self.superseded.extend(observed.iter().copied());
    }

    fn apply_remove(&mut self, operation: OperationId, observed: &BTreeSet<OperationId>) {
        self.removals.insert(operation);
        self.removed_additions.extend(observed.iter().copied());
        self.superseded.extend(observed.iter().copied());
    }

    fn observed_additions(&self) -> BTreeSet<OperationId> {
        self.additions
            .difference(&self.removed_additions)
            .copied()
            .collect()
    }

    fn presence(&self) -> Vec<Version<bool>> {
        let mut by_origin: BTreeMap<OperationId, bool> = BTreeMap::new();
        for &op in &self.removals {
            if !self.superseded.contains(&op) {
                by_origin.insert(op, false);
            }
        }
        for &op in &self.additions {
            if !self.superseded.contains(&op) && !self.removed_additions.contains(&op) {
                by_origin.insert(op, true);
            }
        }
        by_origin
            .into_iter()
            .map(|(origin, value)| Version { origin, value })
            .collect()
    }

    fn lifecycle(&self) -> Lifecycle {
        if self.observed_additions().is_empty() {
            Lifecycle::Removed
        } else {
            Lifecycle::Live
        }
    }

    fn max_live_addition(&self) -> Option<OperationId> {
        self.observed_additions().into_iter().next_back()
    }

    fn to_assignment(&self) -> Assignment {
        let observed_additions = self.observed_additions();
        let lifecycle = if observed_additions.is_empty() {
            Lifecycle::Removed
        } else {
            Lifecycle::Live
        };
        Assignment {
            id: self.id,
            relation: self.relation,
            observed_additions,
            presence: self.presence(),
            lifecycle,
        }
    }

    fn has_presence_conflict(&self) -> bool {
        let presence = self.presence();
        presence.iter().any(|v| v.value) && presence.iter().any(|v| !v.value)
    }
}

/// Deterministic reference replay state for Brain types, tags, memberships,
/// and independent type-extension / tag-parentage hierarchies.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TaxonomyState {
    types: BTreeMap<TypeId, DefinitionRecord<TypeId>>,
    tags: BTreeMap<TagId, DefinitionRecord<TagId>>,
    assignments: BTreeMap<RelationId, AssignmentRecord>,
    type_graph: ResolvedGraph<TypeId>,
    tag_graph: ResolvedGraph<TagId>,
}

impl TaxonomyState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Seed taxonomy state from a Session 1 [`LegacyLift`], keeping legacy tags
    /// and their [`TypeId::LegacyCompanion`] types distinct and identifiable.
    pub fn from_legacy_lift(lift: &LegacyLift) -> Self {
        let mut stepper = TaxonomyReplayStepper::from_legacy_lift();
        run_to_completion(UNBOUNDED, &CancelHandle::default(), |b, c| {
            stepper.step(Some(lift), None, b, c)
        })
        .unwrap_or_default()
    }

    /// Replay all ready [`Domain::Taxonomy`] subchanges from a [`History`].
    /// Pending commands are skipped; unsupported payload versions return an error.
    pub fn apply_history_commands(&mut self, history: &History) -> Result<(), TaxonomyError> {
        let mut stepper = TaxonomyReplayStepper::for_history_commands(std::mem::take(self));
        let result = run_to_completion(UNBOUNDED, &CancelHandle::default(), |b, c| {
            stepper.step(None, Some(history), b, c)
        });
        match result {
            Ok(state) => {
                *self = state;
                Ok(())
            }
            Err(err) => {
                *self = stepper.into_partial_state();
                Err(err)
            }
        }
    }

    /// Validate a local command against the current admitted hierarchy graphs
    /// before publishing. Refuses self-cycles and edges that would close a cycle
    /// in their respective graph (type extension and tag parentage are checked
    /// independently).
    pub fn validate_local(&self, command: &TaxonomyCommand) -> Result<(), TaxonomyError> {
        match command {
            TaxonomyCommand::AddAssignment { id, relation, .. } => {
                if let Some(existing) = self.assignments.get(id)
                    && existing.relation != *relation
                {
                    return Err(TaxonomyError::MismatchedRelation(Box::new(
                        MismatchedRelation {
                            id: *id,
                            existing: existing.relation,
                            incoming: *relation,
                        },
                    )));
                }
                match *relation {
                    Relation::TypeExtension { child, parent } => {
                        if child == parent {
                            return Err(TaxonomyError::SelfCycle {
                                graph: CycleGraphKind::TypeExtension,
                                node: format!("{child:?}"),
                            });
                        }
                        if self.type_graph.find_parent_path(parent, child).is_some() {
                            return Err(TaxonomyError::WouldCreateCycle {
                                graph: CycleGraphKind::TypeExtension,
                                child: format!("{child:?}"),
                                parent: format!("{parent:?}"),
                            });
                        }
                    }
                    Relation::TagParentage { child, parent } => {
                        if child == parent {
                            return Err(TaxonomyError::SelfCycle {
                                graph: CycleGraphKind::TagParentage,
                                node: format!("{child:?}"),
                            });
                        }
                        if self.tag_graph.find_parent_path(parent, child).is_some() {
                            return Err(TaxonomyError::WouldCreateCycle {
                                graph: CycleGraphKind::TagParentage,
                                child: format!("{child:?}"),
                                parent: format!("{parent:?}"),
                            });
                        }
                    }
                    Relation::TypeMembership { .. } | Relation::TagMembership { .. } => {}
                }
            }
            TaxonomyCommand::RemoveAssignment { id, relation, .. } => {
                if let Some(existing) = self.assignments.get(id)
                    && existing.relation != *relation
                {
                    return Err(TaxonomyError::MismatchedRelation(Box::new(
                        MismatchedRelation {
                            id: *id,
                            existing: existing.relation,
                            incoming: *relation,
                        },
                    )));
                }
            }
            TaxonomyCommand::DefineType { .. }
            | TaxonomyCommand::RetireType { .. }
            | TaxonomyCommand::DefineTag { .. }
            | TaxonomyCommand::RetireTag { .. } => {}
        }
        Ok(())
    }

    pub fn type_definition(&self, id: TypeId) -> Option<TypeDefinition> {
        self.types.get(&id).map(|record| TypeDefinition {
            id: record.id,
            lifecycle: record.lifecycle(),
        })
    }

    pub fn type_record(&self, id: TypeId) -> Option<&DefinitionRecord<TypeId>> {
        self.types.get(&id)
    }

    pub fn type_definitions(&self) -> BTreeMap<TypeId, TypeDefinition> {
        self.types
            .iter()
            .map(|(&id, record)| {
                (
                    id,
                    TypeDefinition {
                        id,
                        lifecycle: record.lifecycle(),
                    },
                )
            })
            .collect()
    }

    pub fn tag_definition(&self, id: TagId) -> Option<TagDefinition> {
        self.tags.get(&id).map(|record| TagDefinition {
            id: record.id,
            lifecycle: record.lifecycle(),
        })
    }

    pub fn tag_record(&self, id: TagId) -> Option<&DefinitionRecord<TagId>> {
        self.tags.get(&id)
    }

    pub fn tag_definitions(&self) -> BTreeMap<TagId, TagDefinition> {
        self.tags
            .iter()
            .map(|(&id, record)| {
                (
                    id,
                    TagDefinition {
                        id,
                        lifecycle: record.lifecycle(),
                    },
                )
            })
            .collect()
    }

    pub fn assignment(&self, id: RelationId) -> Option<Assignment> {
        self.assignments
            .get(&id)
            .map(AssignmentRecord::to_assignment)
    }

    pub fn assignments(&self) -> BTreeMap<RelationId, Assignment> {
        self.assignments
            .iter()
            .map(|(&id, record)| (id, record.to_assignment()))
            .collect()
    }

    /// Assignments with unresolved concurrent add/remove presence alternatives.
    pub fn conflicting_assignments(&self) -> Vec<Assignment> {
        self.assignments
            .values()
            .filter(|record| record.has_presence_conflict())
            .map(AssignmentRecord::to_assignment)
            .collect()
    }

    /// Returns all currently live addition operation IDs for `id`, ready to pass
    /// as `observed` in a [`TaxonomyCommand::RemoveAssignment`].
    pub fn observed_additions(&self, id: RelationId) -> BTreeSet<OperationId> {
        self.assignments
            .get(&id)
            .map(AssignmentRecord::observed_additions)
            .unwrap_or_default()
    }

    /// Live direct types assigned to `item`.
    pub fn direct_types(&self, item: NodeId) -> BTreeSet<TypeId> {
        self.assignments
            .values()
            .filter(|record| record.lifecycle() == Lifecycle::Live)
            .filter_map(|record| match record.relation {
                Relation::TypeMembership {
                    item: target,
                    member_of,
                } if target == item => Some(member_of),
                _ => None,
            })
            .collect()
    }

    /// Direct admitted parent types extended by `ty`.
    pub fn direct_type_parents(&self, ty: TypeId) -> BTreeSet<TypeId> {
        self.type_graph.direct_parents(ty)
    }

    /// Direct admitted child types that extend `ty`.
    pub fn direct_type_children(&self, ty: TypeId) -> BTreeSet<TypeId> {
        self.type_graph.direct_children(ty)
    }

    /// Strict inferred ancestor types of `ty` in the admitted extension DAG.
    pub fn type_ancestors(&self, ty: TypeId) -> BTreeSet<TypeId> {
        self.type_graph.ancestors(ty)
    }

    /// All simple inheritance routes from `child` up to `ancestor` in the
    /// admitted type-extension DAG (for example, both branches of a diamond).
    pub fn type_inheritance_routes(&self, child: TypeId, ancestor: TypeId) -> Vec<Vec<TypeId>> {
        self.type_graph.all_parent_paths(child, ancestor)
    }

    /// Effective types of `item` (direct types plus all inferred ancestors),
    /// deduplicated and sorted in deterministic [`TypeId`] order.
    pub fn effective_types(&self, item: NodeId) -> Vec<TypeId> {
        let mut effective = BTreeSet::new();
        for direct in self.direct_types(item) {
            effective.insert(direct);
            effective.extend(self.type_ancestors(direct));
        }
        effective.into_iter().collect()
    }

    /// Items with direct membership in `ty`.
    pub fn items_with_direct_type(&self, ty: TypeId) -> BTreeSet<NodeId> {
        self.assignments
            .values()
            .filter(|record| record.lifecycle() == Lifecycle::Live)
            .filter_map(|record| match record.relation {
                Relation::TypeMembership { item, member_of } if member_of == ty => Some(item),
                _ => None,
            })
            .collect()
    }

    /// Items whose effective types include `ty` (direct or via inheritance).
    pub fn items_with_effective_type(&self, ty: TypeId) -> BTreeSet<NodeId> {
        let mut matching_types = self.type_graph.descendants(ty);
        matching_types.insert(ty);
        self.assignments
            .values()
            .filter(|record| record.lifecycle() == Lifecycle::Live)
            .filter_map(|record| match record.relation {
                Relation::TypeMembership { item, member_of }
                    if matching_types.contains(&member_of) =>
                {
                    Some(item)
                }
                _ => None,
            })
            .collect()
    }

    /// Live direct tags assigned to `item`.
    pub fn direct_tags(&self, item: NodeId) -> BTreeSet<TagId> {
        self.assignments
            .values()
            .filter(|record| record.lifecycle() == Lifecycle::Live)
            .filter_map(|record| match record.relation {
                Relation::TagMembership { item: target, tag } if target == item => Some(tag),
                _ => None,
            })
            .collect()
    }

    /// Direct admitted parent tags of `tag`.
    pub fn direct_tag_parents(&self, tag: TagId) -> BTreeSet<TagId> {
        self.tag_graph.direct_parents(tag)
    }

    /// Direct admitted subtags of `tag`.
    pub fn direct_tag_children(&self, tag: TagId) -> BTreeSet<TagId> {
        self.tag_graph.direct_children(tag)
    }

    /// Strict ancestor tags of `tag` in the admitted tag-parentage DAG.
    pub fn tag_ancestors(&self, tag: TagId) -> BTreeSet<TagId> {
        self.tag_graph.ancestors(tag)
    }

    /// Strict subtags of `tag` in the admitted tag-parentage DAG.
    pub fn tag_descendants(&self, tag: TagId) -> BTreeSet<TagId> {
        self.tag_graph.descendants(tag)
    }

    /// True when `tag` is `ancestor` itself or a subtag of `ancestor` (matches
    /// the query predicate `tag_under(tag, ancestor)`).
    pub fn tag_under(&self, tag: TagId, ancestor: TagId) -> bool {
        tag == ancestor || self.tag_ancestors(tag).contains(&ancestor)
    }

    /// Items with `tag`. When `include_subtags` is true, also includes items
    /// carrying any admitted descendant subtag of `tag`.
    pub fn items_with_tag(&self, tag: TagId, include_subtags: bool) -> BTreeSet<NodeId> {
        let mut matching_tags = BTreeSet::new();
        matching_tags.insert(tag);
        if include_subtags {
            matching_tags.extend(self.tag_descendants(tag));
        }
        self.assignments
            .values()
            .filter(|record| record.lifecycle() == Lifecycle::Live)
            .filter_map(|record| match record.relation {
                Relation::TagMembership {
                    item,
                    tag: assigned,
                } if matching_tags.contains(&assigned) => Some(item),
                _ => None,
            })
            .collect()
    }

    /// Cycle-causing type-extension candidates withheld from the visible type
    /// hierarchy, kept for conflict inspection and recovery.
    pub fn type_cycle_conflicts(&self) -> &[CycleConflict<TypeId>] {
        &self.type_graph.conflicts
    }

    /// Cycle-causing tag-parentage candidates withheld from the visible tag
    /// hierarchy, kept for conflict inspection and recovery.
    pub fn tag_cycle_conflicts(&self) -> &[CycleConflict<TagId>] {
        &self.tag_graph.conflicts
    }

    /// Cursor-friendly read-only walk over raw assignments, used by
    /// `FieldReplayStepper` to index `direct_types_by_item` without cloning.
    #[allow(dead_code)]
    pub(crate) fn next_assignment_after(
        &self,
        cursor: Option<RelationId>,
    ) -> Option<(RelationId, Relation, Lifecycle)> {
        let bound = match cursor {
            Some(last) => (Bound::Excluded(last), Bound::Unbounded),
            None => (Bound::Unbounded, Bound::Unbounded),
        };
        self.assignments
            .range(bound)
            .next()
            .map(|(&id, rec)| (id, rec.relation, rec.lifecycle()))
    }

    pub(crate) fn type_definitions_after(
        &self,
        cursor: Option<TypeId>,
    ) -> impl Iterator<Item = (TypeId, TypeDefinition)> + '_ {
        let bound = match cursor {
            Some(last) => (Bound::Excluded(last), Bound::Unbounded),
            None => (Bound::Unbounded, Bound::Unbounded),
        };
        self.types.range(bound).map(|(&id, record)| {
            (
                id,
                TypeDefinition {
                    id,
                    lifecycle: record.lifecycle(),
                },
            )
        })
    }

    pub(crate) fn tag_definitions_after(
        &self,
        cursor: Option<TagId>,
    ) -> impl Iterator<Item = (TagId, TagDefinition)> + '_ {
        let bound = match cursor {
            Some(last) => (Bound::Excluded(last), Bound::Unbounded),
            None => (Bound::Unbounded, Bound::Unbounded),
        };
        self.tags.range(bound).map(|(&id, record)| {
            (
                id,
                TagDefinition {
                    id,
                    lifecycle: record.lifecycle(),
                },
            )
        })
    }

    pub(crate) fn assignments_after(
        &self,
        cursor: Option<RelationId>,
    ) -> impl Iterator<Item = (RelationId, Assignment)> + '_ {
        let bound = match cursor {
            Some(last) => (Bound::Excluded(last), Bound::Unbounded),
            None => (Bound::Unbounded, Bound::Unbounded),
        };
        self.assignments
            .range(bound)
            .map(|(&id, record)| (id, record.to_assignment()))
    }

    fn apply_taxonomy_without_recompute(
        &mut self,
        operation: OperationId,
        command: &TaxonomyCommand,
    ) -> Result<(), TaxonomyError> {
        match command {
            TaxonomyCommand::DefineType { id, observed } => {
                self.types
                    .entry(*id)
                    .or_insert_with(|| DefinitionRecord::new(*id))
                    .apply(operation, Lifecycle::Live, observed);
            }
            TaxonomyCommand::RetireType { id, observed } => {
                self.types
                    .entry(*id)
                    .or_insert_with(|| DefinitionRecord::new(*id))
                    .apply(operation, Lifecycle::Removed, observed);
            }
            TaxonomyCommand::DefineTag { id, observed } => {
                self.tags
                    .entry(*id)
                    .or_insert_with(|| DefinitionRecord::new(*id))
                    .apply(operation, Lifecycle::Live, observed);
            }
            TaxonomyCommand::RetireTag { id, observed } => {
                self.tags
                    .entry(*id)
                    .or_insert_with(|| DefinitionRecord::new(*id))
                    .apply(operation, Lifecycle::Removed, observed);
            }
            TaxonomyCommand::AddAssignment {
                id,
                relation,
                observed,
            } => {
                if let Some(existing) = self.assignments.get(id)
                    && existing.relation != *relation
                {
                    return Err(TaxonomyError::MismatchedRelation(Box::new(
                        MismatchedRelation {
                            id: *id,
                            existing: existing.relation,
                            incoming: *relation,
                        },
                    )));
                }
                let record = self
                    .assignments
                    .entry(*id)
                    .or_insert_with(|| AssignmentRecord::new(*id, *relation));
                record.apply_add(operation, observed);
            }
            TaxonomyCommand::RemoveAssignment {
                id,
                relation,
                observed,
            } => {
                if let Some(existing) = self.assignments.get(id)
                    && existing.relation != *relation
                {
                    return Err(TaxonomyError::MismatchedRelation(Box::new(
                        MismatchedRelation {
                            id: *id,
                            existing: existing.relation,
                            incoming: *relation,
                        },
                    )));
                }
                let record = self
                    .assignments
                    .entry(*id)
                    .or_insert_with(|| AssignmentRecord::new(*id, *relation));
                record.apply_remove(operation, observed);
            }
        }
        Ok(())
    }

    fn recompute_graphs(&mut self) {
        let mut type_candidates = Vec::new();
        let mut tag_candidates = Vec::new();

        for record in self.assignments.values() {
            let Some(origin) = record.max_live_addition() else {
                continue;
            };
            match record.relation {
                Relation::TypeExtension { child, parent } => {
                    type_candidates.push(EdgeCandidate {
                        id: record.id,
                        child,
                        parent,
                        origin,
                    });
                }
                Relation::TagParentage { child, parent } => {
                    tag_candidates.push(EdgeCandidate {
                        id: record.id,
                        child,
                        parent,
                        origin,
                    });
                }
                Relation::TypeMembership { .. } | Relation::TagMembership { .. } => {}
            }
        }

        self.type_graph = ResolvedGraph::resolve(type_candidates);
        self.tag_graph = ResolvedGraph::resolve(tag_candidates);
    }
}

impl TaxonomyReplay for TaxonomyState {
    type Command = TaxonomyCommand;
    type Error = TaxonomyError;

    fn apply_taxonomy(
        &mut self,
        operation: OperationId,
        command: &Self::Command,
    ) -> Result<(), Self::Error> {
        self.apply_taxonomy_without_recompute(operation, command)?;
        if matches!(
            command,
            TaxonomyCommand::AddAssignment {
                relation: Relation::TypeExtension { .. } | Relation::TagParentage { .. },
                ..
            } | TaxonomyCommand::RemoveAssignment {
                relation: Relation::TypeExtension { .. } | Relation::TagParentage { .. },
                ..
            }
        ) {
            self.recompute_graphs();
        }
        Ok(())
    }
}

enum TaxonomyReplayStage {
    SeedLegacyTags { cursor: Option<TagId> },
    SeedLegacyCompanionTypes { cursor: Option<TypeId> },
    SeedLegacyAssignments { cursor: Option<RelationId> },
    ApplyCommands { cursor: Option<GraphOpId> },
    CollectGraphCandidates { cursor: Option<RelationId> },
    ResolveTypeGraph(ResolvedGraphStepper<TypeId>),
    ResolveTagGraph(ResolvedGraphStepper<TagId>),
    Done,
}

/// Bounded, resumable stepper for taxonomy replay and deferred hierarchy
/// graph resolution.
pub(crate) struct TaxonomyReplayStepper {
    stage: TaxonomyReplayStage,
    state: TaxonomyState,
    type_candidates: Vec<EdgeCandidate<TypeId>>,
    tag_candidates: Vec<EdgeCandidate<TagId>>,
}

impl TaxonomyReplayStepper {
    // Wired into BoundedRebuilder in step 4 of the round-124 plan.
    #[allow(dead_code)]
    pub(crate) fn new() -> Self {
        Self {
            stage: TaxonomyReplayStage::SeedLegacyTags { cursor: None },
            state: TaxonomyState::new(),
            type_candidates: Vec::new(),
            tag_candidates: Vec::new(),
        }
    }

    pub(crate) fn from_legacy_lift() -> Self {
        Self {
            stage: TaxonomyReplayStage::SeedLegacyTags { cursor: None },
            state: TaxonomyState::new(),
            type_candidates: Vec::new(),
            tag_candidates: Vec::new(),
        }
    }

    pub(crate) fn for_history_commands(state: TaxonomyState) -> Self {
        Self {
            stage: TaxonomyReplayStage::ApplyCommands { cursor: None },
            state,
            type_candidates: Vec::new(),
            tag_candidates: Vec::new(),
        }
    }

    fn into_partial_state(self) -> TaxonomyState {
        self.state
    }

    #[cfg(test)]
    pub(crate) fn stage_name(&self) -> &'static str {
        match self.stage {
            TaxonomyReplayStage::SeedLegacyTags { .. } => "SeedLegacyTags",
            TaxonomyReplayStage::SeedLegacyCompanionTypes { .. } => "SeedLegacyCompanionTypes",
            TaxonomyReplayStage::SeedLegacyAssignments { .. } => "SeedLegacyAssignments",
            TaxonomyReplayStage::ApplyCommands { .. } => "ApplyCommands",
            TaxonomyReplayStage::CollectGraphCandidates { .. } => "CollectGraphCandidates",
            TaxonomyReplayStage::ResolveTypeGraph(_) => "ResolveTypeGraph",
            TaxonomyReplayStage::ResolveTagGraph(_) => "ResolveTagGraph",
            TaxonomyReplayStage::Done => "Done",
        }
    }

    pub(crate) fn step(
        &mut self,
        lift: Option<&LegacyLift>,
        history: Option<&History>,
        budget: usize,
        cancel: &CancelHandle,
    ) -> Result<StepStatus<TaxonomyState>, TaxonomyError> {
        assert!(budget >= 1, "a step budget must be at least 1");
        if cancel.is_cancelled() {
            return Ok(StepStatus::More { units: 0 });
        }

        let mut units = 0;
        while units < budget {
            if cancel.is_cancelled() {
                return Ok(StepStatus::More { units });
            }

            match self.stage {
                TaxonomyReplayStage::SeedLegacyTags { ref mut cursor } => {
                    let Some(lift) = lift else {
                        self.stage = TaxonomyReplayStage::ApplyCommands { cursor: None };
                        continue;
                    };
                    let bound = match *cursor {
                        Some(last) => (Bound::Excluded(last), Bound::Unbounded),
                        None => (Bound::Unbounded, Bound::Unbounded),
                    };
                    if let Some((&id, def)) = lift.tags.range(bound).next() {
                        *cursor = Some(id);
                        units += 1;
                        self.state
                            .tags
                            .entry(id)
                            .or_insert_with(|| DefinitionRecord::new(id))
                            .seed(def.lifecycle);
                    } else {
                        self.stage = TaxonomyReplayStage::SeedLegacyCompanionTypes { cursor: None };
                    }
                }
                TaxonomyReplayStage::SeedLegacyCompanionTypes { ref mut cursor } => {
                    let Some(lift) = lift else {
                        self.stage = TaxonomyReplayStage::ApplyCommands { cursor: None };
                        continue;
                    };
                    let bound = match *cursor {
                        Some(last) => (Bound::Excluded(last), Bound::Unbounded),
                        None => (Bound::Unbounded, Bound::Unbounded),
                    };
                    if let Some((&id, def)) = lift.companion_types.range(bound).next() {
                        *cursor = Some(id);
                        units += 1;
                        self.state
                            .types
                            .entry(id)
                            .or_insert_with(|| DefinitionRecord::new(id))
                            .seed(def.lifecycle);
                    } else {
                        self.stage = TaxonomyReplayStage::SeedLegacyAssignments { cursor: None };
                    }
                }
                TaxonomyReplayStage::SeedLegacyAssignments { ref mut cursor } => {
                    let Some(lift) = lift else {
                        self.stage = TaxonomyReplayStage::ApplyCommands { cursor: None };
                        continue;
                    };
                    let bound = match *cursor {
                        Some(last) => (Bound::Excluded(last), Bound::Unbounded),
                        None => (Bound::Unbounded, Bound::Unbounded),
                    };
                    if let Some((&id, assignment)) = lift.assignments.range(bound).next() {
                        *cursor = Some(id);
                        units += 1;
                        self.state
                            .assignments
                            .insert(id, AssignmentRecord::from_legacy(assignment));
                    } else if history.is_some() {
                        self.stage = TaxonomyReplayStage::ApplyCommands { cursor: None };
                    } else {
                        self.stage = TaxonomyReplayStage::CollectGraphCandidates { cursor: None };
                    }
                }
                TaxonomyReplayStage::ApplyCommands { ref mut cursor } => {
                    let Some(history) = history else {
                        self.stage = TaxonomyReplayStage::CollectGraphCandidates { cursor: None };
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
                            continue;
                        }
                        let op = OperationId::Graph(id);
                        for subchange in &command.changes {
                            if subchange.domain != Domain::Taxonomy {
                                continue;
                            }
                            let decoded = TaxonomyCommand::from_subchange(subchange)?;
                            self.state.apply_taxonomy_without_recompute(op, &decoded)?;
                        }
                    } else {
                        self.stage = TaxonomyReplayStage::CollectGraphCandidates { cursor: None };
                    }
                }
                TaxonomyReplayStage::CollectGraphCandidates { ref mut cursor } => {
                    let bound = match *cursor {
                        Some(last) => (Bound::Excluded(last), Bound::Unbounded),
                        None => (Bound::Unbounded, Bound::Unbounded),
                    };
                    if let Some((&id, record)) = self.state.assignments.range(bound).next() {
                        *cursor = Some(id);
                        units += 1;
                        if let Some(origin) = record.max_live_addition() {
                            match record.relation {
                                Relation::TypeExtension { child, parent } => {
                                    self.type_candidates.push(EdgeCandidate {
                                        id: record.id,
                                        child,
                                        parent,
                                        origin,
                                    });
                                }
                                Relation::TagParentage { child, parent } => {
                                    self.tag_candidates.push(EdgeCandidate {
                                        id: record.id,
                                        child,
                                        parent,
                                        origin,
                                    });
                                }
                                Relation::TypeMembership { .. }
                                | Relation::TagMembership { .. } => {}
                            }
                        }
                    } else {
                        let type_stepper =
                            ResolvedGraphStepper::new(std::mem::take(&mut self.type_candidates));
                        self.stage = TaxonomyReplayStage::ResolveTypeGraph(type_stepper);
                    }
                }
                TaxonomyReplayStage::ResolveTypeGraph(ref mut type_stepper) => {
                    let remaining = budget - units;
                    match type_stepper.step(remaining, cancel) {
                        Ok(StepStatus::More { units: step_units }) => {
                            units += step_units;
                            return Ok(StepStatus::More { units });
                        }
                        Ok(StepStatus::Done {
                            value,
                            units: step_units,
                        }) => {
                            units += step_units;
                            self.state.type_graph = value;
                            let tag_stepper =
                                ResolvedGraphStepper::new(std::mem::take(&mut self.tag_candidates));
                            self.stage = TaxonomyReplayStage::ResolveTagGraph(tag_stepper);
                        }
                        Err(never) => match never {},
                    }
                }
                TaxonomyReplayStage::ResolveTagGraph(ref mut tag_stepper) => {
                    let remaining = budget - units;
                    match tag_stepper.step(remaining, cancel) {
                        Ok(StepStatus::More { units: step_units }) => {
                            units += step_units;
                            return Ok(StepStatus::More { units });
                        }
                        Ok(StepStatus::Done {
                            value,
                            units: step_units,
                        }) => {
                            units += step_units;
                            self.state.tag_graph = value;
                            self.stage = TaxonomyReplayStage::Done;
                            return Ok(StepStatus::Done {
                                value: std::mem::take(&mut self.state),
                                units,
                            });
                        }
                        Err(never) => match never {},
                    }
                }
                TaxonomyReplayStage::Done => {
                    return Ok(StepStatus::Done {
                        value: std::mem::take(&mut self.state),
                        units,
                    });
                }
            }
        }

        Ok(StepStatus::More { units })
    }
}

#[cfg(test)]
mod r124_tests;
