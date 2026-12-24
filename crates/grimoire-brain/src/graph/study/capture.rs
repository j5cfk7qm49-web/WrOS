//! Card capture, source-capture card suppression, card-preserving edits,
//! conflict resolution, and append-only grade preparation in v1-compatible
//! Loro format.

use std::collections::BTreeSet;

use chrono::{DateTime, FixedOffset};

use crate::graph::OperationId;
use crate::graph::items::ItemStatus;
use crate::graph::publication::History;
use crate::model::{Change, Edit, NodeId, OpId, Place};
use crate::review::{Card, CardKey, Review, cards_for_text, looks_like_card};

use super::replay::{StudyState, initial_identity};
use super::{ConflictVersions, StudyCardState, StudyError};

/// Editable card draft started either standalone or from **Make card…** on a
/// reader capture item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardDraft {
    pub text: String,
    pub source_capture: Option<NodeId>,
    pub added_links: BTreeSet<NodeId>,
    pub tag: Option<NodeId>,
    pub preview_cards: Vec<Card>,
}

impl CardDraft {
    /// Start a separate linked card draft from a reader capture item
    /// (**Make card…**). Links back to `capture_item` without mutating the
    /// capture itself.
    pub fn from_capture(
        capture_item: NodeId,
        text: impl Into<String>,
        tag: Option<NodeId>,
        preview_op: OpId,
    ) -> Self {
        let text = text.into();
        let mut added_links = BTreeSet::new();
        added_links.insert(capture_item);
        let preview_cards = cards_for_text(&text, &[], preview_op);
        Self {
            text,
            source_capture: Some(capture_item),
            added_links,
            tag,
            preview_cards,
        }
    }

    /// Start a standalone card draft.
    pub fn standalone(text: impl Into<String>, tag: Option<NodeId>, preview_op: OpId) -> Self {
        let text = text.into();
        let preview_cards = cards_for_text(&text, &[], preview_op);
        Self {
            text,
            source_capture: None,
            added_links: BTreeSet::new(),
            tag,
            preview_cards,
        }
    }

    /// Update the draft text while preserving preview card identities.
    pub fn set_text(&mut self, text: impl Into<String>, preview_op: OpId) {
        self.text = text.into();
        self.preview_cards = cards_for_text(&self.text, &self.preview_cards, preview_op);
    }
}

/// Prepare a v1-compatible capture note edit (`Change::NoteCards` with an
/// empty `cards` list) so quoted source text containing `::`, `:::`, or
/// `{{...}}` can never accidentally create Review cards.
pub fn prepare_capture_note_edit(
    history: &History,
    device: u64,
    place: Place,
    text: &str,
    tag: Option<NodeId>,
    source_links: BTreeSet<NodeId>,
) -> Result<(Edit, NodeId), StudyError> {
    let (id, dependencies) = history.next_legacy(device)?;
    let node = NodeId::Note(id);
    let content = Change::CreateWithText {
        place,
        text: text.to_owned(),
        tag,
    };
    let edit = Edit {
        id,
        dependencies,
        change: Change::NoteCards {
            node,
            content: Box::new(content),
            cards: Vec::new(),
            added_links: source_links,
        },
    };
    edit.validate()?;
    Ok((edit, node))
}

/// Prepare a v1-compatible edit to an existing source capture note while
/// keeping its card list explicitly empty so edited quotes containing `::`,
/// `:::`, or `{{...}}` still cannot accidentally create Review cards.
pub fn prepare_edit_capture_note_edit(
    history: &History,
    study: &StudyState,
    device: u64,
    item: NodeId,
    new_text: &str,
    added_links: BTreeSet<NodeId>,
) -> Result<Edit, StudyError> {
    study.ensure_replayed_from(history)?;
    match study.items().status(item) {
        ItemStatus::Live | ItemStatus::Unfiled => {}
        ItemStatus::Deleted => return Err(StudyError::ItemDeleted(item)),
        _ => return Err(StudyError::ItemUnavailable(item)),
    }
    let record = study
        .items()
        .item(item)
        .ok_or(StudyError::ItemUnavailable(item))?;
    let present_tokens: Vec<_> = record.tokens.iter().filter(|t| t.present).collect();
    let (content, extra_dep) = match present_tokens.as_slice() {
        [] => (
            Change::InsertText {
                node: item,
                after: None,
                text: new_text.to_owned(),
            },
            None,
        ),
        [token] => {
            if token.alternatives.len() > 1 {
                return Err(StudyError::TextConflictRequiresResolution(item));
            }
            let tip = token.alternatives.first().and_then(|v| match v.origin {
                OperationId::Legacy(op) => Some(op),
                OperationId::Graph(_) => None,
            });
            (
                Change::EditText {
                    token: token.id,
                    text: new_text.to_owned(),
                },
                tip,
            )
        }
        _ => return Err(StudyError::MultiTokenEditUnsupported(item)),
    };

    let (id, mut dependencies) = history.next_legacy(device)?;
    if let Some(tip) = extra_dep {
        dependencies.insert(tip);
    }
    let edit = Edit {
        id,
        dependencies,
        change: Change::NoteCards {
            node: item,
            content: Box::new(content),
            cards: Vec::new(),
            added_links,
        },
    };
    edit.validate()?;
    Ok(edit)
}

/// Prepare a v1-compatible edit that creates a new card note from a
/// [`CardDraft`], preserving its link to any source capture and persisting
/// card identities in `Change::NoteCards`.
pub fn prepare_create_card_note_edit(
    history: &History,
    device: u64,
    place: Place,
    draft: &CardDraft,
) -> Result<(Edit, NodeId, Vec<Card>), StudyError> {
    if draft.text.trim().is_empty() {
        return Err(StudyError::InvalidDraft(
            "Card text cannot be blank".to_owned(),
        ));
    }
    let (id, dependencies) = history.next_legacy(device)?;
    let node = NodeId::Note(id);
    let cards = cards_for_text(&draft.text, &[], id);
    let mut added_links = draft.added_links.clone();
    if let Some(capture) = draft.source_capture {
        added_links.insert(capture);
    }
    let content = Change::CreateWithText {
        place,
        text: draft.text.clone(),
        tag: draft.tag,
    };
    let change = if !cards.is_empty() || !added_links.is_empty() {
        Change::NoteCards {
            node,
            content: Box::new(content),
            cards: cards.clone(),
            added_links,
        }
    } else {
        content
    };
    let edit = Edit {
        id,
        dependencies,
        change,
    };
    edit.validate()?;
    Ok((edit, node, cards))
}

/// Prepare a v1-compatible edit for an existing note that preserves matching
/// `CardId`s across edits and reorders. Refuses to silently overwrite a note
/// with competing card text; use [`prepare_resolve_card_conflict_edit`] after
/// conflict review.
pub fn prepare_edit_card_note_edit(
    history: &History,
    study: &StudyState,
    device: u64,
    item: NodeId,
    new_text: &str,
    added_links: BTreeSet<NodeId>,
) -> Result<(Edit, Vec<Card>), StudyError> {
    study.ensure_replayed_from(history)?;
    match study.items().status(item) {
        ItemStatus::Live | ItemStatus::Unfiled => {}
        ItemStatus::Deleted => return Err(StudyError::ItemDeleted(item)),
        _ => return Err(StudyError::ItemUnavailable(item)),
    }
    if study.card_conflict(item).is_some() {
        return Err(StudyError::TextConflictRequiresResolution(item));
    }
    let record = study
        .items()
        .item(item)
        .ok_or(StudyError::ItemUnavailable(item))?;
    let present_tokens: Vec<_> = record.tokens.iter().filter(|t| t.present).collect();
    let (content, extra_dep) = match present_tokens.as_slice() {
        [] => (
            Change::InsertText {
                node: item,
                after: None,
                text: new_text.to_owned(),
            },
            None,
        ),
        [token] => {
            if token.alternatives.len() > 1 {
                return Err(StudyError::TextConflictRequiresResolution(item));
            }
            let tip = token.alternatives.first().and_then(|v| match v.origin {
                OperationId::Legacy(op) => Some(op),
                OperationId::Graph(_) => None,
            });
            (
                Change::EditText {
                    token: token.id,
                    text: new_text.to_owned(),
                },
                tip,
            )
        }
        _ => return Err(StudyError::MultiTokenEditUnsupported(item)),
    };

    let (id, mut dependencies) = history.next_legacy(device)?;
    if let Some(tip) = extra_dep {
        dependencies.insert(tip);
    }

    let previous_cards = study.effective_cards(item);
    let was_explicit_empty = study
        .saved_card_versions(item)
        .is_some_and(|versions| versions.last().is_some_and(|(_, cards)| cards.is_empty()));
    let cards = if was_explicit_empty && !looks_like_card(new_text) {
        Vec::new()
    } else {
        cards_for_text(new_text, &previous_cards, id)
    };

    let change = if !previous_cards.is_empty()
        || !cards.is_empty()
        || !added_links.is_empty()
        || looks_like_card(&record.body)
        || looks_like_card(new_text)
        || was_explicit_empty
    {
        Change::NoteCards {
            node: item,
            content: Box::new(content),
            cards: cards.clone(),
            added_links,
        }
    } else {
        content
    };
    let edit = Edit {
        id,
        dependencies,
        change,
    };
    edit.validate()?;
    Ok((edit, cards))
}

/// Resolve competing card text and/or competing `NoteCards` versions on `item`
/// by explicitly observing every competing origin in `dependencies` and
/// preserving matching `CardId`s so existing review events remain attached.
pub fn prepare_resolve_card_conflict_edit(
    history: &History,
    study: &StudyState,
    device: u64,
    item: NodeId,
    resolved_text: &str,
    preferred_cards: Option<&[Card]>,
) -> Result<(Edit, Vec<Card>), StudyError> {
    prepare_card_conflict_edit(
        history,
        study,
        device,
        item,
        resolved_text,
        preferred_cards,
        false,
        None,
    )
}

/// Resolve competing card text or card-set versions only if `item` still has
/// the exact `expected` competing versions the writer was shown.
pub fn prepare_resolve_card_conflict_for_versions(
    history: &History,
    study: &StudyState,
    device: u64,
    item: NodeId,
    resolved_text: &str,
    preferred_cards: Option<&[Card]>,
    expected: &ConflictVersions,
) -> Result<(Edit, Vec<Card>), StudyError> {
    prepare_card_conflict_edit(
        history,
        study,
        device,
        item,
        resolved_text,
        preferred_cards,
        false,
        Some(expected),
    )
}

/// Resolve a card conflict by picking one competing `NoteCards` version
/// unchanged: save `text` with exactly `cards`, which must be one of the
/// item's saved card sets, even an empty one or one the text alone would not
/// produce. Cards that are not one of the saved sets are derived from `text`
/// as [`prepare_resolve_card_conflict_edit`] does.
pub fn prepare_pick_card_set_edit(
    history: &History,
    study: &StudyState,
    device: u64,
    item: NodeId,
    text: &str,
    cards: &[Card],
) -> Result<(Edit, Vec<Card>), StudyError> {
    let saved = study
        .saved_card_versions(item)
        .is_some_and(|versions| versions.iter().any(|(_, set)| set.as_slice() == cards));
    prepare_card_conflict_edit(history, study, device, item, text, Some(cards), saved, None)
}

/// Pick one competing `NoteCards` version unchanged only if `item` still has
/// the exact `expected` competing versions the writer was shown.
pub fn prepare_pick_card_set_for_versions(
    history: &History,
    study: &StudyState,
    device: u64,
    item: NodeId,
    text: &str,
    cards: &[Card],
    expected: &ConflictVersions,
) -> Result<(Edit, Vec<Card>), StudyError> {
    let saved = study
        .saved_card_versions(item)
        .is_some_and(|versions| versions.iter().any(|(_, set)| set.as_slice() == cards));
    prepare_card_conflict_edit(
        history,
        study,
        device,
        item,
        text,
        Some(cards),
        saved,
        Some(expected),
    )
}

#[allow(clippy::too_many_arguments)]
fn prepare_card_conflict_edit(
    history: &History,
    study: &StudyState,
    device: u64,
    item: NodeId,
    resolved_text: &str,
    preferred_cards: Option<&[Card]>,
    keep_preferred: bool,
    expected: Option<&ConflictVersions>,
) -> Result<(Edit, Vec<Card>), StudyError> {
    study.ensure_replayed_from(history)?;
    match study.items().status(item) {
        ItemStatus::Live | ItemStatus::Unfiled => {}
        ItemStatus::Deleted => return Err(StudyError::ItemDeleted(item)),
        _ => return Err(StudyError::ItemUnavailable(item)),
    }
    if let Some(expected) = expected {
        match study.card_conflict(item) {
            Some(current) if current.versions() == *expected => {}
            _ => return Err(StudyError::ConflictVersionsChanged(item)),
        }
    }
    let record = study
        .items()
        .item(item)
        .ok_or(StudyError::ItemUnavailable(item))?;
    let present_tokens: Vec<_> = record.tokens.iter().filter(|t| t.present).collect();
    let (id, mut dependencies) = history.next_legacy(device)?;

    let content = match present_tokens.as_slice() {
        [] => Change::InsertText {
            node: item,
            after: None,
            text: resolved_text.to_owned(),
        },
        [token] => {
            for version in &token.alternatives {
                if let OperationId::Legacy(op) = version.origin {
                    dependencies.insert(op);
                }
            }
            Change::EditText {
                token: token.id,
                text: resolved_text.to_owned(),
            }
        }
        _ => return Err(StudyError::MultiTokenEditUnsupported(item)),
    };

    // Observe every competing NoteCards version and collect candidate CardIds
    // so surviving cards retain their original identity and grade history.
    let mut base_cards: Vec<Card> = Vec::new();
    let mut seen_ids = BTreeSet::new();
    if let Some(preferred) = preferred_cards {
        for card in preferred {
            if seen_ids.insert(card.id) {
                base_cards.push(card.clone());
            }
        }
    }
    if let Some(versions) = study.saved_card_versions(item) {
        for (op_id, cards) in versions {
            dependencies.insert(*op_id);
            for card in cards {
                if seen_ids.insert(card.id) {
                    base_cards.push(card.clone());
                }
            }
        }
    } else {
        // A legacy note with no saved card set derives its cards from its
        // text under the item's initial identity, and its grades are keyed
        // that way. Seed matching with those derived cards, the alternative
        // that matches the resolved text first, so the surviving card keeps
        // its identity and review history.
        let mut texts: Vec<&str> = Vec::new();
        for token in &present_tokens {
            for version in &token.alternatives {
                texts.push(version.value.as_str());
            }
        }
        texts.sort_by_key(|text| *text != resolved_text);
        let derived = texts
            .into_iter()
            .flat_map(|text| cards_for_text(text, &[], initial_identity(item)))
            .chain(study.effective_cards(item));
        for card in derived {
            if seen_ids.insert(card.id) {
                base_cards.push(card);
            }
        }
    }

    // Preserve source-capture suppression when every competing saved NoteCards
    // version explicitly opted out with an empty card list.
    let all_saved_empty = study.saved_card_versions(item).is_some_and(|versions| {
        !versions.is_empty() && versions.iter().all(|(_, set)| set.is_empty())
    });
    let cards = match preferred_cards {
        Some(kept) if keep_preferred => kept.to_vec(),
        _ if all_saved_empty => Vec::new(),
        _ => cards_for_text(resolved_text, &base_cards, id),
    };
    let edit = Edit {
        id,
        dependencies,
        change: Change::NoteCards {
            node: item,
            content: Box::new(content),
            cards: cards.clone(),
            added_links: BTreeSet::new(),
        },
    };
    edit.validate()?;
    Ok((edit, cards))
}

/// Prepare a v1-compatible `Change::ReviewCard` edit for `card`.
///
/// Validates that the card's item is visible, not conflicted, and has an
/// answer (inline or from live children), and preserves backward-clock
/// clamping per device via `Review::capture`.
pub fn prepare_grade_edit(
    history: &History,
    study: &StudyState,
    device: u64,
    card: CardKey,
    grade: u8,
    observed_at: DateTime<FixedOffset>,
) -> Result<Edit, StudyError> {
    study.ensure_replayed_from(history)?;
    let status = study.items().status(card.node);
    match status {
        ItemStatus::Deleted => return Err(StudyError::ItemDeleted(card.node)),
        ItemStatus::Pending | ItemStatus::Missing => {
            return Err(StudyError::ItemUnavailable(card.node));
        }
        ItemStatus::Live | ItemStatus::Unfiled => {}
    }
    let Some(study_card) = study.card(card) else {
        if study.card_conflict(card.node).is_some() {
            return Err(StudyError::CardConflicted(card));
        }
        return Err(StudyError::CardNotFound(card));
    };
    match study_card.state {
        StudyCardState::Ready => {}
        StudyCardState::Conflicted => return Err(StudyError::CardConflicted(card)),
        StudyCardState::AwaitingChildren => return Err(StudyError::MissingChildAnswer(card)),
        StudyCardState::HiddenDeleted => return Err(StudyError::ItemDeleted(card.node)),
        StudyCardState::Unavailable(_) => return Err(StudyError::ItemUnavailable(card.node)),
    }

    let previous_on_device = study.last_on_device(card, device);
    let review = Review::capture(card, grade, observed_at, previous_on_device)?;
    let (id, dependencies) = history.next_legacy(device)?;
    let edit = Edit {
        id,
        dependencies,
        change: Change::ReviewCard { review },
    };
    edit.validate()?;
    Ok(edit)
}
