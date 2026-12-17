//! Session 6 implements these revision-pinned reads and atomic deltas in
//! SQLite. Session 7 owns rebuild and activation. Keep SQL behind this trait.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::graph::edges::{Direction, EdgeId, EdgeRecord};
use crate::graph::fields::{
    Diagnostic, EntryId, FieldBinding, FieldDefinition, FieldEntry, Validation,
};
use crate::graph::items::{Item, ItemStatus, Parent, Placement, PlacementId};
use crate::graph::query::{CancelHandle, Cell, Limit, Limits, SavedDefinition};
use crate::graph::taxonomy::{
    Assignment, RelationId, TagDefinition, TagId, TypeDefinition, TypeId,
};
use crate::graph::{LibraryId, NotBuiltYet, OperationId};
use crate::library::{Edition, EditionKey};
use crate::model::{FieldId, NodeId, OpId};
use crate::review::{Card, CardKey, Review};

mod codec;
pub mod rebuild;
mod reference;
#[cfg(test)]
pub(crate) use reference::{edge_visits, placement_visits, reset_scan_counters};
#[cfg(feature = "runtime")]
pub mod sqlite;

pub use reference::{ReferenceProjection, ReferenceRead};
#[cfg(feature = "runtime")]
pub use sqlite::{SqliteProjection, SqliteRead};

/// Schema version for the Brain graph projection index.
pub const GRAPH_PROJECTION_SCHEMA: u32 = 1;

/// Subdirectory inside the Brain cache directory reserved for the versioned
/// graph projection, kept distinct from legacy `live.sqlite` so Go back can
/// rebuild its own view independently.
pub const GRAPH_CACHE_SUBDIR: &str = "graph-v1";

/// Database filename inside [`GRAPH_CACHE_SUBDIR`].
pub const GRAPH_CACHE_DB: &str = "projection.sqlite";

/// Returns the distinct versioned cache path for the Brain graph SQLite index
/// under a Brain cache root, separate from legacy `live.sqlite`.
pub fn graph_cache_path(cache_root: &Path) -> PathBuf {
    cache_root.join(GRAPH_CACHE_SUBDIR).join(GRAPH_CACHE_DB)
}

/// The complete logical frontier identifies authority; the schema identifies
/// the meaning of the index rows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Revision {
    pub library: LibraryId,
    pub frontier: BTreeSet<OperationId>,
    pub schema: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndexStatus {
    Current,
    Updating,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadStamp {
    pub revision: Revision,
    pub status: IndexStatus,
}

/// Continuations bind both the revision and their exact read (scope, filters
/// and sort). The implementation owns the opaque position.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cursor {
    pub revision: Revision,
    pub scope: ReadScope,
    pub position: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReadScope {
    Children(Parent),
    Connections(NodeId, Direction),
    Query(SavedDefinition),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page<T> {
    pub rows: Vec<T>,
    pub next: Option<Cursor>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ItemRead {
    pub status: ItemStatus,
    pub item: Option<Item>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldRead {
    pub definition: FieldDefinition,
    pub bindings: Vec<FieldBinding>,
    pub entries: Vec<FieldEntry>,
    pub validation: Validation,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SchemaPreview {
    pub affected: usize,
    pub examples: Vec<Diagnostic>,
    pub dependent_queries: Vec<NodeId>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueryPage {
    pub page: Page<Vec<Cell>>,
    pub truncated: bool,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ProjectionError {
    #[error(transparent)]
    NotBuiltYet(#[from] NotBuiltYet),
    #[error("The Brain index revision has changed")]
    StaleRevision,
    #[error("The continuation belongs to another read")]
    WrongCursor,
    #[error("The Brain index delta is invalid")]
    InvalidDelta,
    #[error("The Brain request was cancelled")]
    Cancelled,
    #[error("Query limit reached: {0:?}")]
    LimitReached(Limit),
    #[error("Brain index error: {0}")]
    Index(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Delta {
    pub from: Revision,
    pub to: Revision,
    pub changes: Vec<FactChange>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FactChange {
    Item(NodeId, Option<ItemRead>),
    Placement(PlacementId, Option<Placement>),
    Edge(EdgeId, Option<EdgeRecord>),
    Type(TypeId, Option<TypeDefinition>),
    Tag(TagId, Option<TagDefinition>),
    Assignment(RelationId, Option<Assignment>),
    Field(FieldId, Option<FieldDefinition>),
    Binding(TypeId, FieldId, Option<FieldBinding>),
    Entry(EntryId, Option<FieldEntry>),
    FieldValidation(NodeId, FieldId, Option<Validation>),
    Edition(EditionKey, Option<Edition>),
    Card(CardKey, Option<Card>),
    Review(OpId, Box<Review>),
    SavedQuery(NodeId, Option<SavedDefinition>),
}

pub trait ReadRevision {
    fn stamp(&self) -> &ReadStamp;
    fn item(&self, id: NodeId) -> Result<ItemRead, ProjectionError>;
    fn children(
        &self,
        parent: Parent,
        cursor: Option<&Cursor>,
        count: usize,
    ) -> Result<Page<Placement>, ProjectionError>;
    fn connections(
        &self,
        item: NodeId,
        direction: Direction,
        cursor: Option<&Cursor>,
        count: usize,
    ) -> Result<Page<EdgeRecord>, ProjectionError>;
    fn effective_types(&self, _item: NodeId) -> Result<Vec<TypeId>, ProjectionError> {
        Err(NotBuiltYet.into())
    }
    fn fields(&self, _item: NodeId) -> Result<Vec<FieldRead>, ProjectionError> {
        Err(NotBuiltYet.into())
    }
    fn edition(&self, _key: EditionKey) -> Result<Option<Edition>, ProjectionError> {
        Err(NotBuiltYet.into())
    }
    fn due_cards(
        &self,
        _now: i64,
        _items: Option<&BTreeSet<NodeId>>,
    ) -> Result<Vec<CardKey>, ProjectionError> {
        Err(NotBuiltYet.into())
    }
    fn run_query(
        &self,
        _query: &SavedDefinition,
        _cursor: Option<&Cursor>,
        _limits: Limits,
        cancel: &CancelHandle,
    ) -> Result<QueryPage, ProjectionError> {
        check_cancelled(cancel)?;
        Err(NotBuiltYet.into())
    }
    fn unfiled_roots(&self) -> Result<Vec<NodeId>, ProjectionError> {
        Ok(Vec::new())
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

pub(crate) fn check_cancelled(cancel: &CancelHandle) -> Result<(), ProjectionError> {
    if cancel.is_cancelled() {
        return Err(ProjectionError::Cancelled);
    }
    Ok(())
}

pub trait Projection {
    type Read: ReadRevision;

    fn open_read(&self) -> Result<Self::Read, ProjectionError>;

    /// Publish all fact changes and the new revision together. A failure
    /// leaves the previous revision available, including to new readers.
    fn apply_delta(&mut self, delta: &Delta) -> Result<(), ProjectionError>;

    /// Session 7 stages facts from one frozen revision and activates a
    /// replacement only after the complete stream has been checked.
    fn rebuild(
        &mut self,
        _revision: &Revision,
        _facts: &mut dyn Iterator<Item = Result<FactChange, ProjectionError>>,
        cancel: &CancelHandle,
    ) -> Result<(), ProjectionError> {
        check_cancelled(cancel)?;
        Err(NotBuiltYet.into())
    }
}
