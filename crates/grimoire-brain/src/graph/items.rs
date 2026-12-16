//! Session 2 owns commands and deterministic placement replay. Keep NodeId,
//! placement identity, and the distinction between an item and its locations.

mod commands;
mod order;
mod replay;

use serde::{Deserialize, Serialize};

use crate::graph::{Creation, Lifecycle, NotBuiltYet, OperationId, Version};
use crate::model::{NodeId, OpId};

pub use commands::{
    PreparedCommand, create_item_command, delete_item_command, move_placement_command,
    place_existing_command, remove_placement_command, restore_item_command,
    restore_placement_command, undo_command,
};
pub use order::{PositionPlan, plan_position};
#[allow(unused_imports)]
pub(crate) use replay::ItemReplayStepper;
pub use replay::{
    ItemConflict, ItemGraph, ItemsError, PlacementConflict, PlacementConflictReason, RouteRefresh,
    SharedParentPreview,
};

pub const PAYLOAD_VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlacementId {
    Legacy(NodeId),
    Created(Creation),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Parent {
    Root,
    Item(NodeId),
}

/// Compare lexicographically, then break ties with the placement ID.
/// Use nonempty keys with a nonzero last component, so later inserts can
/// extend a prefix while leaving space before and after existing keys.
/// The v1 lift uses the one-based sibling rank.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct OrderKey(pub Vec<u64>);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Position {
    pub parent: Parent,
    pub after: Option<PlacementId>,
    pub order: OrderKey,
}

pub type Route = Vec<PlacementId>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Placement {
    pub id: PlacementId,
    pub child: NodeId,
    pub position: Position,
    pub lifecycle: Lifecycle,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextToken {
    pub id: OpId,
    pub present: bool,
    pub alternatives: Vec<Version<String>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    pub id: NodeId,
    pub lifecycle: Lifecycle,
    pub body: String,
    pub tokens: Vec<TextToken>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ItemStatus {
    Live,
    Unfiled,
    Deleted,
    Pending,
    Missing,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlacementCommand {
    Place(Placement),
    Move {
        id: PlacementId,
        position: Position,
    },
    Remove(PlacementId),
    DeleteItem(NodeId),
    RestorePlacement {
        id: PlacementId,
        removal: OperationId,
    },
    RestoreItem {
        id: NodeId,
        deletion: OperationId,
    },
    Undo(OperationId),
}

pub trait PlacementReplay {
    type Error: From<NotBuiltYet>;

    fn apply_placement(
        &mut self,
        _operation: OperationId,
        _command: &PlacementCommand,
    ) -> Result<(), Self::Error> {
        Err(NotBuiltYet.into())
    }
}
