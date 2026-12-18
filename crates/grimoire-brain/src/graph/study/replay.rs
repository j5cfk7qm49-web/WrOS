//! Deterministic replay of Review cards, competing card text, child-outline
//! answers, and append-only review events over `publication::History` and
//! `ItemGraph`.

use std::collections::{BTreeMap, BTreeSet};

use crate::graph::items::{Item, ItemGraph, ItemStatus, Parent};
use crate::graph::projection::{FactChange, ItemRead};
use crate::graph::publication::History;
use crate::graph::{OperationId, Version};
use crate::model::{Change, Edit, NodeId, OpId};
use crate::review::{Card, CardKey, Review, Schedule, cards_for_text};

use super::{
    CardConflict, DueCard, DueSummary, MAX_CHILD_ANSWER_ITEMS, StudyCard, StudyCardState,
    StudyError, format_child_answer, is_visible_for_study,
};

/// Deterministic initial card-creation `OpId` for legacy notes that have no
/// explicit `NoteCards` record yet, matching `review_projection::initial_identity`.
pub fn initial_identity(node: NodeId) -> OpId {
    match node {
        NodeId::Note(id) => id,
        _ => OpId {
            clock: 0,
            device: 0,
        },
    }
}

/// Authoritative Study state replayed from `publication::History`.
#[derive(Clone, Debug)]
pub struct StudyState {
    items: ItemGraph,
    /// Causally maximal `NoteCards` versions per item (in ascending `OpId` order).
    /// Presence of an entry with `vec![]` means an explicit empty card list
    /// (e.g., a source capture) and suppresses fallback card derivation.
    card_sets: BTreeMap<NodeId, Vec<(OpId, Vec<Card>)>>,
    /// The note text each `NoteCards` edit saved alongside its cards, where
    /// the edit carried one, so a card set can be restored with its source.
    card_set_texts: BTreeMap<OpId, String>,
    /// Append-only review events keyed by their durable operation ID.
    reviews: BTreeMap<OpId, Review>,
    /// Replayed FSRS schedule per `CardKey`, kept even for deleted or
    /// conflicted cards.
    schedules: BTreeMap<CardKey, Schedule>,
    /// Causal tips of the history this state was replayed from, so an edit
    /// prepared against another revision can be refused.
    tips: BTreeSet<OperationId>,
}

impl StudyState {
    /// Replay items, placements, card sets, conflicts, and review schedules
    /// deterministically from `publication::History`.
    pub fn replay(history: &History) -> Result<Self, StudyError> {
        let items = ItemGraph::replay(history)?;
        let ready_legacy: BTreeMap<OpId, &Edit> = history
            .legacy
            .iter()
            .filter(|(id, _)| !history.legacy_pending.contains(*id))
            .map(|(&id, edit)| (id, edit))
            .collect();

        // Work backwards so undoing an Undo restores its original action,
        // matching `model.rs`.
        let mut undone = BTreeSet::new();
        for (&id, edit) in ready_legacy.iter().rev() {
            if undone.contains(&id) {
                continue;
            }
            if let Change::Undo { target } = edit.change {
                undone.insert(target);
            }
        }

        let mut card_sets: BTreeMap<NodeId, Vec<(OpId, Vec<Card>)>> = BTreeMap::new();
        let mut card_set_texts: BTreeMap<OpId, String> = BTreeMap::new();
        let mut reviews: BTreeMap<OpId, Review> = BTreeMap::new();

        for (&id, edit) in &ready_legacy {
            let active = !undone.contains(&id) && !items.is_undone(OperationId::Legacy(id));
            let content: &Change = if let Change::NoteCards {
                node,
                content,
                cards,
                ..
            } = &edit.change
            {
                if active {
                    let versions = card_sets.entry(*node).or_default();
                    assign_causal_version(&ready_legacy, versions, id, cards.clone());
                    if let Change::EditText { text, .. }
                    | Change::InsertText { text, .. }
                    | Change::CreateWithText { text, .. } = content.as_ref()
                    {
                        card_set_texts.insert(id, text.clone());
                    }
                }
                content
            } else {
                &edit.change
            };
            if let Change::ReviewCard { review } = content {
                // Historical grades are append-only even if note edits are undone.
                if let Some(existing) = reviews.insert(id, *review)
                    && existing != *review
                {
                    return Err(StudyError::Review(
                        crate::review::ReviewError::ConflictingId,
                    ));
                }
            }
        }

        // Replay schedules for every card that has at least one review event.
        let mut events_by_card: BTreeMap<CardKey, Vec<(OpId, &Review)>> = BTreeMap::new();
        for (&op_id, review) in &reviews {
            events_by_card
                .entry(review.card)
                .or_default()
                .push((op_id, review));
        }
        let mut schedules = BTreeMap::new();
        for (card_key, card_events) in events_by_card {
            if let Some(schedule) = Schedule::replay(card_events)? {
                schedules.insert(card_key, schedule);
            }
        }

        Ok(Self {
            items,
            card_sets,
            card_set_texts,
            reviews,
            schedules,
            tips: history.tips().clone(),
        })
    }

    pub fn items(&self) -> &ItemGraph {
        &self.items
    }

    /// Causal tips of the history this state was replayed from.
    pub fn tips(&self) -> &BTreeSet<OperationId> {
        &self.tips
    }

    /// Refuse to prepare an edit for `history` from a state replayed at a
    /// different revision: its checks would describe the wrong items.
    pub(crate) fn ensure_replayed_from(&self, history: &History) -> Result<(), StudyError> {
        if &self.tips == history.tips() {
            Ok(())
        } else {
            Err(StudyError::StudyStateStale)
        }
    }

    /// Raw causally maximal `NoteCards` versions recorded for `item`, if any.
    pub fn saved_card_versions(&self, item: NodeId) -> Option<&[(OpId, Vec<Card>)]> {
        self.card_sets.get(&item).map(Vec::as_slice)
    }

    /// Winning persisted card definitions for `item`, or fallback cards derived
    /// from the item body when no `NoteCards` record exists.
    pub fn effective_cards(&self, item: NodeId) -> Vec<Card> {
        if let Some(versions) = self.card_sets.get(&item) {
            return versions
                .last()
                .map(|(_, cards)| cards.clone())
                .unwrap_or_default();
        }
        let Some(record) = self.items.item(item) else {
            return Vec::new();
        };
        cards_for_text(&record.body, &[], initial_identity(item))
    }

    /// Resolve a child-supplied card answer using the item's live child outline
    /// order, reading only the first placement per distinct child item.
    pub fn child_answer(&self, item: NodeId) -> String {
        let mut seen_children = BTreeSet::new();
        let mut bodies = Vec::new();
        for placement in self.items.children(Parent::Item(item)) {
            if !seen_children.insert(placement.child) {
                continue;
            }
            if !is_visible_for_study(self.items.status(placement.child)) {
                continue;
            }
            let Some(child_item) = self.items.item(placement.child) else {
                continue;
            };
            if child_item.body.trim().is_empty() {
                continue;
            }
            bodies.push(child_item.body.clone());
            if bodies.len() == MAX_CHILD_ANSWER_ITEMS {
                break;
            }
        }
        format_child_answer(bodies)
    }

    /// Returns conflict details if `item` is live/unfiled and has competing
    /// card text (a present token with >1 causal alternatives) or competing
    /// `NoteCards` versions (>1 causally maximal card sets).
    pub fn card_conflict(&self, item: NodeId) -> Option<CardConflict> {
        if !is_visible_for_study(self.items.status(item)) {
            return None;
        }
        let record = self.items.item(item)?;
        let text_alternatives = competing_text_alternatives(record);
        let card_versions = self.card_sets.get(&item);
        let has_card_set_conflict = card_versions.is_some_and(|versions| versions.len() > 1);
        if text_alternatives.is_empty() && !has_card_set_conflict {
            return None;
        }
        let attached_events = self.item_review_events(item);
        let has_card_signal = !self.effective_cards(item).is_empty()
            || has_card_set_conflict
            || !attached_events.is_empty()
            || text_alternatives.iter().any(|alts| {
                alts.iter()
                    .any(|version| crate::review::looks_like_card(&version.value))
            });
        if !has_card_signal {
            return None;
        }
        let card_set_texts = card_versions
            .map(|versions| {
                versions
                    .iter()
                    .filter_map(|(op, _)| {
                        let text = self.card_set_texts.get(op)?;
                        Some((OperationId::Legacy(*op), text.clone()))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let card_set_alternatives = card_versions
            .map(|versions| {
                versions
                    .iter()
                    .map(|(op, cards)| Version {
                        origin: OperationId::Legacy(*op),
                        value: cards.clone(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let multi_token = record.tokens.iter().filter(|t| t.present).count() > 1;
        Some(CardConflict {
            item,
            text_alternatives,
            card_set_alternatives,
            card_set_texts,
            body: record.body.clone(),
            attached_events,
            multi_token,
        })
    }

    /// All live/unfiled items currently requiring conflict review before their
    /// cards can be graded.
    pub fn conflicted_items(&self) -> Vec<CardConflict> {
        self.items
            .items()
            .keys()
            .filter_map(|&item| self.card_conflict(item))
            .collect()
    }

    /// Returns all cards belonging to `item`, with resolved answers, state, and
    /// schedules.
    pub fn cards_for_item(&self, item: NodeId) -> Vec<StudyCard> {
        let status = self.items.status(item);
        let conflicted = self.card_conflict(item).is_some();
        let cards = self.effective_cards(item);
        let mut child_answer_cache: Option<String> = None;

        cards
            .into_iter()
            .map(|card| {
                let key = CardKey {
                    node: item,
                    id: card.id,
                };
                let from_children = card.answer.is_empty();
                let answer = if from_children {
                    child_answer_cache
                        .get_or_insert_with(|| self.child_answer(item))
                        .clone()
                } else {
                    card.answer.clone()
                };
                let state = match status {
                    ItemStatus::Live | ItemStatus::Unfiled => {
                        if conflicted {
                            StudyCardState::Conflicted
                        } else if from_children && answer.is_empty() {
                            StudyCardState::AwaitingChildren
                        } else {
                            StudyCardState::Ready
                        }
                    }
                    ItemStatus::Deleted => StudyCardState::HiddenDeleted,
                    other => StudyCardState::Unavailable(other),
                };
                let schedule = self.schedules.get(&key).copied();
                let review_count = schedule.map_or(0, |s| s.reviews);
                StudyCard {
                    key,
                    prompt: card.prompt.clone(),
                    card,
                    answer,
                    from_children,
                    state,
                    schedule,
                    review_count,
                }
            })
            .collect()
    }

    /// Look up a single card by its stable `CardKey`.
    pub fn card(&self, key: CardKey) -> Option<StudyCard> {
        self.cards_for_item(key.node)
            .into_iter()
            .find(|card| card.key == key)
    }

    /// All cards across all known items (including hidden/deleted and
    /// conflicted items for inspection or restore).
    pub fn all_cards(&self) -> Vec<StudyCard> {
        let mut result = Vec::new();
        for &item in self.items.items().keys() {
            result.extend(self.cards_for_item(item));
        }
        result
    }

    /// Compute the deterministic, deduplicated due set at `now`, optionally
    /// restricted to a set of distinct item IDs.
    pub fn due_cards(&self, now: i64, filter: Option<&BTreeSet<NodeId>>) -> DueSummary {
        let mut due: Vec<(i64, CardKey, DueCard)> = Vec::new();
        let mut seen_keys = BTreeSet::new();

        for &item in self.items.items().keys() {
            if let Some(allowed) = filter
                && !allowed.contains(&item)
            {
                continue;
            }
            for study_card in self.cards_for_item(item) {
                if study_card.state != StudyCardState::Ready {
                    continue;
                }
                if !seen_keys.insert(study_card.key) {
                    continue;
                }
                let sort_due = study_card.schedule.map_or(i64::MIN, |s| s.due_at);
                if sort_due <= now {
                    due.push((
                        sort_due,
                        study_card.key,
                        DueCard {
                            key: study_card.key,
                            prompt: study_card.prompt,
                            answer: study_card.answer,
                            from_children: study_card.from_children,
                            due_at: study_card.schedule.map(|s| s.due_at),
                            reviews: study_card.review_count,
                        },
                    ));
                }
            }
        }

        due.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        let cards: Vec<DueCard> = due.into_iter().map(|(_, _, card)| card).collect();
        DueSummary {
            count: cards.len(),
            cards,
        }
    }

    /// All append-only review events recorded for `key`, ordered by
    /// `(effective_at, op_id)` (preserved even if the item is deleted or
    /// conflicted).
    pub fn review_events(&self, key: CardKey) -> Vec<(OpId, Review)> {
        let mut events: Vec<(OpId, Review)> = self
            .reviews
            .iter()
            .filter(|(_, event)| event.card == key)
            .map(|(&id, &event)| (id, event))
            .collect();
        events.sort_by_key(|(id, event)| (event.effective_at, *id));
        events
    }

    /// All append-only review events recorded for any card belonging to `item`.
    pub fn item_review_events(&self, item: NodeId) -> Vec<(OpId, Review)> {
        let mut events: Vec<(OpId, Review)> = self
            .reviews
            .iter()
            .filter(|(_, event)| event.card.node == item)
            .map(|(&id, &event)| (id, event))
            .collect();
        events.sort_by_key(|(id, event)| (event.effective_at, *id));
        events
    }

    /// All append-only review events in the replayed history.
    pub fn all_review_events(&self) -> &BTreeMap<OpId, Review> {
        &self.reviews
    }

    /// Replayed schedule for `key`, if any review events exist (available even
    /// when the item is deleted or conflicted).
    pub fn schedule(&self, key: CardKey) -> Option<Schedule> {
        self.schedules.get(&key).copied()
    }

    /// Latest `effective_at` timestamp recorded on `device` for `key`, used to
    /// clamp backwards clock jumps when capturing a new grade.
    pub fn last_on_device(&self, key: CardKey, device: u64) -> Option<i64> {
        self.reviews
            .iter()
            .filter(|(op_id, event)| op_id.device == device && event.card == key)
            .map(|(_, event)| event.effective_at)
            .max()
    }

    /// Emit projection `FactChange`s for items, placements, cards, and review
    /// events so `ReferenceProjection` and `SqliteProjection` can be populated
    /// from the same authoritative replay.
    pub fn to_fact_changes(&self) -> Vec<FactChange> {
        let mut changes = Vec::new();
        for (&id, item) in self.items.items() {
            changes.push(FactChange::Item(
                id,
                Some(ItemRead {
                    status: self.items.status(id),
                    item: Some(item.clone()),
                }),
            ));
        }
        for (&id, placement) in self.items.placements() {
            changes.push(FactChange::Placement(id, Some(placement.clone())));
        }
        for &item in self.items.items().keys() {
            for card in self.effective_cards(item) {
                let key = CardKey {
                    node: item,
                    id: card.id,
                };
                changes.push(FactChange::Card(key, Some(card)));
            }
        }
        for (&op_id, &review) in &self.reviews {
            changes.push(FactChange::Review(op_id, Box::new(review)));
        }
        changes
    }
}

pub(crate) fn competing_text_alternatives(item: &Item) -> Vec<Vec<Version<String>>> {
    item.tokens
        .iter()
        .filter(|token| token.present && token.alternatives.len() > 1)
        .map(|token| token.alternatives.clone())
        .collect()
}

fn assign_causal_version<T>(
    edits: &BTreeMap<OpId, &Edit>,
    versions: &mut Vec<(OpId, T)>,
    id: OpId,
    value: T,
) {
    versions.retain(|(existing, _)| !depends_on_legacy(edits, id, *existing));
    if !versions
        .iter()
        .any(|(existing, _)| *existing == id || depends_on_legacy(edits, *existing, id))
    {
        versions.push((id, value));
        versions.sort_by_key(|(op_id, _)| *op_id);
    }
}

fn depends_on_legacy(edits: &BTreeMap<OpId, &Edit>, later: OpId, earlier: OpId) -> bool {
    if later <= earlier {
        return false;
    }
    let Some(edit) = edits.get(&later) else {
        return false;
    };
    if edit.dependencies.contains(&earlier) {
        return true;
    }
    let mut stack: Vec<OpId> = edit.dependencies.iter().copied().collect();
    let mut seen = BTreeSet::new();
    while let Some(current) = stack.pop() {
        if current <= earlier || !seen.insert(current) {
            continue;
        }
        if let Some(current_edit) = edits.get(&current) {
            if current_edit.dependencies.contains(&earlier) {
                return true;
            }
            stack.extend(current_edit.dependencies.iter().copied());
        }
    }
    false
}
