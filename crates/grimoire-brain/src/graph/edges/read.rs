//! Directed edge reads, separate alias resolution, and unavailable-endpoint
//! recovery views for Session 3.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::graph::Lifecycle;
use crate::graph::edges::{Direction, EdgeKind, EdgeRecord, UnavailableEndpoint};
use crate::graph::items::ItemStatus;
use crate::model::{NodeId, Snapshot, legacy::LegacyLift};

/// Endpoint metadata supplied by the caller (for example from a v1 `Snapshot`,
/// `LegacyLift`, or an item projection) so edges can resolve aliases and report
/// availability without mutating stored endpoint IDs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EndpointInfo {
    pub id: NodeId,
    pub status: ItemStatus,
    pub last_known_title: Option<String>,
}

/// Actionable recovery path for an unavailable edge endpoint.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RecoveryPath {
    /// Endpoint item was deleted; inspect in Deleted items and restore it.
    RestoreItem { item: NodeId },
    /// Endpoint item is waiting for missing causal dependencies.
    AwaitDependencies { item: NodeId },
    /// Endpoint item is not present in this library; preserve its ID for inspection or retargeting.
    InspectMissing { item: NodeId },
}

/// Availability state of a resolved edge endpoint.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EndpointState {
    /// Item is live (either placed in the outline or unfiled).
    Available {
        status: ItemStatus,
        title: Option<String>,
    },
    /// Item is unavailable (deleted, pending, or missing), retaining its ID and recovery path.
    Unavailable {
        reason: UnavailableEndpoint,
        last_known_title: Option<String>,
        recovery: RecoveryPath,
    },
}

/// An endpoint view that keeps the stored original `NodeId` separate from its
/// resolved alias target and availability state.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedEndpoint {
    /// Original `NodeId` stored on the edge (never rewritten).
    pub original: NodeId,
    /// Canonical `NodeId` after following legacy join aliases.
    pub resolved: NodeId,
    /// Availability and recovery information for `resolved`.
    pub state: EndpointState,
}

impl ResolvedEndpoint {
    pub fn is_aliased(&self) -> bool {
        self.original != self.resolved
    }

    pub fn is_available(&self) -> bool {
        matches!(self.state, EndpointState::Available { .. })
    }

    pub fn unavailable(&self) -> Option<UnavailableEndpoint> {
        match self.state {
            EndpointState::Available { .. } => None,
            EndpointState::Unavailable { reason, .. } => Some(reason),
        }
    }

    pub fn last_known_title(&self) -> Option<&str> {
        match &self.state {
            EndpointState::Available { title, .. } => title.as_deref(),
            EndpointState::Unavailable {
                last_known_title, ..
            } => last_known_title.as_deref(),
        }
    }

    pub fn recovery_path(&self) -> Option<&RecoveryPath> {
        match &self.state {
            EndpointState::Available { .. } => None,
            EndpointState::Unavailable { recovery, .. } => Some(recovery),
        }
    }
}

/// Directed view of an edge returned by outgoing/backlink reads.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectedEdge {
    pub direction: Direction,
    pub record: EdgeRecord,
    pub from: ResolvedEndpoint,
    pub to: ResolvedEndpoint,
    /// Provisional display label for `EdgeKind::Named`, or `None` for `Plain`
    /// or an unknown kind ID.
    pub kind_label: Option<String>,
    /// True if any editable property on the edge or its named kind label has
    /// multiple concurrent causal alternatives.
    pub provisional: bool,
}

impl DirectedEdge {
    pub fn is_unresolved(&self) -> bool {
        !self.from.is_available() || !self.to.is_available()
    }

    pub fn is_plain(&self) -> bool {
        self.record.edge.kind == EdgeKind::Plain
    }
}

/// Read-only directory of item aliases and endpoint availability used to
/// resolve aliases separately from stored edge endpoints.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EndpointDirectory {
    pub aliases: BTreeMap<NodeId, NodeId>,
    pub items: BTreeMap<NodeId, EndpointInfo>,
}

impl EndpointDirectory {
    pub fn from_legacy_snapshot(snapshot: &Snapshot) -> Self {
        let lift = snapshot.lift_legacy();
        let mut directory = Self::from_legacy_lift(&lift);
        for &pending in snapshot.pending() {
            let id = NodeId::Note(pending);
            directory.items.entry(id).or_insert(EndpointInfo {
                id,
                status: ItemStatus::Pending,
                last_known_title: None,
            });
        }
        directory
    }

    pub fn from_legacy_lift(lift: &LegacyLift) -> Self {
        let placed_live: BTreeSet<NodeId> = lift
            .placements
            .values()
            .filter(|placement| placement.lifecycle == Lifecycle::Live)
            .map(|placement| placement.child)
            .collect();
        let mut items = BTreeMap::new();
        for (&id, item) in &lift.items {
            let title = (!item.body.is_empty()).then(|| item.body.clone());
            let status = match item.lifecycle {
                Lifecycle::Live if placed_live.contains(&id) => ItemStatus::Live,
                Lifecycle::Live => ItemStatus::Unfiled,
                Lifecycle::Removed => ItemStatus::Deleted,
            };
            items.insert(
                id,
                EndpointInfo {
                    id,
                    status,
                    last_known_title: title,
                },
            );
        }
        Self {
            aliases: lift.aliases.clone(),
            items,
        }
    }

    pub fn insert_item(&mut self, info: EndpointInfo) {
        self.items.insert(info.id, info);
    }

    pub fn insert_alias(&mut self, alias: NodeId, canonical: NodeId) {
        self.aliases.insert(alias, canonical);
    }

    /// Follow legacy join aliases to the canonical `NodeId`, guarding against
    /// cycles so malformed alias maps always terminate.
    pub fn resolve_alias(&self, mut node: NodeId) -> NodeId {
        let mut seen = BTreeSet::new();
        while seen.insert(node) {
            let Some(&next) = self.aliases.get(&node) else {
                break;
            };
            node = next;
        }
        node
    }

    /// Resolve an endpoint's alias and availability while preserving its
    /// original `NodeId`.
    pub fn resolve_endpoint(&self, original: NodeId) -> ResolvedEndpoint {
        let resolved = self.resolve_alias(original);
        let state = match self.items.get(&resolved) {
            Some(info) => match info.status {
                ItemStatus::Live | ItemStatus::Unfiled => EndpointState::Available {
                    status: info.status,
                    title: info.last_known_title.clone(),
                },
                ItemStatus::Deleted => EndpointState::Unavailable {
                    reason: UnavailableEndpoint::Deleted,
                    last_known_title: info.last_known_title.clone(),
                    recovery: RecoveryPath::RestoreItem { item: resolved },
                },
                ItemStatus::Pending => EndpointState::Unavailable {
                    reason: UnavailableEndpoint::Pending,
                    last_known_title: info.last_known_title.clone(),
                    recovery: RecoveryPath::AwaitDependencies { item: resolved },
                },
                ItemStatus::Missing => EndpointState::Unavailable {
                    reason: UnavailableEndpoint::Missing,
                    last_known_title: info.last_known_title.clone(),
                    recovery: RecoveryPath::InspectMissing { item: resolved },
                },
            },
            None => EndpointState::Unavailable {
                reason: UnavailableEndpoint::Missing,
                last_known_title: None,
                recovery: RecoveryPath::InspectMissing { item: resolved },
            },
        };
        ResolvedEndpoint {
            original,
            resolved,
            state,
        }
    }
}
