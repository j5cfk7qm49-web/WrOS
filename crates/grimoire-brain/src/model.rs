//! Independent reference model for the Brain storage tests.
//!
//! Rebuild the view from the operation graph. This is a correctness oracle for
//! the storage adapter, so it favors explicit replay over incremental updates.

#[cfg(test)]
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, btree_map::Entry};
use std::convert::Infallible;
use std::ops::Bound;

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use crate::graph::Creation;
use crate::graph::publication::History;
use crate::graph::query::CancelHandle;
use crate::graph::step::{StepStatus, UNBOUNDED, run_to_completion};
use crate::library::{Edition, EditionKey};
use crate::review::{Card, Review};
use crate::schema::{FieldSpec, SavedQuery, default_fields};

pub mod legacy;

/// A Lamport clock followed by a stable device ID for deterministic ties.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct OpId {
    pub clock: u64,
    pub device: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Builtin {
    Book,
    Article,
    Chapter,
    Lecture,
    Audio,
    Web,
    Concept,
    Person,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum NodeId {
    Note(OpId),
    Today(NaiveDate),
    Builtin(Builtin),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum FieldId {
    Custom(OpId),
    Builtin { tag: Builtin, slot: u16 },
    Graph(Creation),
}

/// A missing or stale sibling anchor appends to the destination.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Place {
    pub parent: Option<NodeId>,
    pub after: Option<NodeId>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Edit {
    pub id: OpId,
    pub dependencies: BTreeSet<OpId>,
    pub change: Change,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Change {
    Create {
        node: NodeId,
        place: Place,
    },
    /// The operation ID identifies both the new note and its initial token.
    CreateWithText {
        place: Place,
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tag: Option<NodeId>,
    },
    Move {
        node: NodeId,
        place: Place,
    },
    /// The edit ID identifies the inserted text token.
    InsertText {
        node: NodeId,
        after: Option<OpId>,
        text: String,
    },
    EditText {
        token: OpId,
        text: String,
    },
    /// Move the boundary token and everything after it into a new sibling.
    Split {
        at: OpId,
        right: NodeId,
    },
    Join {
        left: NodeId,
        right: NodeId,
    },
    SetField {
        node: NodeId,
        field: FieldId,
        value: Option<String>,
    },
    SetTag {
        node: NodeId,
        tag: NodeId,
        present: bool,
    },
    DefineField {
        tag: NodeId,
        field: FieldId,
        spec: FieldSpec,
    },
    SetLink {
        node: NodeId,
        target: NodeId,
        present: bool,
    },
    SetSearch {
        node: NodeId,
        query: Option<SavedQuery>,
    },
    /// Save text, its card IDs and any new links in one journal operation.
    NoteCards {
        node: NodeId,
        content: Box<Change>,
        cards: Vec<Card>,
        #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
        added_links: BTreeSet<NodeId>,
    },
    ReviewCard {
        review: Review,
    },
    /// Save a tagged work note and its first edition together.
    CreateWork {
        place: Place,
        edition: Edition,
    },
    PutEdition {
        key: EditionKey,
        edition: Edition,
    },
    /// Freeze the visible descendants in the deleting device's view.
    Delete {
        members: BTreeSet<NodeId>,
    },
    Restore {
        deletion: OpId,
    },
    Undo {
        target: OpId,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelError {
    ReusedId,
    InvalidDependency,
    UnobservedTarget,
    ForeignUndo,
    InvalidReview,
    InvalidCards,
    InvalidEdition,
    GraphFieldInLegacyEdit,
}

#[derive(Debug, Default)]
pub struct Model {
    edits: BTreeMap<OpId, StoredEdit>,
}

#[derive(Debug, PartialEq, Eq)]
struct StoredEdit {
    dependencies: Box<[OpId]>,
    change: Change,
}

impl Edit {
    pub(crate) fn content(&self) -> &Change {
        match &self.change {
            Change::NoteCards { content, .. } => content,
            change => change,
        }
    }

    pub(crate) fn validate(&self) -> Result<(), ModelError> {
        if self
            .dependencies
            .iter()
            .any(|dependency| dependency.clock >= self.id.clock)
        {
            return Err(ModelError::InvalidDependency);
        }
        match &self.change {
            Change::SetField {
                field: FieldId::Graph(_),
                ..
            }
            | Change::DefineField {
                field: FieldId::Graph(_),
                ..
            }
            | Change::SetSearch {
                query:
                    Some(SavedQuery::Field {
                        field: FieldId::Graph(_),
                        ..
                    }),
                ..
            } => return Err(ModelError::GraphFieldInLegacyEdit),
            Change::CreateWork { edition, .. } | Change::PutEdition { edition, .. }
                if !edition.is_valid() =>
            {
                return Err(ModelError::InvalidEdition);
            }
            Change::PutEdition { key, .. } if key.edition > self.id => {
                return Err(ModelError::InvalidEdition);
            }
            Change::ReviewCard { review } if !review.is_valid() => {
                return Err(ModelError::InvalidReview);
            }
            Change::NoteCards {
                node,
                content,
                cards,
                ..
            } => {
                let owns_text = match content.as_ref() {
                    Change::CreateWithText { .. } => *node == NodeId::Note(self.id),
                    Change::InsertText {
                        node: target,
                        after: None,
                        ..
                    } => node == target,
                    Change::EditText { .. } => true,
                    _ => false,
                };
                let identities: BTreeSet<_> = cards.iter().map(|card| card.id).collect();
                if !owns_text
                    || identities.len() != cards.len()
                    || identities.iter().any(|id| id.created > self.id)
                {
                    return Err(ModelError::InvalidCards);
                }
            }
            _ => {}
        }
        let target = match &self.change {
            Change::Undo { target } => {
                if self.id.device != target.device {
                    return Err(ModelError::ForeignUndo);
                }
                Some(target)
            }
            Change::Restore { deletion } => Some(deletion),
            _ => None,
        };
        if target.is_some_and(|target| !self.dependencies.contains(target)) {
            return Err(ModelError::UnobservedTarget);
        }
        Ok(())
    }
}

impl Model {
    pub fn insert(&mut self, edit: Edit) -> Result<(), ModelError> {
        edit.validate()?;
        let record = StoredEdit {
            dependencies: edit.dependencies.into_iter().collect(),
            change: edit.change,
        };
        match self.edits.entry(edit.id) {
            Entry::Vacant(slot) => {
                slot.insert(record);
            }
            Entry::Occupied(slot) if *slot.get() != record => return Err(ModelError::ReusedId),
            Entry::Occupied(_) => {}
        }
        Ok(())
    }

    fn depends_on(&self, edit: OpId, dependency: OpId) -> bool {
        if edit <= dependency {
            return false;
        }
        let Some(edit) = self.edits.get(&edit) else {
            return false;
        };
        if edit.dependencies.binary_search(&dependency).is_ok() {
            return true;
        }
        let mut visit = edit.dependencies.to_vec();
        let mut seen = BTreeSet::new();
        while let Some(id) = visit.pop() {
            if id <= dependency || !seen.insert(id) {
                continue;
            }
            if let Some(edit) = self.edits.get(&id) {
                if edit.dependencies.binary_search(&dependency).is_ok() {
                    return true;
                }
                visit.extend(edit.dependencies.iter().copied());
            }
        }
        false
    }

    pub fn snapshot(&self) -> Snapshot {
        let mut stepper = SnapshotStepper::new_for_model();
        let Ok(snapshot) =
            run_to_completion(UNBOUNDED, &CancelHandle::default(), |budget, cancel| {
                stepper.step_model(self, budget, cancel)
            });
        snapshot
    }
}

pub(crate) fn depends_on_legacy(
    legacy: &BTreeMap<OpId, Edit>,
    edit: OpId,
    dependency: OpId,
) -> bool {
    if edit <= dependency {
        return false;
    }
    let Some(edit) = legacy.get(&edit) else {
        return false;
    };
    if edit.dependencies.contains(&dependency) {
        return true;
    }
    let mut visit: Vec<OpId> = edit.dependencies.iter().copied().collect();
    let mut seen = BTreeSet::new();
    while let Some(id) = visit.pop() {
        if id <= dependency || !seen.insert(id) {
            continue;
        }
        if let Some(edit) = legacy.get(&id) {
            if edit.dependencies.contains(&dependency) {
                return true;
            }
            visit.extend(edit.dependencies.iter().copied());
        }
    }
    false
}

trait DependsOn {
    fn depends_on(&self, edit: OpId, dependency: OpId) -> bool;
}

impl DependsOn for Model {
    fn depends_on(&self, edit: OpId, dependency: OpId) -> bool {
        Model::depends_on(self, edit, dependency)
    }
}

impl DependsOn for BTreeMap<OpId, Edit> {
    fn depends_on(&self, edit: OpId, dependency: OpId) -> bool {
        depends_on_legacy(self, edit, dependency)
    }
}

#[derive(Debug)]
enum SnapshotStage {
    Validate { cursor: Option<OpId> },
    ModelPending { cursor: Option<OpId> },
    UndoRestore { cursor: Option<OpId> },
    Apply { cursor: Option<OpId> },
    Done,
}

/// Resumable, budgeted v1 snapshot replayer.
#[derive(Debug)]
pub(crate) struct SnapshotStepper {
    stage: SnapshotStage,
    undone: BTreeSet<OpId>,
    restored: BTreeSet<OpId>,
    deletions: Vec<OpId>,
    view: Snapshot,
    #[cfg(test)]
    deletion_checks: Cell<usize>,
}

impl SnapshotStepper {
    pub(crate) fn new() -> Self {
        Self {
            stage: SnapshotStage::Validate { cursor: None },
            undone: BTreeSet::new(),
            restored: BTreeSet::new(),
            deletions: Vec::new(),
            view: Snapshot::default(),
            #[cfg(test)]
            deletion_checks: Cell::new(0),
        }
    }

    pub(crate) fn new_for_model() -> Self {
        Self {
            stage: SnapshotStage::ModelPending { cursor: None },
            undone: BTreeSet::new(),
            restored: BTreeSet::new(),
            deletions: Vec::new(),
            view: Snapshot::default(),
            #[cfg(test)]
            deletion_checks: Cell::new(0),
        }
    }

    #[cfg(test)]
    pub(crate) fn deletion_checks(&self) -> usize {
        self.deletion_checks.get()
    }

    pub(crate) fn step(
        &mut self,
        history: &History,
        budget: usize,
        cancel: &CancelHandle,
    ) -> Result<StepStatus<Snapshot>, ModelError> {
        assert!(budget >= 1, "a step budget must be at least 1");
        let mut units = 0usize;
        loop {
            if cancel.is_cancelled() || units >= budget {
                return Ok(StepStatus::More { units });
            }
            match self.stage {
                SnapshotStage::Validate { cursor } => {
                    let range = match cursor {
                        None => history.legacy.range(..),
                        Some(last) => history
                            .legacy
                            .range((Bound::Excluded(last), Bound::Unbounded)),
                    };
                    let mut next_cursor = cursor;
                    let mut stopped = false;
                    for (&id, edit) in range {
                        if cancel.is_cancelled() || units >= budget {
                            stopped = true;
                            break;
                        }
                        edit.validate()?;
                        if history.legacy_pending.contains(&id) {
                            self.view.pending.insert(id);
                        }
                        next_cursor = Some(id);
                        units += 1;
                    }
                    if stopped {
                        self.stage = SnapshotStage::Validate {
                            cursor: next_cursor,
                        };
                        return Ok(StepStatus::More { units });
                    }
                    self.stage = SnapshotStage::UndoRestore { cursor: None };
                }
                SnapshotStage::UndoRestore { cursor } => {
                    let range = match cursor {
                        None => history.legacy.range(..).rev(),
                        Some(last) => history
                            .legacy
                            .range((Bound::Unbounded, Bound::Excluded(last)))
                            .rev(),
                    };
                    let mut next_cursor = cursor;
                    let mut stopped = false;
                    for (&id, edit) in range {
                        if cancel.is_cancelled() || units >= budget {
                            stopped = true;
                            break;
                        }
                        next_cursor = Some(id);
                        units += 1;
                        if history.legacy_pending.contains(&id) || self.undone.contains(&id) {
                            continue;
                        }
                        match &edit.change {
                            Change::Undo { target } => {
                                self.undone.insert(*target);
                            }
                            Change::Restore { deletion } => {
                                self.restored.insert(*deletion);
                            }
                            Change::Delete { members } if !self.restored.contains(&id) => {
                                self.deletions.push(id);
                                self.view.hidden.extend(members.iter().copied());
                            }
                            _ => {}
                        }
                    }
                    if stopped {
                        self.stage = SnapshotStage::UndoRestore {
                            cursor: next_cursor,
                        };
                        return Ok(StepStatus::More { units });
                    }
                    self.stage = SnapshotStage::Apply { cursor: None };
                }
                SnapshotStage::Apply { cursor } => {
                    let range = match cursor {
                        None => history.legacy.range(..),
                        Some(last) => history
                            .legacy
                            .range((Bound::Excluded(last), Bound::Unbounded)),
                    };
                    let mut next_cursor = cursor;
                    let mut stopped = false;
                    for (&id, edit) in range {
                        if cancel.is_cancelled() || units >= budget {
                            stopped = true;
                            break;
                        }
                        next_cursor = Some(id);
                        units += 1;
                        if history.legacy_pending.contains(&id) {
                            continue;
                        }
                        #[cfg(feature = "runtime")]
                        self.view.frontier.observe(id, &edit.dependencies);
                        let active = !self.undone.contains(&id);
                        let deletions = &self.deletions;
                        #[cfg(test)]
                        let deletion_checks = &self.deletion_checks;
                        let blocked = |node| {
                            deletions.iter().rev().any(|deletion| {
                                #[cfg(test)]
                                deletion_checks.set(deletion_checks.get() + 1);
                                matches!(
                                    history.legacy.get(deletion).map(|e| &e.change),
                                    Some(Change::Delete { members }) if members.contains(&node)
                                ) && !depends_on_legacy(&history.legacy, *deletion, id)
                            })
                        };
                        self.view
                            .apply_edit(&history.legacy, id, &edit.change, active, blocked);
                    }
                    if stopped {
                        self.stage = SnapshotStage::Apply {
                            cursor: next_cursor,
                        };
                        return Ok(StepStatus::More { units });
                    }
                    #[cfg(feature = "runtime")]
                    {
                        self.view.frontier.clock = history
                            .legacy
                            .last_key_value()
                            .map_or(0, |(id, _)| id.clock);
                        self.view.frontier.complete = self.view.pending.is_empty();
                    }
                    self.stage = SnapshotStage::Done;
                    return Ok(StepStatus::Done {
                        value: std::mem::take(&mut self.view),
                        units,
                    });
                }
                SnapshotStage::ModelPending { .. } => {
                    unreachable!("SnapshotStepper::step called on model-backed stepper")
                }
                SnapshotStage::Done => {
                    unreachable!("SnapshotStepper::step called after completion")
                }
            }
        }
    }

    pub(crate) fn step_model(
        &mut self,
        model: &Model,
        budget: usize,
        cancel: &CancelHandle,
    ) -> Result<StepStatus<Snapshot>, Infallible> {
        assert!(budget >= 1, "a step budget must be at least 1");
        let mut units = 0usize;
        loop {
            if cancel.is_cancelled() || units >= budget {
                return Ok(StepStatus::More { units });
            }
            match self.stage {
                SnapshotStage::ModelPending { cursor } => {
                    let range = match cursor {
                        None => model.edits.range(..),
                        Some(last) => model.edits.range((Bound::Excluded(last), Bound::Unbounded)),
                    };
                    let mut next_cursor = cursor;
                    let mut stopped = false;
                    for (&id, edit) in range {
                        if cancel.is_cancelled() || units >= budget {
                            stopped = true;
                            break;
                        }
                        if edit.dependencies.iter().any(|dependency| {
                            self.view.pending.contains(dependency)
                                || !model.edits.contains_key(dependency)
                        }) {
                            self.view.pending.insert(id);
                        }
                        next_cursor = Some(id);
                        units += 1;
                    }
                    if stopped {
                        self.stage = SnapshotStage::ModelPending {
                            cursor: next_cursor,
                        };
                        return Ok(StepStatus::More { units });
                    }
                    self.stage = SnapshotStage::UndoRestore { cursor: None };
                }
                SnapshotStage::UndoRestore { cursor } => {
                    let range = match cursor {
                        None => model.edits.range(..).rev(),
                        Some(last) => model
                            .edits
                            .range((Bound::Unbounded, Bound::Excluded(last)))
                            .rev(),
                    };
                    let mut next_cursor = cursor;
                    let mut stopped = false;
                    for (&id, edit) in range {
                        if cancel.is_cancelled() || units >= budget {
                            stopped = true;
                            break;
                        }
                        next_cursor = Some(id);
                        units += 1;
                        if self.view.pending.contains(&id) || self.undone.contains(&id) {
                            continue;
                        }
                        match &edit.change {
                            Change::Undo { target } => {
                                self.undone.insert(*target);
                            }
                            Change::Restore { deletion } => {
                                self.restored.insert(*deletion);
                            }
                            Change::Delete { members } if !self.restored.contains(&id) => {
                                self.deletions.push(id);
                                self.view.hidden.extend(members.iter().copied());
                            }
                            _ => {}
                        }
                    }
                    if stopped {
                        self.stage = SnapshotStage::UndoRestore {
                            cursor: next_cursor,
                        };
                        return Ok(StepStatus::More { units });
                    }
                    self.stage = SnapshotStage::Apply { cursor: None };
                }
                SnapshotStage::Apply { cursor } => {
                    let range = match cursor {
                        None => model.edits.range(..),
                        Some(last) => model.edits.range((Bound::Excluded(last), Bound::Unbounded)),
                    };
                    let mut next_cursor = cursor;
                    let mut stopped = false;
                    for (&id, edit) in range {
                        if cancel.is_cancelled() || units >= budget {
                            stopped = true;
                            break;
                        }
                        next_cursor = Some(id);
                        units += 1;
                        if self.view.pending.contains(&id) {
                            continue;
                        }
                        #[cfg(feature = "runtime")]
                        self.view.frontier.observe(id, &edit.dependencies);
                        let active = !self.undone.contains(&id);
                        let deletions = &self.deletions;
                        #[cfg(test)]
                        let deletion_checks = &self.deletion_checks;
                        let blocked = |node| {
                            deletions.iter().rev().any(|deletion| {
                                #[cfg(test)]
                                deletion_checks.set(deletion_checks.get() + 1);
                                matches!(
                                    model.edits.get(deletion).map(|e| &e.change),
                                    Some(Change::Delete { members }) if members.contains(&node)
                                ) && !model.depends_on(*deletion, id)
                            })
                        };
                        self.view
                            .apply_edit(model, id, &edit.change, active, blocked);
                    }
                    if stopped {
                        self.stage = SnapshotStage::Apply {
                            cursor: next_cursor,
                        };
                        return Ok(StepStatus::More { units });
                    }
                    #[cfg(feature = "runtime")]
                    {
                        self.view.frontier.clock =
                            model.edits.last_key_value().map_or(0, |(id, _)| id.clock);
                        self.view.frontier.complete = self.view.pending.is_empty();
                    }
                    self.stage = SnapshotStage::Done;
                    return Ok(StepStatus::Done {
                        value: std::mem::take(&mut self.view),
                        units,
                    });
                }
                SnapshotStage::Validate { .. } => {
                    unreachable!("SnapshotStepper::step_model called on history-backed stepper")
                }
                SnapshotStage::Done => {
                    unreachable!("SnapshotStepper::step_model called after completion")
                }
            }
        }
    }
}

/// All causally maximal values, ordered by operation ID. The last value wins
/// display ties. A later edit that observed both alternatives supersedes them.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Values<T>(Vec<(OpId, T)>);

impl<T> Default for Values<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<T> Values<T> {
    fn assign(&mut self, deps: &impl DependsOn, id: OpId, value: T) {
        self.0
            .retain(|(previous, _)| !deps.depends_on(id, *previous));
        self.0.push((id, value));
    }

    fn winner(&self) -> Option<&T> {
        self.0.last().map(|(_, value)| value)
    }
}

impl Values<bool> {
    fn present(&self) -> bool {
        self.0.iter().any(|(_, value)| *value)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Note {
    created: bool,
    parent: Option<NodeId>,
    text: Vec<OpId>,
    fields: BTreeMap<FieldId, Values<Option<String>>>,
    tags: BTreeMap<NodeId, Values<bool>>,
    links: BTreeMap<NodeId, Values<bool>>,
    schema: BTreeMap<FieldId, Values<FieldSpec>>,
    schema_history: BTreeMap<FieldId, BTreeMap<OpId, FieldSpec>>,
    query: Values<Option<SavedQuery>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Token {
    owner: NodeId,
    present: bool,
    text: Values<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    nodes: BTreeMap<NodeId, Note>,
    order: BTreeMap<Option<NodeId>, Vec<NodeId>>,
    tokens: BTreeMap<OpId, Token>,
    hidden: BTreeSet<NodeId>,
    aliases: BTreeMap<NodeId, NodeId>,
    pending: BTreeSet<OpId>,
    card_sets: BTreeMap<NodeId, Values<Vec<Card>>>,
    reviews: BTreeMap<OpId, Review>,
    editions: BTreeMap<EditionKey, Values<Edition>>,
    #[cfg(feature = "runtime")]
    frontier: EditFrontier,
}

#[cfg(feature = "runtime")]
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
pub(crate) struct EditFrontier {
    pub clock: u64,
    pub heads: BTreeSet<OpId>,
    pub complete: bool,
}

#[cfg(feature = "runtime")]
impl EditFrontier {
    pub fn observe<'a>(&mut self, id: OpId, dependencies: impl IntoIterator<Item = &'a OpId>) {
        self.clock = self.clock.max(id.clock);
        for dependency in dependencies {
            self.heads.remove(dependency);
        }
        self.heads.insert(id);
    }
}

impl Snapshot {
    // A deletion hides an edition until restore. It does not undo a
    // committed attachment publication or release its files for removal.
    #[cfg(all(feature = "runtime", target_os = "linux"))]
    pub(crate) fn recovery_editions(&self) -> impl Iterator<Item = (EditionKey, &Edition)> {
        self.editions
            .iter()
            .filter_map(|(&key, versions)| versions.winner().map(|edition| (key, edition)))
    }

    pub fn library_editions(&self) -> impl Iterator<Item = (EditionKey, &Edition)> {
        self.editions
            .iter()
            .filter(|(key, _)| self.is_visible(key.work))
            .filter_map(|(&key, versions)| versions.winner().map(|edition| (key, edition)))
    }

    pub fn review_events(&self) -> impl Iterator<Item = (OpId, &Review)> {
        self.reviews.iter().map(|(&id, review)| (id, review))
    }

    pub(crate) fn library_editions_after(
        &self,
        cursor: Option<EditionKey>,
    ) -> impl Iterator<Item = (EditionKey, &Edition)> {
        let bound = match cursor {
            Some(last) => (Bound::Excluded(last), Bound::Unbounded),
            None => (Bound::Unbounded, Bound::Unbounded),
        };
        self.editions
            .range(bound)
            .filter(|(key, _)| self.is_visible(key.work))
            .filter_map(|(&key, versions)| versions.winner().map(|edition| (key, edition)))
    }

    pub(crate) fn review_events_after(
        &self,
        cursor: Option<OpId>,
    ) -> impl Iterator<Item = (OpId, &Review)> {
        let bound = match cursor {
            Some(last) => (Bound::Excluded(last), Bound::Unbounded),
            None => (Bound::Unbounded, Bound::Unbounded),
        };
        self.reviews.range(bound).map(|(&id, review)| (id, review))
    }

    pub fn saved_cards(&self, node: NodeId) -> Option<&[Card]> {
        self.card_sets.get(&node)?.winner().map(Vec::as_slice)
    }

    #[cfg(feature = "runtime")]
    pub(crate) fn frontier(&self) -> &EditFrontier {
        &self.frontier
    }

    #[cfg(feature = "runtime")]
    pub(crate) fn known_nodes(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.nodes.keys().copied()
    }

    #[cfg(feature = "runtime")]
    pub(crate) fn has_live_text(&self, node: NodeId) -> bool {
        self.nodes
            .get(&node)
            .is_some_and(|note| note.text.iter().any(|id| self.tokens[id].present))
    }

    pub fn pending(&self) -> &BTreeSet<OpId> {
        &self.pending
    }

    pub fn parent(&self, node: NodeId) -> Option<NodeId> {
        self.nodes.get(&node)?.parent
    }

    pub fn children(&self, parent: Option<NodeId>) -> Vec<NodeId> {
        self.order
            .get(&parent)
            .into_iter()
            .flatten()
            .copied()
            .filter(|node| self.is_visible(*node))
            .collect()
    }

    pub fn is_visible(&self, mut node: NodeId) -> bool {
        loop {
            let Some(note) = self.nodes.get(&node) else {
                return false;
            };
            if !note.created || self.hidden.contains(&node) || self.aliases.contains_key(&node) {
                return false;
            }
            let Some(parent) = note.parent else {
                return true;
            };
            node = parent;
        }
    }

    /// Includes the retained body of a deleted note. Use is_visible for display.
    pub fn body(&self, node: NodeId) -> Option<String> {
        let note = self.nodes.get(&node)?;
        let text = note
            .text
            .iter()
            .map(|id| &self.tokens[id])
            .filter(|token| token.present)
            .filter_map(|token| token.text.winner().map(String::as_str))
            .collect();
        Some(text)
    }

    /// Fast replacement is valid only when the complete visible body has one
    /// live token with one causal winner.
    #[cfg(feature = "runtime")]
    pub(crate) fn single_text_winner(&self, node: NodeId) -> Option<(OpId, OpId)> {
        let note = self.nodes.get(&node)?;
        let mut live = note.text.iter().filter(|id| self.tokens[id].present);
        let token = *live.next()?;
        if live.next().is_some() {
            return None;
        }
        match self.tokens[&token].text.0.as_slice() {
            [(winner, _)] => Some((token, *winner)),
            _ => None,
        }
    }

    pub fn recoverable_text(&self, token: OpId) -> Option<&str> {
        self.tokens.get(&token)?.text.winner().map(String::as_str)
    }

    pub fn field(&self, node: NodeId, field: FieldId) -> Option<&str> {
        self.nodes
            .get(&node)?
            .fields
            .get(&field)?
            .winner()?
            .as_deref()
    }

    pub fn field_alternatives(&self, node: NodeId, field: FieldId) -> Vec<Option<&str>> {
        let Some(values) = self
            .nodes
            .get(&node)
            .and_then(|note| note.fields.get(&field))
        else {
            return Vec::new();
        };
        let Some((_, alternatives)) = values.0.split_last() else {
            return Vec::new();
        };
        alternatives
            .iter()
            .map(|(_, value)| value.as_deref())
            .collect()
    }

    /// Keep a concurrent tag addition. A removal that saw it supersedes it.
    pub fn has_tag(&self, node: NodeId, tag: NodeId) -> bool {
        self.nodes
            .get(&node)
            .and_then(|note| note.tags.get(&tag))
            .is_some_and(Values::present)
    }

    pub fn tags(&self, node: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        self.nodes
            .get(&node)
            .into_iter()
            .flat_map(|note| &note.tags)
            .filter_map(|(&tag, value)| value.present().then_some(tag))
    }

    pub fn fields(&self, node: NodeId) -> impl Iterator<Item = (FieldId, &str)> + '_ {
        self.nodes
            .get(&node)
            .into_iter()
            .flat_map(|note| &note.fields)
            .filter_map(|(&field, value)| Some((field, value.winner()?.as_deref()?)))
    }

    /// Retain an unresolved target ID when the target is hidden or missing.
    pub fn links(&self, node: NodeId) -> Vec<NodeId> {
        self.nodes
            .get(&node)
            .into_iter()
            .flat_map(|note| &note.links)
            .filter(|(_, value)| value.present())
            .map(|(&target, _)| self.resolve(target))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }

    pub fn backlinks(&self, target: NodeId) -> Vec<NodeId> {
        let target = self.resolve(target);
        self.nodes
            .keys()
            .copied()
            .filter(|node| self.is_visible(*node) && self.links(*node).contains(&target))
            .collect()
    }

    pub fn fields_for_tag(&self, tag: NodeId) -> BTreeMap<FieldId, FieldSpec> {
        let mut fields = default_fields(tag);
        if let Some(note) = self.nodes.get(&tag) {
            fields.extend(
                note.schema
                    .iter()
                    .filter_map(|(&id, value)| Some((id, value.winner()?.clone()))),
            );
        }
        fields
    }

    pub fn saved_search(&self, node: NodeId) -> Option<&SavedQuery> {
        self.nodes.get(&node)?.query.winner()?.as_ref()
    }

    pub fn link_target(&self, node: NodeId) -> Option<NodeId> {
        let node = self.resolve(node);
        self.is_visible(node).then_some(node)
    }

    pub fn delete_subtree(&self, root: NodeId) -> Option<Change> {
        if !self.is_visible(root) {
            return None;
        }
        let mut members = BTreeSet::new();
        let mut visit = vec![root];
        while let Some(node) = visit.pop() {
            members.insert(node);
            visit.extend(self.children(Some(node)));
        }
        Some(Change::Delete { members })
    }

    fn apply_edit(
        &mut self,
        deps: &impl DependsOn,
        id: OpId,
        change: &Change,
        active: bool,
        blocked: impl Fn(NodeId) -> bool,
    ) {
        let content: &Change = if let Change::NoteCards {
            node,
            content,
            cards,
            added_links,
        } = change
        {
            if active {
                self.card_sets
                    .entry(*node)
                    .or_default()
                    .assign(deps, id, cards.clone());
                for target in added_links {
                    self.nodes
                        .entry(*node)
                        .or_default()
                        .links
                        .entry(*target)
                        .or_default()
                        .assign(deps, id, true);
                }
            }
            content
        } else {
            change
        };
        if let Change::ReviewCard { review } = content {
            // Grades are an append-only record even if note editing is undone.
            self.reviews.insert(id, *review);
        }
        match content {
            Change::Create { node, place } => self.create(*node, *place, active),
            Change::CreateWork { place, edition } => {
                let node = NodeId::Note(id);
                self.create(node, *place, active);
                self.insert_text(id, node, None, edition.title().to_owned(), active);
                if active {
                    self.nodes
                        .entry(node)
                        .or_default()
                        .tags
                        .entry(NodeId::Builtin(edition.source_tag()))
                        .or_default()
                        .assign(deps, id, true);
                    let key = EditionKey {
                        work: node,
                        edition: id,
                    };
                    self.editions
                        .entry(key)
                        .or_default()
                        .assign(deps, id, edition.clone());
                }
            }
            Change::CreateWithText { place, text, tag } => {
                let node = NodeId::Note(id);
                self.create(node, *place, active);
                self.insert_text(id, node, None, text.clone(), active);
                if active && let Some(tag) = tag {
                    self.nodes
                        .entry(node)
                        .or_default()
                        .tags
                        .entry(*tag)
                        .or_default()
                        .assign(deps, id, true);
                }
            }
            Change::InsertText { node, after, text } => {
                self.insert_text(id, *node, *after, text.clone(), active);
            }
            Change::Split { right, .. } if !active => {
                self.nodes.entry(*right).or_default();
            }
            _ if !active => {}
            Change::Move { node, place } => {
                self.move_node(*node, *place);
            }
            Change::Split { at, right } => {
                if let Some(owner) = self.tokens.get(at).map(|token| token.owner)
                    && !blocked(owner)
                {
                    self.split(owner, *at, *right);
                } else {
                    self.nodes.entry(*right).or_default();
                }
            }
            Change::Join { left, right } => {
                let owner = self.resolve(*left);
                if !blocked(owner) && !blocked(*right) {
                    self.join(owner, *right);
                }
            }
            Change::EditText { token, text } => {
                if let Some(token) = self.tokens.get_mut(token) {
                    token.text.assign(deps, id, text.clone());
                }
            }
            Change::SetField { node, field, value } => {
                self.nodes
                    .entry(*node)
                    .or_default()
                    .fields
                    .entry(*field)
                    .or_default()
                    .assign(deps, id, value.clone());
            }
            Change::SetTag { node, tag, present } => {
                self.nodes
                    .entry(*node)
                    .or_default()
                    .tags
                    .entry(*tag)
                    .or_default()
                    .assign(deps, id, *present);
            }
            Change::DefineField { tag, field, spec } => {
                let note = self.nodes.entry(*tag).or_default();
                note.schema
                    .entry(*field)
                    .or_default()
                    .assign(deps, id, spec.clone());
                note.schema_history
                    .entry(*field)
                    .or_default()
                    .insert(id, spec.clone());
            }
            Change::SetLink {
                node,
                target,
                present,
            } => self
                .nodes
                .entry(*node)
                .or_default()
                .links
                .entry(*target)
                .or_default()
                .assign(deps, id, *present),
            Change::SetSearch { node, query } => {
                self.nodes
                    .entry(*node)
                    .or_default()
                    .query
                    .assign(deps, id, query.clone())
            }
            Change::PutEdition { key, edition } => {
                self.editions
                    .entry(*key)
                    .or_default()
                    .assign(deps, id, edition.clone())
            }
            _ => {}
        }
    }

    fn resolve(&self, mut node: NodeId) -> NodeId {
        while let Some(next) = self.aliases.get(&node) {
            node = *next;
        }
        node
    }

    fn create(&mut self, node: NodeId, place: Place, active: bool) {
        let note = self.nodes.entry(node).or_default();
        if !active || note.created {
            return;
        }
        note.created = true;
        if !self.move_node(node, place) {
            self.move_node(node, Place::default());
        }
    }

    fn move_node(&mut self, node: NodeId, place: Place) -> bool {
        if place.after == Some(node) {
            return false;
        }
        let parent = place.parent.map(|id| self.resolve(id));
        let mut ancestor = parent;
        while let Some(id) = ancestor {
            if id == node || !self.nodes.contains_key(&id) {
                return false;
            }
            ancestor = self.parent(id);
        }
        let Some(note) = self.nodes.get_mut(&node) else {
            return false;
        };
        self.order
            .entry(note.parent)
            .or_default()
            .retain(|id| *id != node);
        note.parent = parent;
        let siblings = self.order.entry(parent).or_default();
        siblings.insert(after(siblings, place.after), node);
        true
    }

    fn insert_text(
        &mut self,
        id: OpId,
        note: NodeId,
        anchor: Option<OpId>,
        text: String,
        active: bool,
    ) {
        let owner = anchor
            .and_then(|anchor| self.tokens.get(&anchor).map(|token| token.owner))
            .unwrap_or_else(|| self.resolve(note));
        let list = &mut self.nodes.entry(owner).or_default().text;
        list.insert(after(list, anchor), id);
        self.tokens.insert(
            id,
            Token {
                owner,
                present: active,
                text: Values(vec![(id, text)]),
            },
        );
    }

    fn split(&mut self, left: NodeId, at: OpId, right: NodeId) {
        if right == left || self.nodes.get(&right).is_some_and(|note| note.created) {
            return;
        }
        let Some(tokens) = self.nodes.get(&left).map(|note| &note.text) else {
            return;
        };
        let Some(boundary) = tokens.iter().position(|id| *id == at) else {
            return;
        };
        let parent = self.parent(left);
        self.create(
            right,
            Place {
                parent,
                after: Some(left),
            },
            true,
        );
        let Some(note) = self.nodes.get_mut(&left) else {
            return;
        };
        let suffix = note.text.split_off(boundary);
        self.transfer_text(right, suffix);
    }

    fn join(&mut self, left: NodeId, right: NodeId) {
        if left == right
            || self.aliases.contains_key(&right)
            || !self.nodes.get(&left).is_some_and(|note| note.created)
            || self.parent(left) != self.parent(right)
        {
            return;
        }
        let Some(note) = self.nodes.get_mut(&right).filter(|note| note.created) else {
            return;
        };
        let suffix = std::mem::take(&mut note.text);
        self.transfer_text(left, suffix);
        for child in self.order.get(&Some(right)).cloned().unwrap_or_default() {
            self.move_node(
                child,
                Place {
                    parent: Some(left),
                    after: None,
                },
            );
        }
        self.aliases.insert(right, left);
    }

    fn transfer_text(&mut self, owner: NodeId, tokens: Vec<OpId>) {
        if let Some(note) = self.nodes.get_mut(&owner) {
            note.text.extend(tokens.into_iter().filter(|id| {
                let Some(token) = self.tokens.get_mut(id) else {
                    return false;
                };
                token.owner = owner;
                true
            }));
        }
    }
}

fn after<T: PartialEq>(items: &[T], anchor: Option<T>) -> usize {
    anchor
        .as_ref()
        .and_then(|a| items.iter().position(|item| item == a))
        .map_or(items.len(), |position| position + 1)
}

#[cfg(test)]
pub(crate) mod step_tests;
