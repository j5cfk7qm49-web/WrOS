//! Session 4 owns hierarchy and membership replay. Type extension and tag
//! parentage are separate graphs. Keep v1 tags and their companion types distinct.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::graph::{Creation, Lifecycle, NotBuiltYet, OperationId, Version};
use crate::model::NodeId;

mod commands;
mod cycle;
mod replay;

pub use commands::{MismatchedRelation, TAXONOMY_PAYLOAD_VERSION, TaxonomyCommand, TaxonomyError};
pub use cycle::{CycleConflict, CycleConflictReason, CycleGraphKind};
pub use replay::{DefinitionRecord, TaxonomyState};
// Wired into BoundedRebuilder in step 4 of the round-124 plan.
#[allow(unused_imports)]
pub(crate) use replay::TaxonomyReplayStepper;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TypeId {
    Item(NodeId),
    LegacyCompanion(NodeId),
}

impl TypeId {
    pub fn is_legacy_companion(self) -> bool {
        matches!(self, Self::LegacyCompanion(_))
    }

    pub fn legacy_tag(self) -> Option<TagId> {
        match self {
            Self::LegacyCompanion(tag) => Some(tag),
            Self::Item(_) => None,
        }
    }

    pub fn item_id(self) -> NodeId {
        match self {
            Self::Item(id) | Self::LegacyCompanion(id) => id,
        }
    }
}

pub type TagId = NodeId;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TypeDefinition {
    pub id: TypeId,
    pub lifecycle: Lifecycle,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TagDefinition {
    pub id: TagId,
    pub lifecycle: Lifecycle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Relation {
    TypeMembership { item: NodeId, member_of: TypeId },
    TypeExtension { child: TypeId, parent: TypeId },
    TagMembership { item: NodeId, tag: TagId },
    TagParentage { child: TagId, parent: TagId },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum RelationId {
    Created(Creation),
    Legacy(Relation),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Assignment {
    pub id: RelationId,
    pub relation: Relation,
    pub observed_additions: BTreeSet<OperationId>,
    pub presence: Vec<Version<bool>>,
    pub lifecycle: Lifecycle,
}

pub trait TaxonomyReplay {
    type Command;
    type Error: From<NotBuiltYet>;

    fn apply_taxonomy(
        &mut self,
        _operation: OperationId,
        _command: &Self::Command,
    ) -> Result<(), Self::Error> {
        Err(NotBuiltYet.into())
    }
}
