use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::graph::publication::{Domain, GraphError, Subchange};
use crate::graph::taxonomy::cycle::CycleGraphKind;
use crate::graph::taxonomy::{Relation, RelationId, TagId, TypeId};
use crate::graph::{NotBuiltYet, OperationId};

/// Current payload version for [`Domain::Taxonomy`] graph subchanges.
pub const TAXONOMY_PAYLOAD_VERSION: u32 = 1;

/// Graph subchange commands owned by Session 4 (types, tags, memberships,
/// type extension, and tag parentage).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaxonomyCommand {
    /// Define or restore an explicit type (`TypeId::Item`) or legacy companion
    /// type (`TypeId::LegacyCompanion`).
    DefineType {
        id: TypeId,
        /// Prior definition lifecycle operations observed by the writer.
        #[serde(default)]
        observed: BTreeSet<OperationId>,
    },
    /// Retire a type definition while retaining all existing assignments and
    /// references.
    RetireType {
        id: TypeId,
        /// Prior definition lifecycle operations observed by the writer.
        #[serde(default)]
        observed: BTreeSet<OperationId>,
    },
    /// Define or restore a tag.
    DefineTag {
        id: TagId,
        /// Prior definition lifecycle operations observed by the writer.
        #[serde(default)]
        observed: BTreeSet<OperationId>,
    },
    /// Retire a tag definition while retaining all existing assignments and
    /// references.
    RetireTag {
        id: TagId,
        /// Prior definition lifecycle operations observed by the writer.
        #[serde(default)]
        observed: BTreeSet<OperationId>,
    },
    /// Add a direct type membership, type extension, tag membership, or tag
    /// parentage assignment.
    AddAssignment {
        id: RelationId,
        relation: Relation,
        /// Prior removal or presence operations observed by the writer.
        #[serde(default)]
        observed: BTreeSet<OperationId>,
    },
    /// Remove an assignment by naming the observed addition operations.
    /// Concurrent additions not listed in `observed` remain visible.
    RemoveAssignment {
        id: RelationId,
        relation: Relation,
        /// Addition (and optionally prior presence) operations observed when
        /// removing this assignment.
        observed: BTreeSet<OperationId>,
    },
}

impl TaxonomyCommand {
    pub fn to_subchange(&self) -> Result<Subchange, GraphError> {
        Subchange::encode(Domain::Taxonomy, TAXONOMY_PAYLOAD_VERSION, self)
    }

    pub fn from_subchange(subchange: &Subchange) -> Result<Self, GraphError> {
        subchange.decode(Domain::Taxonomy, TAXONOMY_PAYLOAD_VERSION)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MismatchedRelation {
    pub id: RelationId,
    pub existing: Relation,
    pub incoming: Relation,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum TaxonomyError {
    #[error(transparent)]
    NotBuiltYet(#[from] NotBuiltYet),
    #[error(
        "Taxonomy relation ID {:?} already belongs to {:?}, not {:?}",
        .0.id,
        .0.existing,
        .0.incoming
    )]
    MismatchedRelation(Box<MismatchedRelation>),
    #[error("Cannot add {graph:?} self-cycle on {node}")]
    SelfCycle { graph: CycleGraphKind, node: String },
    #[error("Cannot add {graph:?} edge {child} -> {parent}: it would form a cycle")]
    WouldCreateCycle {
        graph: CycleGraphKind,
        child: String,
        parent: String,
    },
    #[error("Brain graph error: {0}")]
    Graph(String),
}

impl From<GraphError> for TaxonomyError {
    fn from(error: GraphError) -> Self {
        Self::Graph(error.to_string())
    }
}
