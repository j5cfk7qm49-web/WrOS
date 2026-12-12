//! Session 3 owns relationship replay and recovery. Keep legacy plain-pair
//! identities, independent named edges, and directed endpoints stable.

use serde::{Deserialize, Serialize};

use crate::graph::{Creation, Lifecycle, NotBuiltYet, OperationId, Version};
use crate::model::NodeId;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EdgeId {
    Legacy { from: NodeId, to: NodeId },
    Created(Creation),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum EdgeKind {
    Plain,
    Named(Creation),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Direction {
    Incoming,
    Outgoing,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NamedKind {
    pub id: Creation,
    pub labels: Vec<Version<String>>,
    pub lifecycle: Lifecycle,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Edge {
    pub id: EdgeId,
    pub from: NodeId,
    pub to: NodeId,
    pub kind: EdgeKind,
    pub details: Option<String>,
    pub lifecycle: Lifecycle,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EdgeRecord {
    pub edge: Edge,
    pub alternatives: EdgeAlternatives,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EdgeAlternatives {
    pub from: Vec<Version<NodeId>>,
    pub to: Vec<Version<NodeId>>,
    pub kind: Vec<Version<EdgeKind>>,
    pub details: Vec<Version<Option<String>>>,
    pub presence: Vec<Version<bool>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum UnavailableEndpoint {
    Deleted,
    Pending,
    Missing,
}

pub trait EdgeReplay {
    type Command;
    type Error: From<NotBuiltYet>;

    fn apply_edge(
        &mut self,
        _operation: OperationId,
        _command: &Self::Command,
    ) -> Result<(), Self::Error> {
        Err(NotBuiltYet.into())
    }
}
