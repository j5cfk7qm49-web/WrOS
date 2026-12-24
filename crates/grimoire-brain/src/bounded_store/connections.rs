//! Connections for the terminal Outline (Brain session 11).
//!
//! Simple links and named relationships are session 3 edges. Each one is
//! published as its own graph command through the session 10 publish path,
//! read back by its edge ID, and undone by that ID alone, so parallel edges
//! between the same two items stay independent.

use std::collections::BTreeSet;

use crate::graph::edges::{
    DirectedEdge, EdgeCommand, EdgeId, EdgeKind, EdgeRecord, EdgeState, EndpointDirectory,
    EndpointInfo, EndpointState, RecoveryPath, UnavailableEndpoint,
};
use crate::graph::items::{ItemStatus, PreparedCommand};
use crate::graph::publication::{Command, ENVELOPE_VERSION, History, Subchange};
use crate::graph::{Creation, GraphOpId, Lifecycle, OperationId};
use crate::model::NodeId;
use crate::projection::Result;

pub use crate::graph::edges::Direction;

use super::PagedBrain;
use super::placements::{GraphCache, library};

/// One connection of an item, as `b` and `o` list it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutlineConnection {
    pub edge: EdgeId,
    /// Outgoing from the item it was listed for, or incoming to it.
    pub direction: Direction,
    /// "link" for a simple link, or the relationship's name.
    pub kind: String,
    pub named: bool,
    /// The item at the other end, by its stored ID.
    pub other: NodeId,
    pub other_title: String,
    /// Why the other end can't be opened, when it can't.
    pub unavailable: Option<UnavailableEndpoint>,
    pub details: Option<String>,
    /// Another writer changed this connection at the same time.
    pub conflicted: bool,
}

impl OutlineConnection {
    /// The edge ID in the form the Outline shows and accepts.
    pub fn id_text(&self) -> String {
        edge_id_text(self.edge)
    }
}

/// The edge ID as text: `link:FROM>TO` for an old link, `edge:CLOCK@DEVICE.SLOT`
/// for one made in the graph.
pub fn edge_id_text(edge: EdgeId) -> String {
    match edge {
        EdgeId::Legacy { from, to } => {
            format!("link:{}>{}", from.external_id(), to.external_id())
        }
        EdgeId::Created(creation) => format!(
            "edge:{}@{}.{}",
            creation.operation.clock, creation.operation.device, creation.slot
        ),
    }
}

/// What a connection action published. Pass it to
/// [`PagedBrain::undo_connection_change`] to undo just that edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConnectionChange {
    pub command: GraphOpId,
    pub edge: EdgeId,
}

/// One end of a relationship, for its details.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EndpointLine {
    pub item: NodeId,
    pub title: String,
    pub unavailable: Option<UnavailableEndpoint>,
    /// How to get the item back, when it's unavailable.
    pub recovery: Option<String>,
}

/// What `i` shows for one connection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RelationshipDetails {
    pub edge: EdgeId,
    pub kind: String,
    pub from: EndpointLine,
    pub to: EndpointLine,
    pub details: Option<String>,
    pub live: bool,
    /// Concurrent versions, as "what: value" lines, when writers disagreed.
    pub alternatives: Vec<String>,
}

impl PagedBrain {
    /// Live connections of `item` in one direction, sorted by kind, the other
    /// end and edge ID. Missing or deleted ends keep their stored ID.
    pub fn connections(
        &mut self,
        item: NodeId,
        direction: Direction,
    ) -> Result<Vec<OutlineConnection>> {
        self.refresh_view()?;
        self.with_graph(|brain, cache| {
            let edges = EdgeState::replay_history(&cache.history)?;
            let directory = brain.endpoint_directory(cache)?;
            let mut rows: Vec<OutlineConnection> = edges
                .directed(item, direction, &directory)
                .into_iter()
                .map(|edge| connection_row(&edge, direction))
                .collect();
            rows.sort_by(|a, b| {
                (&a.kind, &a.other_title, a.edge).cmp(&(&b.kind, &b.other_title, b.edge))
            });
            Ok(rows)
        })
    }

    /// Names of the relationship kinds in use, for the Add relationship… box.
    pub fn relationship_kinds(&mut self) -> Result<Vec<String>> {
        self.refresh_view()?;
        self.with_graph(|_, cache| {
            let edges = EdgeState::replay_history(&cache.history)?;
            let mut names: Vec<String> = edges
                .named_kinds()
                .values()
                .filter(|kind| kind.lifecycle == Lifecycle::Live)
                .filter_map(|kind| kind.label().map(str::to_owned))
                .collect();
            names.sort_by_key(|name| name.to_lowercase());
            names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
            Ok(names)
        })
    }

    /// A simple link from `from` to `to`. Each call makes a new edge, so two
    /// links between the same notes are two edges with their own IDs.
    pub fn add_link(&mut self, from: NodeId, to: NodeId) -> Result<ConnectionChange> {
        self.add_edge(from, to, None, None)
    }

    /// A named relationship. `Outgoing` records "item kind other"; `Incoming`
    /// records "other kind item". A new name defines the kind in the same
    /// command.
    pub fn add_relationship(
        &mut self,
        item: NodeId,
        other: NodeId,
        direction: Direction,
        kind: &str,
        details: Option<&str>,
    ) -> Result<ConnectionChange> {
        let kind = kind.trim();
        if kind.is_empty() {
            return Err("Name the relationship, such as supports".into());
        }
        let (from, to) = match direction {
            Direction::Outgoing => (item, other),
            Direction::Incoming => (other, item),
        };
        let details = details.map(str::trim).filter(|text| !text.is_empty());
        self.add_edge(from, to, Some(kind), details)
    }

    fn add_edge(
        &mut self,
        from: NodeId,
        to: NodeId,
        kind: Option<&str>,
        details: Option<&str>,
    ) -> Result<ConnectionChange> {
        self.refresh_view()?;
        self.require_visible(from)?;
        self.require_visible(to)?;
        self.with_graph_mut(|brain, cache| {
            let edges = EdgeState::replay_history(&cache.history)?;
            let (id, dependencies) = cache.history.next_graph(brain.device)?;
            let mut changes = Vec::new();
            let mut slot = 0;
            let kind = match kind {
                None => EdgeKind::Plain,
                Some(label) => {
                    let existing = edges.named_kinds().into_iter().find(|(_, named)| {
                        named.lifecycle == Lifecycle::Live
                            && named
                                .label()
                                .is_some_and(|name| name.eq_ignore_ascii_case(label))
                    });
                    match existing {
                        Some((kind, _)) => EdgeKind::Named(kind),
                        None => {
                            let kind = Creation {
                                operation: id,
                                slot,
                            };
                            slot += 1;
                            changes.push(
                                EdgeCommand::CreateKind {
                                    id: kind,
                                    label: label.to_owned(),
                                }
                                .to_subchange()?,
                            );
                            EdgeKind::Named(kind)
                        }
                    }
                }
            };
            let edge = EdgeId::Created(Creation {
                operation: id,
                slot,
            });
            changes.push(
                EdgeCommand::CreateEdge {
                    id: edge,
                    from,
                    to,
                    kind,
                    details: details.map(str::to_owned),
                }
                .to_subchange()?,
            );
            let prepared = graph_command(&cache.history, id, dependencies, changes);
            let change = brain.publish(cache, prepared)?;
            Ok(ConnectionChange {
                command: change.command.ok_or("The connection was not saved")?,
                edge,
            })
        })
    }

    /// Take one connection away by its edge ID. Parallel edges and both
    /// notes stay.
    pub fn remove_connection(&mut self, edge: EdgeId) -> Result<ConnectionChange> {
        self.refresh_view()?;
        self.with_graph_mut(|brain, cache| {
            let edges = EdgeState::replay_history(&cache.history)?;
            let record = edges
                .edge(edge)
                .filter(|record| record.is_live())
                .ok_or("This connection is already gone")?;
            let observed = presence_origins(record);
            let (id, dependencies) = cache.history.next_graph(brain.device)?;
            let changes = vec![EdgeCommand::DeleteEdge { id: edge, observed }.to_subchange()?];
            let prepared = graph_command(&cache.history, id, dependencies, changes);
            let change = brain.publish(cache, prepared)?;
            Ok(ConnectionChange {
                command: change.command.ok_or("The change was not saved")?,
                edge,
            })
        })
    }

    /// Undo one connection command for its edge only. Other edges the same
    /// command touched, and newer changes by others, stay.
    pub fn undo_connection_change(&mut self, change: ConnectionChange) -> Result<()> {
        self.refresh_view()?;
        self.with_graph_mut(|brain, cache| {
            let (id, dependencies) = cache.history.next_graph(brain.device)?;
            let changes = vec![
                EdgeCommand::Undo {
                    target: OperationId::Graph(change.command),
                    edge: Some(change.edge),
                }
                .to_subchange()?,
            ];
            let prepared = graph_command(&cache.history, id, dependencies, changes);
            brain.publish(cache, prepared).map(|_| ())
        })
    }

    /// Everything `i` shows about one connection, including removed ones.
    pub fn relationship_details(&mut self, edge: EdgeId) -> Result<RelationshipDetails> {
        self.refresh_view()?;
        self.with_graph(|brain, cache| {
            let edges = EdgeState::replay_history(&cache.history)?;
            let directory = brain.endpoint_directory(cache)?;
            let record = edges.edge(edge).ok_or("No connection has that ID")?;
            let kind = kind_label(&edges, record.edge.kind);
            let mut alternatives = Vec::new();
            if record.has_details_conflict() {
                for version in &record.alternatives.details {
                    alternatives.push(format!(
                        "Detail: {}",
                        version.value.as_deref().unwrap_or("(none)")
                    ));
                }
            }
            if record.has_kind_conflict() {
                for version in &record.alternatives.kind {
                    alternatives.push(format!("Kind: {}", kind_label(&edges, version.value)));
                }
            }
            for (what, versions) in [
                ("From", &record.alternatives.from),
                ("To", &record.alternatives.to),
            ] {
                if versions.len() > 1 {
                    for version in versions {
                        alternatives.push(format!("{what}: {}", version.value.external_id()));
                    }
                }
            }
            if record.has_presence_conflict() {
                alternatives.push("Kept by one writer and removed by another".to_owned());
            }
            Ok(RelationshipDetails {
                edge,
                kind,
                from: endpoint_line(&directory, record.edge.from),
                to: endpoint_line(&directory, record.edge.to),
                details: record.edge.details.clone(),
                live: record.is_live(),
                alternatives,
            })
        })
    }

    /// Connections whose properties have concurrent versions, for Conflicts.
    pub fn connection_conflicts(&mut self) -> Result<Vec<RelationshipDetails>> {
        let ids: Vec<EdgeId> = {
            self.refresh_view()?;
            self.with_graph(|_, cache| {
                Ok(EdgeState::replay_history(&cache.history)?
                    .conflicted_edges()
                    .into_iter()
                    .map(|record| record.edge.id)
                    .collect())
            })?
        };
        ids.into_iter()
            .map(|edge| self.relationship_details(edge))
            .collect()
    }

    /// Resolve a connection's detail conflict by choosing one of the details
    /// the writer saw. Every version shown is marked as seen; a version
    /// written since stays open.
    pub fn resolve_connection_details(
        &mut self,
        edge: EdgeId,
        details: Option<&str>,
    ) -> Result<ConnectionChange> {
        self.refresh_view()?;
        self.with_graph_mut(|brain, cache| {
            let edges = EdgeState::replay_history(&cache.history)?;
            let record = edges.edge(edge).ok_or("No connection has that ID")?;
            let resolves: BTreeSet<OperationId> = record
                .alternatives
                .details
                .iter()
                .map(|version| version.origin)
                .collect();
            let (id, dependencies) = cache.history.next_graph(brain.device)?;
            let changes = vec![
                EdgeCommand::SetDetails {
                    id: edge,
                    details: details.map(str::to_owned),
                    resolves,
                }
                .to_subchange()?,
            ];
            let prepared = graph_command(&cache.history, id, dependencies, changes);
            let change = brain.publish(cache, prepared)?;
            Ok(ConnectionChange {
                command: change.command.ok_or("The change was not saved")?,
                edge,
            })
        })
    }

    /// Items with their availability and titles, for resolving edge ends.
    pub(super) fn endpoint_directory(&self, cache: &GraphCache) -> Result<EndpointDirectory> {
        let snapshot = cache
            .history
            .v1_snapshot()
            .map_err(|error| format!("The Brain could not read its links: {error:?}"))?;
        // Only edits that create an item make it pending; a pending SetLink or a
        // creation whose target differs from its edit ID must not be mistaken.
        let mut directory = EndpointDirectory::from_legacy_snapshot_and_edits(
            &snapshot,
            cache.history.legacy.values(),
        );
        let ids: Vec<NodeId> = cache.items.items().keys().copied().collect();
        for id in ids {
            let status = cache.items.status(id);
            if status == ItemStatus::Missing {
                continue;
            }
            directory.insert_item(EndpointInfo {
                id,
                status,
                last_known_title: Some(self.title(cache, id)?),
            });
        }
        Ok(directory)
    }
}

fn connection_row(edge: &DirectedEdge, direction: Direction) -> OutlineConnection {
    let other = match direction {
        Direction::Outgoing => &edge.to,
        Direction::Incoming => &edge.from,
    };
    OutlineConnection {
        edge: edge.record.edge.id,
        direction,
        kind: edge.kind_label.clone().unwrap_or_else(|| {
            if edge.is_plain() {
                "link".to_owned()
            } else {
                "relationship".to_owned()
            }
        }),
        named: !edge.is_plain(),
        other: other.original,
        other_title: other
            .last_known_title()
            .map(first_line)
            .unwrap_or_else(|| other.original.external_id()),
        unavailable: other.unavailable(),
        details: edge.record.edge.details.clone(),
        conflicted: edge.provisional,
    }
}

fn recovery_message(path: &RecoveryPath) -> String {
    match path {
        RecoveryPath::RestoreItem { .. } => {
            "Deleted. Restore it with Ctrl-Z where it was deleted, while it is still your last placement change".to_owned()
        }
        RecoveryPath::AwaitDependencies { .. } => {
            "Waiting for changes from another device to arrive".to_owned()
        }
        RecoveryPath::InspectMissing { .. } => {
            "Not in this Brain. The connection keeps its ID".to_owned()
        }
    }
}

fn endpoint_line(directory: &EndpointDirectory, item: NodeId) -> EndpointLine {
    let resolved = directory.resolve_endpoint(item);
    let recovery = resolved.recovery_path().map(recovery_message);
    let title = match &resolved.state {
        EndpointState::Available { title, .. } => title.as_deref().map(first_line),
        EndpointState::Unavailable {
            last_known_title, ..
        } => last_known_title.as_deref().map(first_line),
    };
    EndpointLine {
        item,
        title: title.unwrap_or_else(|| item.external_id()),
        unavailable: resolved.unavailable(),
        recovery,
    }
}

fn kind_label(edges: &EdgeState, kind: EdgeKind) -> String {
    match kind {
        EdgeKind::Plain => "link".to_owned(),
        EdgeKind::Named(_) => edges.kind_label(kind).unwrap_or("relationship").to_owned(),
    }
}

fn presence_origins(record: &EdgeRecord) -> BTreeSet<OperationId> {
    record
        .alternatives
        .presence
        .iter()
        .map(|version| version.origin)
        .collect()
}

fn first_line(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("Untitled note")
        .to_owned()
}

/// A graph-only command, for domains with no v1 meaning to mirror.
pub(super) fn graph_command(
    history: &History,
    id: GraphOpId,
    dependencies: BTreeSet<OperationId>,
    changes: Vec<Subchange>,
) -> PreparedCommand {
    PreparedCommand {
        command: Command {
            version: ENVELOPE_VERSION,
            library: library(history),
            id,
            dependencies,
            changes,
            legacy: Vec::new(),
        },
        legacy: Vec::new(),
        stale_anchor: false,
        created_item: None,
        created_placement: None,
    }
}

#[cfg(test)]
mod cr265_tests {
    use super::*;
    use crate::model::OpId;

    #[test]
    fn cr265_4974617478_deleted_recovery_omits_unfiled() {
        let msg = recovery_message(&RecoveryPath::RestoreItem {
            item: NodeId::Note(OpId {
                clock: 1,
                device: 1,
            }),
        });
        assert!(!msg.contains("Unfiled"), "unexpected Unfiled in: {msg}");
        assert!(msg.contains("Ctrl-Z"), "missing Ctrl-Z in: {msg}");
        assert!(
            msg.contains("last placement change"),
            "missing undo limit qualifier in: {msg}"
        );
    }
}
