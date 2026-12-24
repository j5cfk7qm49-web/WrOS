//! Directed edge reads, separate alias resolution, and unavailable-endpoint
//! recovery views for Session 3.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::graph::Lifecycle;
use crate::graph::edges::{Direction, EdgeKind, EdgeRecord, UnavailableEndpoint};
use crate::graph::items::ItemStatus;
use crate::model::{Change, Edit, NodeId, OpId, Snapshot, legacy::LegacyLift};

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
        Self::from_legacy_snapshot_with_pending_items(
            snapshot,
            snapshot.pending().iter().copied().map(NodeId::Note),
        )
    }

    /// Build an endpoint directory from a v1 `Snapshot` and the explicit
    /// pending item IDs created by pending edits, rather than assuming every
    /// pending edit ID identifies a note.
    pub fn from_legacy_snapshot_with_pending_items(
        snapshot: &Snapshot,
        pending_items: impl IntoIterator<Item = NodeId>,
    ) -> Self {
        let lift = snapshot.lift_legacy();
        let mut directory = Self::from_legacy_lift(&lift);
        for id in pending_items {
            directory.items.entry(id).or_insert(EndpointInfo {
                id,
                status: ItemStatus::Pending,
                last_known_title: None,
            });
        }
        directory
    }

    /// Build an endpoint directory from a v1 `Snapshot` and its legacy edits,
    /// marking only actual pending creation targets (`Create`, `CreateWithText`,
    /// and `Split`) as `ItemStatus::Pending`.
    pub fn from_legacy_snapshot_and_edits<'a>(
        snapshot: &Snapshot,
        edits: impl IntoIterator<Item = &'a Edit>,
    ) -> Self {
        let pending_items = Self::pending_creation_targets(edits, snapshot.pending());
        Self::from_legacy_snapshot_with_pending_items(snapshot, pending_items)
    }

    /// Extract the item IDs that would be created by edits currently in
    /// `pending`, preserving `CreateWithText` where the edit ID identifies the
    /// note and ignoring non-creation edits such as `SetLink`.
    pub fn pending_creation_targets<'a>(
        edits: impl IntoIterator<Item = &'a Edit>,
        pending: &BTreeSet<OpId>,
    ) -> BTreeSet<NodeId> {
        edits
            .into_iter()
            .filter(|edit| pending.contains(&edit.id))
            .filter_map(|edit| match edit.content() {
                Change::Create { node, .. } => Some(*node),
                Change::CreateWithText { .. } | Change::CreateWork { .. } => {
                    Some(NodeId::Note(edit.id))
                }
                Change::Split { right, .. } => Some(*right),
                _ => None,
            })
            .collect()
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Change, Edit, Model, OpId, Place};

    #[test]
    fn rc36_cr250_002() {
        let mut model = Model::default();
        let a_op = OpId {
            clock: 1,
            device: 1,
        };
        let b_op = OpId {
            clock: 2,
            device: 1,
        };
        let a = NodeId::Note(a_op);
        let b = NodeId::Note(b_op);
        let missing_dep = OpId {
            clock: 9,
            device: 9,
        };

        let e_a = Edit {
            id: a_op,
            dependencies: BTreeSet::new(),
            change: Change::Create {
                node: a,
                place: Place::default(),
            },
        };
        let e_b = Edit {
            id: b_op,
            dependencies: BTreeSet::from([a_op]),
            change: Change::Create {
                node: b,
                place: Place::default(),
            },
        };
        // Pending SetLink edit with ID X must NOT make NodeId::Note(X) report Pending.
        let setlink_op = OpId {
            clock: 10,
            device: 1,
        };
        let e_setlink = Edit {
            id: setlink_op,
            dependencies: BTreeSet::from([missing_dep]),
            change: Change::SetLink {
                node: a,
                target: b,
                present: true,
            },
        };
        // Pending Create edit with ID Y naming a distinct node ID must report that node as Pending.
        let create_op = OpId {
            clock: 11,
            device: 1,
        };
        let named_node = NodeId::Note(OpId {
            clock: 50,
            device: 2,
        });
        let e_create = Edit {
            id: create_op,
            dependencies: BTreeSet::from([missing_dep]),
            change: Change::Create {
                node: named_node,
                place: Place::default(),
            },
        };
        // Pending CreateWithText with ID Z still identifies NodeId::Note(Z).
        let cwt_op = OpId {
            clock: 12,
            device: 1,
        };
        let e_cwt = Edit {
            id: cwt_op,
            dependencies: BTreeSet::from([missing_dep]),
            change: Change::CreateWithText {
                place: Place::default(),
                text: "pending".into(),
                tag: None,
            },
        };

        let edits = [e_a, e_b, e_setlink, e_create, e_cwt];
        for edit in &edits {
            model.insert(edit.clone()).expect("apply edit");
        }
        let snapshot = model.snapshot();

        let dir = EndpointDirectory::from_legacy_snapshot_and_edits(&snapshot, &edits);
        assert_eq!(
            dir.resolve_endpoint(NodeId::Note(setlink_op)).unavailable(),
            Some(UnavailableEndpoint::Missing)
        );
        assert_eq!(
            dir.resolve_endpoint(named_node).unavailable(),
            Some(UnavailableEndpoint::Pending)
        );
        assert_eq!(
            dir.resolve_endpoint(NodeId::Note(create_op)).unavailable(),
            Some(UnavailableEndpoint::Missing)
        );
        assert_eq!(
            dir.resolve_endpoint(NodeId::Note(cwt_op)).unavailable(),
            Some(UnavailableEndpoint::Pending)
        );
    }
}
