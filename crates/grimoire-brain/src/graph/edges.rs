//! Session 3 owns relationship replay and recovery. Keep legacy plain-pair
//! identities, independent named edges, and directed endpoints stable.

use serde::{Deserialize, Serialize};

use crate::graph::{Creation, Lifecycle, NotBuiltYet, OperationId, Version};
use crate::model::NodeId;

mod commands;
mod read;
mod replay;

pub use commands::{EDGE_PAYLOAD_VERSION, EdgeCommand, EdgeError, PromotedEdgeId};
pub use read::{
    DirectedEdge, EndpointDirectory, EndpointInfo, EndpointState, RecoveryPath, ResolvedEndpoint,
};
pub use replay::{EdgeGraph, EdgeState};
// Wired into BoundedRebuilder in step 4 of the round-124 plan.
pub(crate) use replay::EdgeReplayStepper;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EdgeId {
    Legacy { from: NodeId, to: NodeId },
    Created(Creation),
}

impl EdgeId {
    /// Reserve a deterministic item identity derived from this edge's ID for
    /// future promotion without rewriting references to the original edge.
    pub const fn reserved_item_id(self) -> PromotedEdgeId {
        PromotedEdgeId(self)
    }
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

impl NamedKind {
    /// Return the deterministic provisional display label (highest operation ID).
    pub fn label(&self) -> Option<&str> {
        self.labels
            .iter()
            .max_by_key(|version| version.origin)
            .map(|version| version.value.as_str())
    }

    pub fn has_label_conflict(&self) -> bool {
        self.labels.len() > 1
    }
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

impl EdgeRecord {
    pub fn is_live(&self) -> bool {
        self.edge.lifecycle == Lifecycle::Live
    }

    pub fn has_from_conflict(&self) -> bool {
        self.alternatives.from.len() > 1
    }

    pub fn has_to_conflict(&self) -> bool {
        self.alternatives.to.len() > 1
    }

    pub fn has_kind_conflict(&self) -> bool {
        self.alternatives.kind.len() > 1
    }

    pub fn has_details_conflict(&self) -> bool {
        self.alternatives.details.len() > 1
    }

    pub fn has_presence_conflict(&self) -> bool {
        self.alternatives.presence.len() > 1
    }

    pub fn has_conflicts(&self) -> bool {
        self.has_from_conflict()
            || self.has_to_conflict()
            || self.has_kind_conflict()
            || self.has_details_conflict()
            || self.has_presence_conflict()
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::GraphOpId;

    #[test]
    fn rc36_cr250_001() {
        let id = Creation {
            operation: GraphOpId {
                clock: 1,
                device: 1,
            },
            slot: 0,
        };
        let high = OperationId::Graph(GraphOpId {
            clock: 8,
            device: 1,
        });
        let low = OperationId::Graph(GraphOpId {
            clock: 7,
            device: 1,
        });
        let kind = NamedKind {
            id,
            labels: vec![
                Version {
                    origin: high,
                    value: "newer".into(),
                },
                Version {
                    origin: low,
                    value: "older".into(),
                },
            ],
            lifecycle: Lifecycle::Live,
        };
        assert_eq!(kind.label(), Some("newer"));

        let json = serde_json::to_string(&kind).expect("serialize");
        let roundtripped: NamedKind = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(roundtripped.label(), Some("newer"));
    }
}
