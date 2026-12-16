//! Session 14: Study adapter and card capture for Brain graph items.
//!
//! Review cards (`CardKey { node, id }`) belong to stable item identities, never
//! to placements or query rows. A block placed in multiple outlines produces
//! the same cards once, child-supplied answers follow the item's live child
//! outline order (first placement per distinct child), competing card text
//! requires conflict review before grading while preserving review events, and
//! deleted items hide their cards while retaining history for restore.

mod capture;
mod replay;
mod session;

use std::collections::{BTreeMap, BTreeSet};

use thiserror::Error;

use crate::graph::items::{ItemStatus, ItemsError};
use crate::graph::projection::{ProjectionError, Revision};
use crate::graph::publication::GraphError;
use crate::graph::query::{Cell, ColumnKind};
use crate::graph::{OperationId, Version};
use crate::model::{ModelError, NodeId, OpId};
use crate::review::{Card, CardKey, Review, ReviewError, Schedule};

pub use capture::{
    CardDraft, prepare_capture_note_edit, prepare_create_card_note_edit,
    prepare_edit_capture_note_edit, prepare_edit_card_note_edit, prepare_grade_edit,
    prepare_pick_card_set_edit, prepare_pick_card_set_for_versions,
    prepare_resolve_card_conflict_edit, prepare_resolve_card_conflict_for_versions,
};
pub use replay::{StudyState, initial_identity};
pub use session::{
    StudyFilter, StudySession, extract_filter_items, resolve_child_answer_from_read,
};

/// Maximum number of non-empty live child items included in a child-supplied
/// card answer, matching the legacy Review projection limit.
pub const MAX_CHILD_ANSWER_ITEMS: usize = 120;

#[derive(Debug, Error)]
pub enum StudyError {
    #[error(transparent)]
    Items(#[from] ItemsError),
    #[error(transparent)]
    Graph(#[from] GraphError),
    #[error("Brain legacy model error: {0:?}")]
    Model(ModelError),
    #[error(transparent)]
    Review(#[from] ReviewError),
    #[error(transparent)]
    Projection(#[from] ProjectionError),
    #[error("A cancelled query cannot start a Study session")]
    QueryCancelled,
    #[error("An incomplete or truncated query cannot start a Study session")]
    QueryIncomplete,
    #[error("Study requires a query result with an item ID column")]
    MissingItemColumn,
    #[error("Query column {0} is not an item ID column")]
    InvalidItemColumn(usize),
    #[error("Query results belong to a different Brain revision")]
    StaleRevision,
    #[error("Card {0:?} was not found")]
    CardNotFound(CardKey),
    #[error("Item {0:?} is deleted; restore it before grading its cards")]
    ItemDeleted(NodeId),
    #[error("Item {0:?} is not available for Study")]
    ItemUnavailable(NodeId),
    #[error("Card {0:?} has competing versions that must be resolved before grading")]
    CardConflicted(CardKey),
    #[error("Card {0:?} has no answer from live children")]
    MissingChildAnswer(CardKey),
    #[error("Item {0:?} has competing card text; resolve the conflict explicitly")]
    TextConflictRequiresResolution(NodeId),
    #[error("Item {0:?} has multiple text tokens and needs token-level editing")]
    MultiTokenEditUnsupported(NodeId),
    #[error("Invalid card draft: {0}")]
    InvalidDraft(String),
    #[error("Study state was replayed from a different Brain revision; replay it again")]
    StudyStateStale,
    #[error("Newer versions arrived for item {0:?}; review the updated conflict before saving")]
    ConflictVersionsChanged(NodeId),
}

impl From<ModelError> for StudyError {
    fn from(err: ModelError) -> Self {
        Self::Model(err)
    }
}

/// Reviewability state of a card bound to a graph item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StudyCardState {
    /// Live or unfiled item, no competing card text, and an answer is present.
    Ready,
    /// Live or unfiled item with a child-supplied answer that currently has no
    /// non-empty live children.
    AwaitingChildren,
    /// Live or unfiled item has competing text tokens or competing card sets;
    /// offer conflict review before grading.
    Conflicted,
    /// Item is deleted; hidden from sessions while retaining review events.
    HiddenDeleted,
    /// Item is pending or missing.
    Unavailable(ItemStatus),
}

/// Competing card text or card-set versions on a live/unfiled item, together
/// with all preserved review events attached to that item's cards.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardConflict {
    pub item: NodeId,
    /// Competing text alternatives for each live token that has >1 version.
    pub text_alternatives: Vec<Vec<Version<String>>>,
    /// Causally maximal `NoteCards` versions when >1 compete (or the current
    /// card set alongside a text conflict).
    pub card_set_alternatives: Vec<Version<Vec<Card>>>,
    /// The note text each card set in `card_set_alternatives` was saved with,
    /// keyed by its origin, where its edit carried one. Picking a card set
    /// restores this text so the saved cards match it.
    pub card_set_texts: BTreeMap<OperationId, String>,
    /// The item's current text. When `text_alternatives` is empty the text is
    /// settled, and every card set in `card_set_alternatives` belongs to it.
    pub body: String,
    /// All historical review events retained for cards belonging to `item`.
    pub attached_events: Vec<(OpId, Review)>,
    /// True when the item has more than one live text token, so single-text
    /// conflict resolution in Study cannot save a resolution for it.
    pub multi_token: bool,
}

/// Snapshot of the competing versions shown to the writer for a card conflict.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConflictVersions {
    pub text_alternatives: Vec<Vec<Version<String>>>,
    pub card_set_alternatives: Vec<Version<Vec<Card>>>,
    pub body: String,
}

impl CardConflict {
    /// Return the exact competing versions currently shown for this conflict.
    pub fn versions(&self) -> ConflictVersions {
        ConflictVersions {
            text_alternatives: self.text_alternatives.clone(),
            card_set_alternatives: self.card_set_alternatives.clone(),
            body: self.body.clone(),
        }
    }
}

/// Full view of a card owned by a graph item.
#[derive(Clone, Debug, PartialEq)]
pub struct StudyCard {
    pub key: CardKey,
    pub card: Card,
    pub prompt: String,
    pub answer: String,
    pub from_children: bool,
    pub state: StudyCardState,
    pub schedule: Option<Schedule>,
    pub review_count: u32,
}

/// A reviewable, due card ready for presentation in a Study session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DueCard {
    pub key: CardKey,
    pub prompt: String,
    pub answer: String,
    pub from_children: bool,
    pub due_at: Option<i64>,
    pub reviews: u32,
}

/// Deterministic, deduplicated due set for a single revision.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DueSummary {
    pub count: usize,
    pub cards: Vec<DueCard>,
}

impl DueSummary {
    pub fn next(&self) -> Option<&DueCard> {
        self.cards.first()
    }
}

/// Result of a completed (or cancelled/incomplete) query evaluation supplied
/// to Study for filtering a session at a pinned revision.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueryFilterResult {
    pub revision: Revision,
    pub columns: Vec<ColumnKind>,
    pub rows: Vec<Vec<Cell>>,
    pub complete: bool,
    pub cancelled: bool,
    pub truncated: bool,
}

pub(crate) fn is_visible_for_study(status: ItemStatus) -> bool {
    matches!(status, ItemStatus::Live | ItemStatus::Unfiled)
}

pub(crate) fn format_child_answer(bodies: impl IntoIterator<Item = String>) -> String {
    let mut answer = String::new();
    for body in bodies.into_iter().take(MAX_CHILD_ANSWER_ITEMS) {
        if !answer.is_empty() {
            answer.push('\n');
        }
        answer.push_str("• ");
        answer.push_str(&body);
    }
    answer
}

pub(crate) fn dedup_item_set(items: impl IntoIterator<Item = NodeId>) -> BTreeSet<NodeId> {
    items.into_iter().collect()
}
