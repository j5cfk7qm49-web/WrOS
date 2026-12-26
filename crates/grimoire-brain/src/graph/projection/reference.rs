//! In-memory logical reference projection for the Brain graph.
//!
//! Serves as the conformance oracle for the SQLite projection and any future
//! index implementation.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

use crate::graph::edges::{Direction, EdgeId, EdgeRecord};
use crate::graph::fields::{EntryId, FieldBinding, FieldDefinition, FieldEntry, Validation};
use crate::graph::items::{ItemStatus, Parent, Placement, PlacementId};
use crate::graph::projection::codec::{
    decode_children_cursor, decode_connections_cursor, encode_children_cursor,
    encode_connections_cursor, encode_edge_id, encode_edge_kind, encode_order_key,
    encode_placement_id, validate_cursor_scope, validate_delta_header, validate_fact_change,
};
use crate::graph::projection::{
    Cursor, Delta, FactChange, FieldRead, IndexStatus, ItemRead, Page, Projection, ProjectionError,
    QueryPage, ReadRevision, ReadScope, ReadStamp, Revision, SchemaPreview, check_cancelled,
};
use crate::graph::query::{CancelHandle, Limits, SavedDefinition};
use crate::graph::taxonomy::{
    Assignment, Relation, RelationId, TagDefinition, TagId, TypeDefinition, TypeId,
};
use crate::graph::{Lifecycle, NotBuiltYet};
use crate::library::{Edition, EditionKey};
use crate::model::{FieldId, NodeId, OpId};
use crate::review::{Card, CardKey, Review, Schedule};

#[cfg(test)]
static PLACEMENT_VISITS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
#[cfg(test)]
static EDGE_VISITS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

#[cfg(test)]
pub(crate) fn reset_scan_counters() {
    PLACEMENT_VISITS.store(0, std::sync::atomic::Ordering::Relaxed);
    EDGE_VISITS.store(0, std::sync::atomic::Ordering::Relaxed);
}

#[cfg(test)]
pub(crate) fn placement_visits() -> usize {
    PLACEMENT_VISITS.load(std::sync::atomic::Ordering::Relaxed)
}

#[cfg(test)]
pub(crate) fn edge_visits() -> usize {
    EDGE_VISITS.load(std::sync::atomic::Ordering::Relaxed)
}

#[derive(Clone, Debug)]
struct ReferenceState {
    stamp: ReadStamp,
    /// Counts applied deltas, so a cursor can tell its facts changed even
    /// when the revision didn't.
    publication: u64,
    items: BTreeMap<NodeId, ItemRead>,
    placements: BTreeMap<PlacementId, Placement>,
    children_by_parent: BTreeMap<Parent, BTreeSet<PlacementId>>,
    edges: BTreeMap<EdgeId, EdgeRecord>,
    outgoing_by_item: BTreeMap<NodeId, BTreeSet<EdgeId>>,
    incoming_by_item: BTreeMap<NodeId, BTreeSet<EdgeId>>,
    types: BTreeMap<TypeId, TypeDefinition>,
    tags: BTreeMap<TagId, TagDefinition>,
    assignments: BTreeMap<RelationId, Assignment>,
    fields: BTreeMap<FieldId, FieldDefinition>,
    bindings: BTreeMap<(TypeId, FieldId), FieldBinding>,
    entries: BTreeMap<EntryId, FieldEntry>,
    validations: BTreeMap<(NodeId, FieldId), Validation>,
    editions: BTreeMap<EditionKey, Edition>,
    cards: BTreeMap<CardKey, Card>,
    reviews: BTreeMap<OpId, Review>,
    saved_queries: BTreeMap<NodeId, SavedDefinition>,
}

impl ReferenceState {
    fn new(revision: Revision) -> Self {
        Self {
            stamp: ReadStamp {
                revision,
                status: IndexStatus::Current,
            },
            publication: 0,
            items: BTreeMap::new(),
            placements: BTreeMap::new(),
            children_by_parent: BTreeMap::new(),
            edges: BTreeMap::new(),
            outgoing_by_item: BTreeMap::new(),
            incoming_by_item: BTreeMap::new(),
            types: BTreeMap::new(),
            tags: BTreeMap::new(),
            assignments: BTreeMap::new(),
            fields: BTreeMap::new(),
            bindings: BTreeMap::new(),
            entries: BTreeMap::new(),
            validations: BTreeMap::new(),
            editions: BTreeMap::new(),
            cards: BTreeMap::new(),
            reviews: BTreeMap::new(),
            saved_queries: BTreeMap::new(),
        }
    }

    /// Return the error [`Self::apply_change`] would give for any change in
    /// `changes` applied in order, without changing anything. Only reviews
    /// can be refused after validation: a review ID can't be used for
    /// different reviews, and the reviews are replayed against a copy of the
    /// affected cards' reviews.
    fn check_batch(&self, changes: &[FactChange]) -> Result<(), ProjectionError> {
        let mut cards = BTreeSet::new();
        for change in changes {
            validate_fact_change(change)?;
            if let FactChange::Review(_, review) = change {
                cards.insert(review.card);
            }
        }
        if cards.is_empty() {
            return Ok(());
        }
        let mut reviews: BTreeMap<OpId, Review> = self
            .reviews
            .iter()
            .filter(|(_, review)| cards.contains(&review.card))
            .map(|(id, review)| (*id, *review))
            .collect();
        for change in changes {
            let FactChange::Review(op_id, review) = change else {
                continue;
            };
            // The copy lacks reviews of cards the batch doesn't name, so look
            // for the ID among all stored reviews too.
            if let Some(existing) = reviews.get(op_id).or_else(|| self.reviews.get(op_id))
                && existing != review.as_ref()
            {
                return Err(ProjectionError::InvalidDelta);
            }
            reviews.insert(*op_id, **review);
            let card = review.card;
            let history = reviews
                .iter()
                .filter(|(_, event)| event.card == card)
                .map(|(id, event)| (*id, event));
            Schedule::replay(history).map_err(|_| ProjectionError::InvalidDelta)?;
        }
        Ok(())
    }

    fn apply_change(&mut self, change: &FactChange) -> Result<(), ProjectionError> {
        validate_fact_change(change)?;
        match change {
            FactChange::Item(id, Some(read)) => {
                self.items.insert(*id, read.clone());
            }
            FactChange::Item(id, None) => {
                self.items.remove(id);
            }
            FactChange::Placement(id, Some(placement)) => {
                if let Some(prev) = self.placements.get(id)
                    && let Some(bucket) = self.children_by_parent.get_mut(&prev.position.parent)
                {
                    bucket.remove(id);
                    if bucket.is_empty() {
                        self.children_by_parent.remove(&prev.position.parent);
                    }
                }
                if placement.lifecycle == Lifecycle::Live {
                    self.children_by_parent
                        .entry(placement.position.parent)
                        .or_default()
                        .insert(*id);
                }
                self.placements.insert(*id, placement.clone());
            }
            FactChange::Placement(id, None) => {
                if let Some(prev) = self.placements.remove(id)
                    && let Some(bucket) = self.children_by_parent.get_mut(&prev.position.parent)
                {
                    bucket.remove(id);
                    if bucket.is_empty() {
                        self.children_by_parent.remove(&prev.position.parent);
                    }
                }
            }
            FactChange::Edge(id, Some(edge)) => {
                if let Some(prev) = self.edges.get(id) {
                    if let Some(bucket) = self.outgoing_by_item.get_mut(&prev.edge.from) {
                        bucket.remove(id);
                        if bucket.is_empty() {
                            self.outgoing_by_item.remove(&prev.edge.from);
                        }
                    }
                    if let Some(bucket) = self.incoming_by_item.get_mut(&prev.edge.to) {
                        bucket.remove(id);
                        if bucket.is_empty() {
                            self.incoming_by_item.remove(&prev.edge.to);
                        }
                    }
                }
                if edge.edge.lifecycle == Lifecycle::Live {
                    self.outgoing_by_item
                        .entry(edge.edge.from)
                        .or_default()
                        .insert(*id);
                    self.incoming_by_item
                        .entry(edge.edge.to)
                        .or_default()
                        .insert(*id);
                }
                self.edges.insert(*id, edge.clone());
            }
            FactChange::Edge(id, None) => {
                if let Some(prev) = self.edges.remove(id) {
                    if let Some(bucket) = self.outgoing_by_item.get_mut(&prev.edge.from) {
                        bucket.remove(id);
                        if bucket.is_empty() {
                            self.outgoing_by_item.remove(&prev.edge.from);
                        }
                    }
                    if let Some(bucket) = self.incoming_by_item.get_mut(&prev.edge.to) {
                        bucket.remove(id);
                        if bucket.is_empty() {
                            self.incoming_by_item.remove(&prev.edge.to);
                        }
                    }
                }
            }
            FactChange::Type(id, Some(def)) => {
                self.types.insert(*id, def.clone());
            }
            FactChange::Type(id, None) => {
                self.types.remove(id);
            }
            FactChange::Tag(id, Some(def)) => {
                self.tags.insert(*id, def.clone());
            }
            FactChange::Tag(id, None) => {
                self.tags.remove(id);
            }
            FactChange::Assignment(id, Some(assignment)) => {
                self.assignments.insert(*id, assignment.clone());
            }
            FactChange::Assignment(id, None) => {
                self.assignments.remove(id);
            }
            FactChange::Field(id, Some(def)) => {
                self.fields.insert(*id, def.clone());
            }
            FactChange::Field(id, None) => {
                self.fields.remove(id);
            }
            FactChange::Binding(owner, field, Some(binding)) => {
                self.bindings.insert((*owner, *field), binding.clone());
            }
            FactChange::Binding(owner, field, None) => {
                self.bindings.remove(&(*owner, *field));
            }
            FactChange::Entry(id, Some(entry)) => {
                self.entries.insert(*id, entry.clone());
            }
            FactChange::Entry(id, None) => {
                self.entries.remove(id);
            }
            FactChange::FieldValidation(item, field, Some(validation)) => {
                self.validations.insert((*item, *field), validation.clone());
            }
            FactChange::FieldValidation(item, field, None) => {
                self.validations.remove(&(*item, *field));
            }
            FactChange::Edition(key, Some(edition)) => {
                self.editions.insert(*key, edition.clone());
            }
            FactChange::Edition(key, None) => {
                self.editions.remove(key);
            }
            FactChange::Card(key, Some(card)) => {
                self.cards.insert(*key, card.clone());
            }
            FactChange::Card(key, None) => {
                self.cards.remove(key);
            }
            FactChange::Review(op_id, review) => {
                if let Some(existing) = self.reviews.get(op_id)
                    && existing != review.as_ref()
                {
                    return Err(ProjectionError::InvalidDelta);
                }
                self.reviews.insert(*op_id, **review);
                let card = review.card;
                let history = self
                    .reviews
                    .iter()
                    .filter(|(_, event)| event.card == card)
                    .map(|(id, event)| (*id, event));
                Schedule::replay(history).map_err(|_| ProjectionError::InvalidDelta)?;
            }
            FactChange::SavedQuery(node, Some(def)) => {
                self.saved_queries.insert(*node, def.clone());
            }
            FactChange::SavedQuery(node, None) => {
                self.saved_queries.remove(node);
            }
        }
        Ok(())
    }

    fn effective_type_set(&self, item: NodeId) -> BTreeSet<TypeId> {
        let mut visited = BTreeSet::new();
        let mut queue = VecDeque::new();
        for assignment in self.assignments.values() {
            if assignment.lifecycle != Lifecycle::Live {
                continue;
            }
            if let Relation::TypeMembership {
                item: subject,
                member_of,
            } = assignment.relation
                && subject == item
                && visited.insert(member_of)
            {
                queue.push_back(member_of);
            }
        }
        while let Some(current) = queue.pop_front() {
            for assignment in self.assignments.values() {
                if assignment.lifecycle != Lifecycle::Live {
                    continue;
                }
                if let Relation::TypeExtension { child, parent } = assignment.relation
                    && child == current
                    && visited.insert(parent)
                {
                    queue.push_back(parent);
                }
            }
        }
        visited
    }

    fn is_type_live(&self, ty: TypeId) -> bool {
        self.types
            .get(&ty)
            .is_some_and(|def| def.lifecycle == Lifecycle::Live)
    }

    fn is_item_visible_for_review(&self, node: NodeId) -> bool {
        self.items
            .get(&node)
            .is_some_and(|read| matches!(read.status, ItemStatus::Live | ItemStatus::Unfiled))
    }
}

/// Reference in-memory implementation of [`Projection`].
#[derive(Clone, Debug)]
pub struct ReferenceProjection {
    state: Arc<ReferenceState>,
}

impl ReferenceProjection {
    pub fn new(initial: Revision) -> Self {
        Self {
            state: Arc::new(ReferenceState::new(initial)),
        }
    }

    pub fn set_status(&mut self, status: IndexStatus) {
        let mut next = (*self.state).clone();
        next.stamp.status = status;
        self.state = Arc::new(next);
    }

    /// Apply a staging batch in place when this projection has sole ownership
    /// of its state (no live [`ReferenceRead`] handles), avoiding an `O(N)`
    /// full-state clone per staging batch. Falls back to copy-on-write
    /// [`Projection::apply_delta`] if a reader is currently pinned.
    pub(crate) fn apply_staging_delta(&mut self, delta: &Delta) -> Result<(), ProjectionError> {
        validate_delta_header(&self.state.stamp.revision, delta)?;
        // In-place application can't be undone halfway, so find out first
        // whether any change would be refused: a batch goes in whole or not
        // at all.
        self.state.check_batch(&delta.changes)?;
        if let Some(state) = Arc::get_mut(&mut self.state) {
            for change in &delta.changes {
                state.apply_change(change)?;
            }
            state.stamp.revision = delta.to.clone();
            state.publication = state.publication.wrapping_add(1);
            Ok(())
        } else {
            self.apply_delta(delta)
        }
    }
}

/// Pinned immutable read handle for [`ReferenceProjection`].
#[derive(Clone, Debug)]
pub struct ReferenceRead {
    state: Arc<ReferenceState>,
}

impl Projection for ReferenceProjection {
    type Read = ReferenceRead;

    fn open_read(&self) -> Result<Self::Read, ProjectionError> {
        Ok(ReferenceRead {
            state: Arc::clone(&self.state),
        })
    }

    fn apply_delta(&mut self, delta: &Delta) -> Result<(), ProjectionError> {
        validate_delta_header(&self.state.stamp.revision, delta)?;
        let mut next = (*self.state).clone();
        for change in &delta.changes {
            next.apply_change(change)?;
        }
        next.stamp.revision = delta.to.clone();
        next.publication = next.publication.wrapping_add(1);
        self.state = Arc::new(next);
        Ok(())
    }
}

impl ReadRevision for ReferenceRead {
    fn stamp(&self) -> &ReadStamp {
        &self.state.stamp
    }

    fn item(&self, id: NodeId) -> Result<ItemRead, ProjectionError> {
        Ok(self.state.items.get(&id).cloned().unwrap_or(ItemRead {
            status: ItemStatus::Missing,
            item: None,
        }))
    }

    fn unfiled_roots(&self) -> Result<Vec<NodeId>, ProjectionError> {
        let placed: BTreeSet<NodeId> = self
            .state
            .placements
            .values()
            .filter(|placement| placement.lifecycle == Lifecycle::Live)
            .map(|placement| placement.child)
            .collect();
        let roots = self
            .state
            .items
            .iter()
            .filter(|(id, read)| {
                let is_schema_def = self
                    .state
                    .types
                    .get(&TypeId::Item(**id))
                    .is_some_and(|def| def.lifecycle == Lifecycle::Live)
                    || self
                        .state
                        .tags
                        .get(id)
                        .is_some_and(|def| def.lifecycle == Lifecycle::Live);
                !is_schema_def
                    && matches!(read.status, ItemStatus::Live | ItemStatus::Unfiled)
                    && read
                        .item
                        .as_ref()
                        .is_some_and(|item| item.lifecycle == Lifecycle::Live)
                    && !placed.contains(id)
            })
            .map(|(id, _)| *id)
            .collect();
        Ok(roots)
    }

    fn children(
        &self,
        parent: Parent,
        cursor: Option<&Cursor>,
        count: usize,
    ) -> Result<Page<Placement>, ProjectionError> {
        let scope = ReadScope::Children(parent);
        let after = match cursor {
            Some(cursor) => {
                validate_cursor_scope(&self.state.stamp.revision, &scope, cursor)?;
                Some(decode_children_cursor(
                    &cursor.position,
                    self.state.publication,
                )?)
            }
            None => None,
        };
        if count == 0 {
            return Ok(Page {
                rows: Vec::new(),
                next: None,
            });
        }

        let Some(child_ids) = self.state.children_by_parent.get(&parent) else {
            return Ok(Page {
                rows: Vec::new(),
                next: None,
            });
        };
        let mut matching: Vec<(Vec<u8>, Vec<u8>, Placement)> = child_ids
            .iter()
            .filter_map(|id| self.state.placements.get(id))
            .filter(|placement| {
                #[cfg(test)]
                PLACEMENT_VISITS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                placement.lifecycle == Lifecycle::Live && placement.position.parent == parent
            })
            .filter_map(|placement| {
                let order_key = encode_order_key(&placement.position.order);
                let id_key = encode_placement_id(placement.id);
                if let Some((after_order, after_id)) = &after
                    && (&order_key, &id_key) <= (after_order, after_id)
                {
                    return None;
                }
                Some((order_key, id_key, placement.clone()))
            })
            .collect();
        matching.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

        let has_more = matching.len() > count;
        let rows: Vec<Placement> = matching
            .into_iter()
            .take(count)
            .map(|(_, _, placement)| placement)
            .collect();
        let next = if has_more {
            rows.last().map(|last| Cursor {
                revision: self.state.stamp.revision.clone(),
                scope,
                position: encode_children_cursor(
                    self.state.publication,
                    &last.position.order,
                    last.id,
                ),
            })
        } else {
            None
        };
        Ok(Page { rows, next })
    }

    fn connections(
        &self,
        item: NodeId,
        direction: Direction,
        cursor: Option<&Cursor>,
        count: usize,
    ) -> Result<Page<EdgeRecord>, ProjectionError> {
        let scope = ReadScope::Connections(item, direction);
        let after = match cursor {
            Some(cursor) => {
                validate_cursor_scope(&self.state.stamp.revision, &scope, cursor)?;
                Some(decode_connections_cursor(
                    &cursor.position,
                    self.state.publication,
                )?)
            }
            None => None,
        };
        if count == 0 {
            return Ok(Page {
                rows: Vec::new(),
                next: None,
            });
        }

        let edge_ids = match direction {
            Direction::Outgoing => self.state.outgoing_by_item.get(&item),
            Direction::Incoming => self.state.incoming_by_item.get(&item),
        };
        let Some(edge_ids) = edge_ids else {
            return Ok(Page {
                rows: Vec::new(),
                next: None,
            });
        };
        let mut matching: Vec<(Vec<u8>, Vec<u8>, EdgeRecord)> = edge_ids
            .iter()
            .filter_map(|id| self.state.edges.get(id))
            .filter(|record| {
                #[cfg(test)]
                EDGE_VISITS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                record.edge.lifecycle == Lifecycle::Live
                    && match direction {
                        Direction::Outgoing => record.edge.from == item,
                        Direction::Incoming => record.edge.to == item,
                    }
            })
            .filter_map(|record| {
                let kind_key = encode_edge_kind(record.edge.kind);
                let id_key = encode_edge_id(record.edge.id);
                if let Some((after_kind, after_id)) = &after
                    && (&kind_key, &id_key) <= (after_kind, after_id)
                {
                    return None;
                }
                Some((kind_key, id_key, record.clone()))
            })
            .collect();
        matching.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

        let has_more = matching.len() > count;
        let rows: Vec<EdgeRecord> = matching
            .into_iter()
            .take(count)
            .map(|(_, _, record)| record)
            .collect();
        let next = if has_more {
            rows.last().map(|last| Cursor {
                revision: self.state.stamp.revision.clone(),
                scope,
                position: encode_connections_cursor(
                    self.state.publication,
                    last.edge.kind,
                    last.edge.id,
                ),
            })
        } else {
            None
        };
        Ok(Page { rows, next })
    }

    fn effective_types(&self, item: NodeId) -> Result<Vec<TypeId>, ProjectionError> {
        Ok(self.state.effective_type_set(item).into_iter().collect())
    }

    fn fields(&self, item: NodeId) -> Result<Vec<FieldRead>, ProjectionError> {
        let mut types = self.state.effective_type_set(item);
        // A removed type keeps its place among the item's types, but binds no
        // fields.
        types.retain(|ty| self.state.is_type_live(*ty));
        let mut field_ids = BTreeSet::new();
        for &(owner, field) in self.state.bindings.keys() {
            if types.contains(&owner) {
                field_ids.insert(field);
            }
        }
        for entry in self.state.entries.values() {
            if entry.item == item {
                field_ids.insert(entry.field);
            }
        }
        for &(node, field) in self.state.validations.keys() {
            if node == item {
                field_ids.insert(field);
            }
        }

        let mut result = Vec::new();
        for field_id in field_ids {
            let Some(definition) = self.state.fields.get(&field_id).cloned() else {
                continue;
            };
            let bindings: Vec<FieldBinding> = types
                .iter()
                .filter_map(|owner| self.state.bindings.get(&(*owner, field_id)).cloned())
                .collect();
            let entries: Vec<FieldEntry> = self
                .state
                .entries
                .values()
                .filter(|entry| entry.item == item && entry.field == field_id)
                .cloned()
                .collect();
            let validation = self
                .state
                .validations
                .get(&(item, field_id))
                .cloned()
                .unwrap_or(Validation {
                    agreed: Vec::new(),
                    diagnostics: Vec::new(),
                });
            result.push(FieldRead {
                definition,
                bindings,
                entries,
                validation,
            });
        }
        Ok(result)
    }

    fn edition(&self, key: EditionKey) -> Result<Option<Edition>, ProjectionError> {
        Ok(self.state.editions.get(&key).cloned())
    }

    fn due_cards(
        &self,
        now: i64,
        items: Option<&BTreeSet<NodeId>>,
    ) -> Result<Vec<CardKey>, ProjectionError> {
        let mut due: Vec<(i64, CardKey)> = Vec::new();
        for &key in self.state.cards.keys() {
            if !self.state.is_item_visible_for_review(key.node) {
                continue;
            }
            if let Some(filter) = items
                && !filter.contains(&key.node)
            {
                continue;
            }
            let history = self
                .state
                .reviews
                .iter()
                .filter(|(_, event)| event.card == key)
                .map(|(id, event)| (*id, event));
            let schedule =
                Schedule::replay(history).map_err(|err| ProjectionError::Index(err.to_string()))?;
            let due_at = schedule.map_or(i64::MIN, |state| state.due_at);
            if due_at <= now {
                due.push((due_at, key));
            }
        }
        due.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        Ok(due.into_iter().map(|(_, key)| key).collect())
    }

    fn run_query(
        &self,
        query: &SavedDefinition,
        cursor: Option<&Cursor>,
        _limits: Limits,
        cancel: &CancelHandle,
    ) -> Result<QueryPage, ProjectionError> {
        check_cancelled(cancel)?;
        if let Some(cursor) = cursor {
            validate_cursor_scope(
                &self.state.stamp.revision,
                &ReadScope::Query(query.clone()),
                cursor,
            )?;
        }
        Err(NotBuiltYet.into())
    }

    fn preview_schema(
        &self,
        _proposal: &[FactChange],
        _limits: Limits,
        cancel: &CancelHandle,
    ) -> Result<SchemaPreview, ProjectionError> {
        check_cancelled(cancel)?;
        Err(NotBuiltYet.into())
    }
}

#[cfg(test)]
mod staging_tests;

#[cfg(test)]
mod r124_tests {
    use super::*;
    use crate::graph::LibraryId;
    use crate::graph::items::Item;
    use crate::graph::projection::GRAPH_PROJECTION_SCHEMA;

    fn rev(lib: u64) -> Revision {
        Revision {
            library: LibraryId(lib),
            frontier: BTreeSet::new(),
            schema: GRAPH_PROJECTION_SCHEMA,
        }
    }

    #[test]
    fn apply_staging_delta_mutates_in_place_and_apply_delta_keeps_cow() {
        let mut proj = ReferenceProjection::new(rev(1));
        let ptr_before = Arc::as_ptr(&proj.state);
        let item_id = NodeId::Note(OpId {
            clock: 1,
            device: 1,
        });
        let delta = Delta {
            from: rev(1),
            to: rev(1),
            changes: vec![FactChange::Item(
                item_id,
                Some(ItemRead {
                    status: ItemStatus::Unfiled,
                    item: Some(Item {
                        id: item_id,
                        lifecycle: Lifecycle::Live,
                        body: "In-place".into(),
                        tokens: Vec::new(),
                    }),
                }),
            )],
        };
        proj.apply_staging_delta(&delta)
            .expect("in-place staging delta succeeds");
        assert_eq!(
            Arc::as_ptr(&proj.state),
            ptr_before,
            "sole-owner staging should mutate Arc<ReferenceState> in place"
        );
        assert_eq!(
            proj.open_read()
                .unwrap()
                .item(item_id)
                .unwrap()
                .item
                .unwrap()
                .body,
            "In-place"
        );

        // With a pinned reader, public apply_delta keeps copy-on-write isolation.
        let pinned = proj.open_read().unwrap();
        let item2 = NodeId::Note(OpId {
            clock: 2,
            device: 1,
        });
        let delta2 = Delta {
            from: rev(1),
            to: rev(1),
            changes: vec![FactChange::Item(
                item2,
                Some(ItemRead {
                    status: ItemStatus::Unfiled,
                    item: Some(Item {
                        id: item2,
                        lifecycle: Lifecycle::Live,
                        body: "Second".into(),
                        tokens: Vec::new(),
                    }),
                }),
            )],
        };
        proj.apply_delta(&delta2).expect("apply_delta succeeds");
        assert_eq!(pinned.item(item2).unwrap().status, ItemStatus::Missing);
        assert_eq!(
            proj.open_read().unwrap().item(item2).unwrap().status,
            ItemStatus::Unfiled
        );
    }
}
