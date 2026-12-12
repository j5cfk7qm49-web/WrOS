//! Bounded domain replay and `FactChange` stream emitter for cache rebuild.
//!
//! Converts a pinned `publication::History` into normalized `FactChange`
//! batches without changing any Session 1–6 domain replay semantics.

use std::collections::BTreeSet;

use crate::graph::Lifecycle;
use crate::graph::edges::EdgeState;
use crate::graph::fields::{FieldCommand, FieldStore, TaxonomyView};
use crate::graph::items::{ItemGraph, ItemStatus};
use crate::graph::projection::{FactChange, ItemRead};
use crate::graph::publication::{Domain, History};
use crate::graph::taxonomy::{TaxonomyState, TypeId};
use crate::model::{FieldId, NodeId, OpId, Snapshot};
use crate::review::{CardKey, cards_for_text};

use super::RebuildError;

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

/// Complete replayed domain state ready to be emitted as bounded `FactChange`
/// chunks into a staged cache generation.
pub(crate) struct ReplayedDomains {
    pub snapshot: Snapshot,
    pub items: ItemGraph,
    pub edges: EdgeState,
    pub taxonomy: TaxonomyState,
    pub fields: FieldStore,
    pub field_ids: BTreeSet<FieldId>,
    pub entry_ids: BTreeSet<crate::graph::fields::EntryId>,
}

/// Replay all ready domains from a validated `History`.
pub(crate) fn replay_domains(history: &History) -> Result<ReplayedDomains, RebuildError> {
    let snapshot = history
        .v1_snapshot()
        .map_err(|err| RebuildError::Replay(format!("v1 snapshot failed: {err:?}")))?;
    let lift = snapshot.lift_legacy();

    let items = ItemGraph::replay(history)
        .map_err(|err| RebuildError::Replay(format!("item replay failed: {err}")))?;
    let edges = EdgeState::replay_history(history)
        .map_err(|err| RebuildError::Replay(format!("edge replay failed: {err}")))?;

    let mut taxonomy = TaxonomyState::from_legacy_lift(&lift);
    taxonomy
        .apply_history_commands(history)
        .map_err(|err| RebuildError::Replay(format!("taxonomy replay failed: {err}")))?;

    let mut fields = FieldStore::from_legacy_lift(&lift);
    let mut field_ids = BTreeSet::new();
    let mut entry_ids = BTreeSet::new();

    for &(_owner, field) in lift.fields.keys() {
        field_ids.insert(field);
    }
    for &entry_id in lift.entries.keys() {
        entry_ids.insert(entry_id);
    }

    for (&cmd_id, command) in &history.commands {
        if history.graph_pending.contains(&cmd_id) {
            continue;
        }
        let origin = crate::graph::OperationId::Graph(cmd_id);
        for subchange in &command.changes {
            if subchange.domain != Domain::Fields {
                continue;
            }
            let decoded = FieldCommand::decode(subchange)
                .map_err(|err| RebuildError::Replay(format!("field decode failed: {err}")))?;
            match &decoded {
                FieldCommand::DefineField { definition, .. } => {
                    field_ids.insert(definition.id);
                }
                FieldCommand::RetireField { field, .. }
                | FieldCommand::AddChoice { field, .. }
                | FieldCommand::RetireChoice { field, .. } => {
                    field_ids.insert(*field);
                }
                FieldCommand::BindField { binding, .. } => {
                    field_ids.insert(binding.field);
                }
                FieldCommand::UnbindField { field, .. } => {
                    field_ids.insert(*field);
                }
                FieldCommand::SetEntry { id, field, .. } => {
                    field_ids.insert(*field);
                    entry_ids.insert(*id);
                }
            }
            fields.apply_command(origin, &decoded);
        }
    }

    Ok(ReplayedDomains {
        snapshot,
        items,
        edges,
        taxonomy,
        fields,
        field_ids,
        entry_ids,
    })
}

/// Flatten replayed domain state into a deterministic sequence of `FactChange`
/// records that can be staged in bounded chunks into `Projection::apply_delta`.
pub(crate) fn collect_fact_changes(domains: &ReplayedDomains) -> Vec<FactChange> {
    let mut facts = Vec::new();

    // 1. Items (live, unfiled, deleted)
    for (&id, item) in domains.items.items() {
        let status = domains.items.status(id);
        if status == ItemStatus::Missing {
            continue;
        }
        facts.push(FactChange::Item(
            id,
            Some(ItemRead {
                status,
                item: Some(item.clone()),
            }),
        ));
    }

    // 2. Placements
    for (&id, placement) in domains.items.placements() {
        facts.push(FactChange::Placement(id, Some(placement.clone())));
    }

    // 3. Edges
    for (&id, record) in domains.edges.edges() {
        facts.push(FactChange::Edge(id, Some(record.clone())));
    }

    // 4. Taxonomy definitions and assignments
    for (id, def) in domains.taxonomy.type_definitions() {
        facts.push(FactChange::Type(id, Some(def)));
    }
    for (id, def) in domains.taxonomy.tag_definitions() {
        facts.push(FactChange::Tag(id, Some(def)));
    }
    for (id, assignment) in domains.taxonomy.assignments() {
        facts.push(FactChange::Assignment(id, Some(assignment)));
    }

    // 5. Field definitions, bindings, entries, and per-item validations
    for &field_id in &domains.field_ids {
        if let Some(def) = domains.fields.definition(field_id) {
            facts.push(FactChange::Field(field_id, Some(def)));
        }
    }

    let taxonomy_view = ReplayTaxonomyView {
        taxonomy: &domains.taxonomy,
        items: &domains.items,
    };

    // Emit bindings and validations via FieldStore::field_reads for every known
    // item, plus any standalone bindings on types that have no items yet.
    let mut emitted_bindings = BTreeSet::new();
    for &item_id in domains.items.items().keys() {
        for read in domains.fields.field_reads(&taxonomy_view, item_id) {
            for binding in read.bindings {
                if emitted_bindings.insert((binding.owner, binding.field)) {
                    facts.push(FactChange::Binding(
                        binding.owner,
                        binding.field,
                        Some(binding),
                    ));
                }
            }
            if !read.validation.agreed.is_empty() || !read.validation.diagnostics.is_empty() {
                facts.push(FactChange::FieldValidation(
                    item_id,
                    read.definition.id,
                    Some(read.validation),
                ));
            }
        }
    }
    for &entry_id in &domains.entry_ids {
        if let Some(entry) = domains.fields.entry(entry_id) {
            facts.push(FactChange::Entry(entry_id, Some(entry)));
        }
    }

    // 6. Library editions
    for (key, edition) in domains.snapshot.library_editions() {
        facts.push(FactChange::Edition(key, Some(edition.clone())));
    }

    // 7. Review cards and append-only review events
    for (&node, item) in domains.items.items() {
        let fallback;
        let cards = match domains.snapshot.saved_cards(node) {
            Some(saved) => saved,
            None => {
                fallback = cards_for_text(&item.body, &[], initial_card_identity(node));
                &fallback
            }
        };
        for card in cards {
            let key = CardKey { node, id: card.id };
            facts.push(FactChange::Card(key, Some(card.clone())));
        }
    }
    for (op_id, review) in domains.snapshot.review_events() {
        if review.is_valid() {
            facts.push(FactChange::Review(op_id, Box::new(*review)));
        }
    }

    // 8. Saved queries
    for (&node, def) in domains.fields.saved_queries() {
        facts.push(FactChange::SavedQuery(node, Some(def.clone())));
    }

    facts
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
