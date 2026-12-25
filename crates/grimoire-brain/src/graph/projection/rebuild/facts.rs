//! Bounded domain replay and streaming `FactChange` emitter for cache rebuild.
//!
//! Drives the resumable domain steppers (`SnapshotStepper`, `LegacyLiftStepper`,
//! `ItemReplayStepper`, `EdgeReplayStepper`, `TaxonomyReplayStepper`, and
//! `FieldReplayStepper`) and streams normalized `FactChange` batches without
//! changing any Session 1–6 domain replay semantics.

use std::collections::{BTreeSet, VecDeque};
use std::ops::Bound;

use crate::graph::Lifecycle;
use crate::graph::edges::{EdgeId, EdgeReplayStepper, EdgeState};
use crate::graph::fields::store::{FieldFactIndexes, FieldReplayStepper};
use crate::graph::fields::{EntryId, FieldStore, TaxonomyView};
use crate::graph::items::{ItemGraph, ItemReplayStepper, ItemStatus, PlacementId};
use crate::graph::projection::{FactChange, ItemRead};
use crate::graph::publication::History;
use crate::graph::query::CancelHandle;
use crate::graph::step::StepStatus;
use crate::graph::taxonomy::{RelationId, TagId, TaxonomyReplayStepper, TaxonomyState, TypeId};
use crate::library::EditionKey;
use crate::model::legacy::{LegacyLift, LegacyLiftStepper};
use crate::model::{FieldId, NodeId, OpId, Snapshot, SnapshotStepper};
use crate::review::{CardKey, cards_for_text};

use super::RebuildError;

#[cfg(test)]
mod binding_tests;
#[cfg(test)]
mod r124_tests;

/// Adapts `TaxonomyState` + `ItemGraph` to Session 5's `TaxonomyView` trait.
struct ReplayTaxonomyView<'a> {
    taxonomy: &'a TaxonomyState,
    items: &'a ItemGraph,
}

impl TaxonomyView for ReplayTaxonomyView<'_> {
    fn effective_types(&self, item: NodeId) -> BTreeSet<TypeId> {
        self.taxonomy.effective_types(item).into_iter().collect()
    }

    fn is_type_live(&self, ty: TypeId) -> bool {
        self.taxonomy
            .type_definition(ty)
            .is_some_and(|def| def.lifecycle == Lifecycle::Live)
    }

    fn is_item_live(&self, item: NodeId) -> bool {
        matches!(
            self.items.status(item),
            ItemStatus::Live | ItemStatus::Unfiled
        )
    }
}

/// Stand-in item for resolving a type's own binding: it belongs to exactly
/// one type. Only `bindings` of the result are used, which don't depend on
/// the item.
const PROBE_ITEM: NodeId = NodeId::Builtin(crate::model::Builtin::Book);

/// A taxonomy view in which every item belongs to `owner` alone.
struct OneTypeView<'a> {
    owner: TypeId,
    base: ReplayTaxonomyView<'a>,
}

impl TaxonomyView for OneTypeView<'_> {
    fn effective_types(&self, _item: NodeId) -> BTreeSet<TypeId> {
        BTreeSet::from([self.owner])
    }

    fn is_type_live(&self, ty: TypeId) -> bool {
        self.base.is_type_live(ty)
    }

    fn is_item_live(&self, item: NodeId) -> bool {
        self.base.is_item_live(item)
    }
}

/// Complete replayed domain state ready to be streamed as bounded `FactChange`
/// chunks into a staged cache generation.
///
/// Each domain field is an `Option` so [`FactEmitter`] drops it as soon as all
/// facts that read from it have been emitted, lowering peak memory on 4 GB
/// hardware.
pub(crate) struct ReplayedDomains {
    pub snapshot: Option<Snapshot>,
    pub items: Option<ItemGraph>,
    pub edges: Option<EdgeState>,
    pub taxonomy: Option<TaxonomyState>,
    pub fields: Option<FieldStore>,
    pub field_ids: BTreeSet<FieldId>,
    pub entry_ids: BTreeSet<EntryId>,
    pub indexes: FieldFactIndexes,
}

/// Which resumable domain stepper [`DomainReplay`] is currently driving.
enum ReplayStage {
    Snapshot(SnapshotStepper),
    LegacyLift(LegacyLiftStepper),
    Items(Box<ItemReplayStepper>),
    Edges(EdgeReplayStepper),
    Taxonomy(TaxonomyReplayStepper),
    Fields(FieldReplayStepper),
    Done,
}

/// Resumable domain replay driving each domain's bounded stepper in turn.
pub(crate) struct DomainReplay {
    stage: ReplayStage,
    snapshot: Option<Snapshot>,
    lift: Option<LegacyLift>,
    items: Option<ItemGraph>,
    edges: Option<EdgeState>,
    taxonomy: Option<TaxonomyState>,
}

impl DomainReplay {
    pub(crate) fn new() -> Self {
        Self {
            stage: ReplayStage::Snapshot(SnapshotStepper::new()),
            snapshot: None,
            lift: None,
            items: None,
            edges: None,
            taxonomy: None,
        }
    }

    /// Advance domain replay by at most `budget` units of work, stopping within
    /// one unit if `cancel` is signalled.
    pub(crate) fn step(
        &mut self,
        history: &History,
        budget: usize,
        cancel: &CancelHandle,
    ) -> Result<StepStatus<ReplayedDomains>, RebuildError> {
        assert!(budget >= 1, "a step budget must be at least 1");
        let mut total_units = 0usize;

        while total_units < budget && !cancel.is_cancelled() {
            let remaining = budget - total_units;
            match &mut self.stage {
                ReplayStage::Snapshot(stepper) => match stepper
                    .step(history, remaining, cancel)
                    .map_err(|err| RebuildError::Replay(format!("v1 snapshot failed: {err:?}")))?
                {
                    StepStatus::More { units } => {
                        total_units += units;
                        if cancel.is_cancelled() || total_units >= budget {
                            return Ok(StepStatus::More { units: total_units });
                        }
                    }
                    StepStatus::Done { value, units } => {
                        total_units += units;
                        self.snapshot = Some(value);
                        self.stage = ReplayStage::LegacyLift(LegacyLiftStepper::new());
                    }
                },
                ReplayStage::LegacyLift(stepper) => {
                    let snapshot = self.snapshot.as_ref().ok_or_else(Self::out_of_order)?;
                    match stepper.step(snapshot, remaining, cancel) {
                        Ok(StepStatus::More { units }) => {
                            total_units += units;
                            if cancel.is_cancelled() || total_units >= budget {
                                return Ok(StepStatus::More { units: total_units });
                            }
                        }
                        Ok(StepStatus::Done { value, units }) => {
                            total_units += units;
                            self.lift = Some(value);
                            self.stage = ReplayStage::Items(Box::new(ItemReplayStepper::new()));
                        }
                        Err(never) => match never {},
                    }
                }
                ReplayStage::Items(stepper) => match stepper
                    .step(history, remaining, cancel)
                    .map_err(|err| RebuildError::Replay(format!("item replay failed: {err}")))?
                {
                    StepStatus::More { units } => {
                        total_units += units;
                        if cancel.is_cancelled() || total_units >= budget {
                            return Ok(StepStatus::More { units: total_units });
                        }
                    }
                    StepStatus::Done { value, units } => {
                        total_units += units;
                        self.items = Some(value);
                        self.stage = ReplayStage::Edges(EdgeReplayStepper::new());
                    }
                },
                ReplayStage::Edges(stepper) => match stepper
                    .step(Some(history), remaining, cancel)
                    .map_err(|err| RebuildError::Replay(format!("edge replay failed: {err}")))?
                {
                    StepStatus::More { units } => {
                        total_units += units;
                        if cancel.is_cancelled() || total_units >= budget {
                            return Ok(StepStatus::More { units: total_units });
                        }
                    }
                    StepStatus::Done { value, units } => {
                        total_units += units;
                        self.edges = Some(value);
                        self.stage = ReplayStage::Taxonomy(TaxonomyReplayStepper::new());
                    }
                },
                ReplayStage::Taxonomy(stepper) => {
                    let lift = self.lift.as_ref().ok_or_else(Self::out_of_order)?;
                    match stepper
                        .step(Some(lift), Some(history), remaining, cancel)
                        .map_err(|err| {
                            RebuildError::Replay(format!("taxonomy replay failed: {err}"))
                        })? {
                        StepStatus::More { units } => {
                            total_units += units;
                            if cancel.is_cancelled() || total_units >= budget {
                                return Ok(StepStatus::More { units: total_units });
                            }
                        }
                        StepStatus::Done { value, units } => {
                            total_units += units;
                            self.taxonomy = Some(value);
                            self.stage = ReplayStage::Fields(FieldReplayStepper::new());
                        }
                    }
                }
                ReplayStage::Fields(stepper) => {
                    let lift = self.lift.as_ref().ok_or_else(Self::out_of_order)?;
                    let taxonomy = self.taxonomy.as_ref().ok_or_else(Self::out_of_order)?;
                    match stepper
                        .step(lift, Some(history), Some(taxonomy), remaining, cancel)
                        .map_err(|err| {
                            RebuildError::Replay(format!("field replay failed: {err}"))
                        })? {
                        StepStatus::More { units } => {
                            total_units += units;
                            if cancel.is_cancelled() || total_units >= budget {
                                return Ok(StepStatus::More { units: total_units });
                            }
                        }
                        StepStatus::Done { value, units } => {
                            total_units += units;
                            self.lift = None;
                            let domains = ReplayedDomains {
                                snapshot: Some(
                                    self.snapshot.take().ok_or_else(Self::out_of_order)?,
                                ),
                                items: Some(self.items.take().ok_or_else(Self::out_of_order)?),
                                edges: Some(self.edges.take().ok_or_else(Self::out_of_order)?),
                                taxonomy: Some(
                                    self.taxonomy.take().ok_or_else(Self::out_of_order)?,
                                ),
                                fields: Some(value.store),
                                field_ids: value.field_ids,
                                entry_ids: value.entry_ids,
                                indexes: value.indexes,
                            };
                            self.stage = ReplayStage::Done;
                            return Ok(StepStatus::Done {
                                value: domains,
                                units: total_units,
                            });
                        }
                    }
                }
                ReplayStage::Done => return Err(Self::out_of_order()),
            }
        }

        Ok(StepStatus::More { units: total_units })
    }

    fn out_of_order() -> RebuildError {
        RebuildError::Replay("domain replay ran out of order".into())
    }
}

/// Result of one bounded [`FactEmitter::next_batch`] call.
pub(crate) struct FactBatch {
    pub changes: Vec<FactChange>,
    pub units: usize,
    pub done: bool,
}

enum EmitStage {
    Items {
        cursor: Option<NodeId>,
    },
    Placements {
        cursor: Option<PlacementId>,
    },
    Edges {
        cursor: Option<EdgeId>,
    },
    Types {
        cursor: Option<TypeId>,
    },
    Tags {
        cursor: Option<TagId>,
    },
    Assignments {
        cursor: Option<RelationId>,
        withheld: Option<BTreeSet<RelationId>>,
    },
    Fields {
        cursor: Option<FieldId>,
    },
    ItemFieldReads {
        cursor: Option<NodeId>,
        emitted_bindings: BTreeSet<(TypeId, FieldId)>,
    },
    /// Bindings the field store holds whose type no item has (yet), so the
    /// item pass above never saw them.
    TypeBindings {
        cursor: Option<(TypeId, FieldId)>,
        emitted_bindings: BTreeSet<(TypeId, FieldId)>,
    },
    Entries {
        cursor: Option<EntryId>,
    },
    Editions {
        cursor: Option<EditionKey>,
    },
    Cards {
        cursor: Option<NodeId>,
    },
    Reviews {
        cursor: Option<OpId>,
    },
    SavedQueries {
        cursor: Option<NodeId>,
    },
    Done,
}

/// Cursor-driven streaming emitter that produces the exact deterministic
/// `FactChange` sequence in bounded batches while dropping finished domains.
pub(crate) struct FactEmitter {
    stage: EmitStage,
    pending: VecDeque<FactChange>,
}

impl FactEmitter {
    pub(crate) fn new() -> Self {
        Self {
            stage: EmitStage::Items { cursor: None },
            pending: VecDeque::new(),
        }
    }

    /// Emit at most `budget` facts (and do at most `budget` units of work),
    /// draining any overflow from a previous multi-fact item first.
    pub(crate) fn next_batch(
        &mut self,
        domains: &mut ReplayedDomains,
        budget: usize,
        cancel: &CancelHandle,
    ) -> Result<FactBatch, RebuildError> {
        assert!(budget >= 1, "a step budget must be at least 1");
        let mut changes = Vec::with_capacity(budget.min(256));
        let mut units = 0usize;

        while units < budget && changes.len() < budget && !cancel.is_cancelled() {
            if let Some(fact) = self.pending.pop_front() {
                changes.push(fact);
                units += 1;
                continue;
            }

            match &mut self.stage {
                EmitStage::Items { cursor } => {
                    let items = domains.items.as_ref().ok_or_else(Self::missing_domain)?;
                    let bound = cursor_bound(*cursor);
                    if let Some((&id, item)) = items.items().range(bound).next() {
                        *cursor = Some(id);
                        units += 1;
                        let status = items.status(id);
                        if status != ItemStatus::Missing {
                            changes.push(FactChange::Item(
                                id,
                                Some(ItemRead {
                                    status,
                                    item: Some(item.clone()),
                                }),
                            ));
                        }
                    } else {
                        self.stage = EmitStage::Placements { cursor: None };
                    }
                }
                EmitStage::Placements { cursor } => {
                    let items = domains.items.as_ref().ok_or_else(Self::missing_domain)?;
                    let bound = cursor_bound(*cursor);
                    if let Some((&id, placement)) = items.placements().range(bound).next() {
                        *cursor = Some(id);
                        units += 1;
                        changes.push(FactChange::Placement(id, Some(placement.clone())));
                    } else {
                        self.stage = EmitStage::Edges { cursor: None };
                    }
                }
                EmitStage::Edges { cursor } => {
                    let edges = domains.edges.as_ref().ok_or_else(Self::missing_domain)?;
                    let bound = cursor_bound(*cursor);
                    if let Some((&id, record)) = edges.edges().range(bound).next() {
                        *cursor = Some(id);
                        units += 1;
                        changes.push(FactChange::Edge(id, Some(record.clone())));
                    } else {
                        domains.edges = None;
                        self.stage = EmitStage::Types { cursor: None };
                    }
                }
                EmitStage::Types { cursor } => {
                    let taxonomy = domains.taxonomy.as_ref().ok_or_else(Self::missing_domain)?;
                    if let Some((id, def)) = taxonomy.type_definitions_after(*cursor).next() {
                        *cursor = Some(id);
                        units += 1;
                        changes.push(FactChange::Type(id, Some(def)));
                    } else {
                        self.stage = EmitStage::Tags { cursor: None };
                    }
                }
                EmitStage::Tags { cursor } => {
                    let taxonomy = domains.taxonomy.as_ref().ok_or_else(Self::missing_domain)?;
                    if let Some((id, def)) = taxonomy.tag_definitions_after(*cursor).next() {
                        *cursor = Some(id);
                        units += 1;
                        changes.push(FactChange::Tag(id, Some(def)));
                    } else {
                        self.stage = EmitStage::Assignments {
                            cursor: None,
                            withheld: None,
                        };
                    }
                }
                EmitStage::Assignments { cursor, withheld } => {
                    let taxonomy = domains.taxonomy.as_ref().ok_or_else(Self::missing_domain)?;
                    let withheld_set = withheld.get_or_insert_with(|| {
                        taxonomy
                            .type_cycle_conflicts()
                            .iter()
                            .map(|conflict| conflict.id)
                            .collect()
                    });
                    if let Some((id, assignment)) = taxonomy.assignments_after(*cursor).next() {
                        *cursor = Some(id);
                        units += 1;
                        if !withheld_set.contains(&id) {
                            changes.push(FactChange::Assignment(id, Some(assignment)));
                        }
                    } else {
                        self.stage = EmitStage::Fields { cursor: None };
                    }
                }
                EmitStage::Fields { cursor } => {
                    let fields = domains.fields.as_ref().ok_or_else(Self::missing_domain)?;
                    let bound = cursor_bound(*cursor);
                    if let Some(&field_id) = domains.field_ids.range(bound).next() {
                        *cursor = Some(field_id);
                        units += 1;
                        if let Some(def) = fields.definition(field_id) {
                            changes.push(FactChange::Field(field_id, Some(def)));
                        }
                    } else {
                        self.stage = EmitStage::ItemFieldReads {
                            cursor: None,
                            emitted_bindings: BTreeSet::new(),
                        };
                    }
                }
                EmitStage::ItemFieldReads {
                    cursor,
                    emitted_bindings,
                } => {
                    let items = domains.items.as_ref().ok_or_else(Self::missing_domain)?;
                    let taxonomy = domains.taxonomy.as_ref().ok_or_else(Self::missing_domain)?;
                    let fields = domains.fields.as_ref().ok_or_else(Self::missing_domain)?;
                    let bound = cursor_bound(*cursor);
                    if let Some((&item_id, _)) = items.items().range(bound).next() {
                        *cursor = Some(item_id);
                        let taxonomy_view = ReplayTaxonomyView { taxonomy, items };
                        let mut emitted_any = false;
                        for read in fields.field_reads_indexed(
                            taxonomy,
                            &taxonomy_view,
                            &domains.indexes,
                            item_id,
                        ) {
                            for binding in read.bindings {
                                if emitted_bindings.insert((binding.owner, binding.field)) {
                                    push_or_queue(
                                        &mut changes,
                                        &mut self.pending,
                                        &mut units,
                                        budget,
                                        FactChange::Binding(
                                            binding.owner,
                                            binding.field,
                                            Some(binding),
                                        ),
                                    );
                                    emitted_any = true;
                                }
                            }
                            if !read.validation.agreed.is_empty()
                                || !read.validation.diagnostics.is_empty()
                            {
                                push_or_queue(
                                    &mut changes,
                                    &mut self.pending,
                                    &mut units,
                                    budget,
                                    FactChange::FieldValidation(
                                        item_id,
                                        read.definition.id,
                                        Some(read.validation),
                                    ),
                                );
                                emitted_any = true;
                            }
                        }
                        if !emitted_any {
                            units += 1;
                        }
                    } else {
                        self.stage = EmitStage::TypeBindings {
                            cursor: None,
                            emitted_bindings: std::mem::take(emitted_bindings),
                        };
                    }
                }
                EmitStage::TypeBindings {
                    cursor,
                    emitted_bindings,
                } => {
                    let items = domains.items.as_ref().ok_or_else(Self::missing_domain)?;
                    let taxonomy = domains.taxonomy.as_ref().ok_or_else(Self::missing_domain)?;
                    let fields = domains.fields.as_ref().ok_or_else(Self::missing_domain)?;
                    let next = domains
                        .indexes
                        .bindings_by_owner
                        .iter()
                        .flat_map(|(&owner, fields)| fields.iter().map(move |&f| (owner, f)))
                        .find(|pair| cursor.is_none_or(|after| *pair > after));
                    if let Some((owner, field)) = next {
                        *cursor = Some((owner, field));
                        units += 1;
                        if !emitted_bindings.contains(&(owner, field)) {
                            let view = OneTypeView {
                                owner,
                                base: ReplayTaxonomyView { taxonomy, items },
                            };
                            // The same resolution an item of this type gets.
                            let binding = fields
                                .effective_field(&view, PROBE_ITEM, field)
                                .bindings
                                .into_iter()
                                .find(|binding| binding.owner == owner && binding.field == field);
                            if let Some(binding) = binding {
                                emitted_bindings.insert((owner, field));
                                changes.push(FactChange::Binding(owner, field, Some(binding)));
                            }
                        }
                    } else {
                        self.stage = EmitStage::Entries { cursor: None };
                    }
                }
                EmitStage::Entries { cursor } => {
                    let fields = domains.fields.as_ref().ok_or_else(Self::missing_domain)?;
                    let bound = cursor_bound(*cursor);
                    if let Some(&entry_id) = domains.entry_ids.range(bound).next() {
                        *cursor = Some(entry_id);
                        units += 1;
                        if let Some(entry) = fields.entry(entry_id) {
                            changes.push(FactChange::Entry(entry_id, Some(entry)));
                        }
                    } else {
                        domains.taxonomy = None;
                        self.stage = EmitStage::Editions { cursor: None };
                    }
                }
                EmitStage::Editions { cursor } => {
                    let snapshot = domains.snapshot.as_ref().ok_or_else(Self::missing_domain)?;
                    if let Some((key, edition)) = snapshot.library_editions_after(*cursor).next() {
                        *cursor = Some(key);
                        units += 1;
                        changes.push(FactChange::Edition(key, Some(edition.clone())));
                    } else {
                        self.stage = EmitStage::Cards { cursor: None };
                    }
                }
                EmitStage::Cards { cursor } => {
                    let items = domains.items.as_ref().ok_or_else(Self::missing_domain)?;
                    let snapshot = domains.snapshot.as_ref().ok_or_else(Self::missing_domain)?;
                    let bound = cursor_bound(*cursor);
                    if let Some((&node, item)) = items.items().range(bound).next() {
                        *cursor = Some(node);
                        let fallback;
                        let cards = match snapshot.saved_cards(node) {
                            Some(saved) => saved,
                            None => {
                                fallback =
                                    cards_for_text(&item.body, &[], initial_card_identity(node));
                                &fallback
                            }
                        };
                        if cards.is_empty() {
                            units += 1;
                        } else {
                            for card in cards {
                                let key = CardKey { node, id: card.id };
                                push_or_queue(
                                    &mut changes,
                                    &mut self.pending,
                                    &mut units,
                                    budget,
                                    FactChange::Card(key, Some(card.clone())),
                                );
                            }
                        }
                    } else {
                        domains.items = None;
                        self.stage = EmitStage::Reviews { cursor: None };
                    }
                }
                EmitStage::Reviews { cursor } => {
                    let snapshot = domains.snapshot.as_ref().ok_or_else(Self::missing_domain)?;
                    if let Some((op_id, review)) = snapshot.review_events_after(*cursor).next() {
                        *cursor = Some(op_id);
                        units += 1;
                        if review.is_valid() {
                            changes.push(FactChange::Review(op_id, Box::new(*review)));
                        }
                    } else {
                        domains.snapshot = None;
                        self.stage = EmitStage::SavedQueries { cursor: None };
                    }
                }
                EmitStage::SavedQueries { cursor } => {
                    let fields = domains.fields.as_ref().ok_or_else(Self::missing_domain)?;
                    let bound = cursor_bound(*cursor);
                    if let Some((&node, def)) = fields.saved_queries().range(bound).next() {
                        *cursor = Some(node);
                        units += 1;
                        changes.push(FactChange::SavedQuery(node, Some(def.clone())));
                    } else {
                        domains.fields = None;
                        self.stage = EmitStage::Done;
                    }
                }
                EmitStage::Done => break,
            }
        }

        let done = matches!(self.stage, EmitStage::Done) && self.pending.is_empty();
        Ok(FactBatch {
            changes,
            units,
            done,
        })
    }

    fn missing_domain() -> RebuildError {
        RebuildError::Replay("fact emitter accessed a domain after it was dropped".into())
    }
}

fn cursor_bound<K: Copy>(cursor: Option<K>) -> (Bound<K>, Bound<K>) {
    match cursor {
        Some(last) => (Bound::Excluded(last), Bound::Unbounded),
        None => (Bound::Unbounded, Bound::Unbounded),
    }
}

fn push_or_queue(
    changes: &mut Vec<FactChange>,
    pending: &mut VecDeque<FactChange>,
    units: &mut usize,
    budget: usize,
    fact: FactChange,
) {
    if *units < budget && changes.len() < budget {
        changes.push(fact);
        *units += 1;
    } else {
        pending.push_back(fact);
    }
}

fn initial_card_identity(node: NodeId) -> OpId {
    match node {
        NodeId::Note(id) => id,
        _ => OpId {
            clock: 0,
            device: 0,
        },
    }
}
