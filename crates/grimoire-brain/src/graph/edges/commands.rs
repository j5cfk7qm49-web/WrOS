//! Versioned edge commands, payload encoding, promotion identity reservation,
//! and domain error types for Session 3.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::graph::edges::{EdgeId, EdgeKind};
use crate::graph::publication::{Domain, GraphError, Subchange};
use crate::graph::{Creation, NotBuiltYet, OperationId};
use crate::model::NodeId;

pub const EDGE_PAYLOAD_VERSION: u32 = 1;

/// Reserved item identity derived from a stable `EdgeId` for future promotion
/// without rewriting existing references to the edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct PromotedEdgeId(pub EdgeId);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub enum EdgeCommand {
    /// Define a new named relationship kind with a stable `Creation` ID.
    CreateKind { id: Creation, label: String },
    /// Update a named kind's label. When `resolves` is non-empty, only those
    /// observed label origins are superseded so unseen concurrent renames stay open.
    RenameKind {
        id: Creation,
        label: String,
        #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
        resolves: BTreeSet<OperationId>,
    },
    /// Retire a named kind while keeping existing edges that reference it readable.
    RetireKind {
        id: Creation,
        #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
        observed: BTreeSet<OperationId>,
    },
    /// Restore a retired named kind.
    RestoreKind {
        id: Creation,
        #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
        observed: BTreeSet<OperationId>,
    },
    /// Create a plain or named edge. Multiple parallel edges may connect the
    /// same `(from, to)` pair, even with the same named kind.
    CreateEdge {
        id: EdgeId,
        from: NodeId,
        to: NodeId,
        kind: EdgeKind,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        details: Option<String>,
    },
    /// Retarget an edge's source endpoint (only for `EdgeId::Created`).
    SetFrom {
        id: EdgeId,
        from: NodeId,
        #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
        resolves: BTreeSet<OperationId>,
    },
    /// Retarget an edge's destination endpoint (only for `EdgeId::Created`).
    SetTo {
        id: EdgeId,
        to: NodeId,
        #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
        resolves: BTreeSet<OperationId>,
    },
    /// Change an edge's relationship kind (only for `EdgeId::Created`).
    SetKind {
        id: EdgeId,
        kind: EdgeKind,
        #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
        resolves: BTreeSet<OperationId>,
    },
    /// Set or clear an edge's optional explanation/details.
    SetDetails {
        id: EdgeId,
        details: Option<String>,
        #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
        resolves: BTreeSet<OperationId>,
    },
    /// Independently delete one edge by ID without affecting parallel edges or items.
    DeleteEdge {
        id: EdgeId,
        #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
        observed: BTreeSet<OperationId>,
    },
    /// Restore a deleted edge by ID.
    RestoreEdge {
        id: EdgeId,
        #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
        observed: BTreeSet<OperationId>,
    },
    /// Targeted undo of a prior operation. When `edge` is `Some`, only effects
    /// on that single `EdgeId` are inverted.
    Undo {
        target: OperationId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        edge: Option<EdgeId>,
    },
}

impl EdgeCommand {
    pub fn to_subchange(&self) -> Result<Subchange, GraphError> {
        Subchange::encode(Domain::Edges, EDGE_PAYLOAD_VERSION, self)
    }

    pub fn from_subchange(subchange: &Subchange) -> Result<Self, GraphError> {
        subchange.decode(Domain::Edges, EDGE_PAYLOAD_VERSION)
    }
}

#[derive(Debug, Error)]
pub enum EdgeError {
    #[error(transparent)]
    NotBuiltYet(#[from] NotBuiltYet),
    #[error(transparent)]
    Graph(#[from] GraphError),
    #[error("Brain edge creation ID {0:?} does not match operation {1:?}")]
    InvalidCreationId(Creation, OperationId),
    #[error("Brain legacy edge {0:?} must be plain and match its original endpoints")]
    InvalidLegacyEdge(EdgeId),
    #[error("Brain legacy edge {0:?} cannot change its endpoints or kind")]
    ImmutableLegacyProperty(EdgeId),
    #[error("Brain edge {0:?} already exists")]
    DuplicateEdge(EdgeId),
    #[error("Brain edge kind {0:?} already exists")]
    DuplicateKind(Creation),
    #[error("Brain edge {0:?} does not exist")]
    UnknownEdge(EdgeId),
    #[error("Brain edge kind {0:?} does not exist")]
    UnknownKind(Creation),
    #[error("Brain edge kind label cannot be empty")]
    EmptyKindLabel,
    #[error("Brain edge operation {0:?} has an invalid dependency")]
    InvalidDependency(OperationId),
    #[error("Brain edge operation {0:?} already exists with different payload")]
    ReusedOperation(OperationId),
    #[error("Brain edge undo {0:?} did not observe target {1:?}")]
    UnobservedUndo(OperationId, OperationId),
}
