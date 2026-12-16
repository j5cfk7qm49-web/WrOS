//! Command builders for items and placements with local validation,
//! Go-back compatible v1 members, and clock allocation above the last member.

use std::collections::BTreeSet;

use crate::graph::publication::{
    Command, Domain, ENVELOPE_VERSION, GraphError, History, LegacyMember, LegacyRole, Subchange,
};
use crate::graph::{Creation, GraphOpId, LibraryId, Lifecycle, OperationId};
use crate::model::{Change, Edit, NodeId, OpId, Place, Snapshot};

use super::replay::{ItemGraph, ItemsError};
use super::{PAYLOAD_VERSION, Parent, Placement, PlacementCommand, PlacementId, Position};

/// A validated graph command paired with its compatible v1 legacy members,
/// ready for `Journal::append_graph(&prepared.command, &prepared.legacy)`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreparedCommand {
    pub command: Command,
    pub legacy: Vec<Edit>,
    /// True when the requested sibling `after` anchor was stale and the command
    /// fell back to appending to the destination parent.
    pub stale_anchor: bool,
    pub created_item: Option<NodeId>,
    pub created_placement: Option<PlacementId>,
}

/// Create a new item with text at `(parent, after)`.
/// Emits a `Canonical` v1 `CreateWithText` (preserving `NodeId::Note(op_id)`
/// and initial body token `op_id`) alongside a graph `Place` for its single
/// permanent `PlacementId::Legacy(node)`.
pub fn create_item_command(
    history: &History,
    library: LibraryId,
    device: u64,
    parent: Parent,
    after: Option<PlacementId>,
    text: String,
    tag: Option<NodeId>,
) -> Result<PreparedCommand, ItemsError> {
    let graph = ItemGraph::replay(history)?;
    let v1 = history.v1_snapshot()?;
    create_item(
        &graph, history, &v1, library, device, parent, after, text, tag,
    )
}

#[allow(clippy::too_many_arguments)]
fn create_item(
    graph: &ItemGraph,
    history: &History,
    v1: &dyn V1Outline,
    library: LibraryId,
    device: u64,
    parent: Parent,
    after: Option<PlacementId>,
    text: String,
    tag: Option<NodeId>,
) -> Result<PreparedCommand, ItemsError> {
    ensure_live_parent(graph, parent)?;
    let plan = graph.plan_position(parent, after, None);
    // The canonical create appends in v1, so it never renumbers the old
    // forest that legacy order keys come from. Compatibility-only moves then
    // give Go back the graph's order.
    let legacy_place = Place {
        parent: v1_parent_for(v1, plan.position.parent)?,
        after: None,
    };
    let last_shown = v1.v1_children(legacy_place.parent)?.last().copied();

    let mut legacy_builder = LegacyBuilder::new(history, device)?;
    let edit = legacy_builder.push(
        Change::CreateWithText {
            place: legacy_place,
            text,
            tag,
        },
        LegacyRole::Canonical,
        &[],
    )?;
    let node = NodeId::Note(edit.id);
    let placement_id = PlacementId::Legacy(node);
    let target = v1_target(graph, v1, &plan.position, node, None)?;
    push_v1_order(&mut legacy_builder, node, legacy_place, last_shown, target)?;
    let placement = Placement {
        id: placement_id,
        child: node,
        position: plan.position,
        lifecycle: Lifecycle::Live,
    };

    let (command, legacy) = finish_command(
        history,
        library,
        device,
        legacy_builder,
        vec![PlacementCommand::Place(placement)],
    )?;
    Ok(PreparedCommand {
        command,
        legacy,
        stale_anchor: plan.stale_anchor,
        created_item: Some(node),
        created_placement: Some(placement_id),
    })
}

/// Place an existing live item at `(parent, after)` under a new
/// `PlacementId::Created(...)`. Refuses self-placement and cycles.
pub fn place_existing_command(
    history: &History,
    library: LibraryId,
    device: u64,
    child: NodeId,
    parent: Parent,
    after: Option<PlacementId>,
) -> Result<PreparedCommand, ItemsError> {
    let graph = ItemGraph::replay(history)?;
    place_existing(&graph, history, library, device, child, parent, after)
}

/// v1 shows an item at its one legacy placement, so a new shared placement
/// has no v1 member and Go back keeps showing the item where it was.
fn place_existing(
    graph: &ItemGraph,
    history: &History,
    library: LibraryId,
    device: u64,
    child: NodeId,
    parent: Parent,
    after: Option<PlacementId>,
) -> Result<PreparedCommand, ItemsError> {
    ensure_live_item(graph, child)?;
    ensure_live_parent(graph, parent)?;
    let plan = graph.plan_position(parent, after, None);

    let (graph_id, _) = allocate_graph_id(history, device, &[])?;
    let placement_id = PlacementId::Created(Creation {
        operation: graph_id,
        slot: 0,
    });
    if graph.would_cycle(child, parent, None) {
        return Err(ItemsError::WouldCycle {
            placement: placement_id,
            child,
            parent,
        });
    }

    let placement = Placement {
        id: placement_id,
        child,
        position: plan.position,
        lifecycle: Lifecycle::Live,
    };
    let (command, legacy) = finish_command(
        history,
        library,
        device,
        LegacyBuilder::empty(),
        vec![PlacementCommand::Place(placement)],
    )?;
    Ok(PreparedCommand {
        command,
        legacy,
        stale_anchor: plan.stale_anchor,
        created_item: None,
        created_placement: Some(placement_id),
    })
}

/// Move an existing live placement to `(parent, after)`. Refuses self-anchor,
/// self-placement, and cycles. Mirrors compatible moves of legacy placements
/// into v1 for Go back.
pub fn move_placement_command(
    history: &History,
    library: LibraryId,
    device: u64,
    id: PlacementId,
    parent: Parent,
    after: Option<PlacementId>,
) -> Result<PreparedCommand, ItemsError> {
    let graph = ItemGraph::replay(history)?;
    let v1 = history.v1_snapshot()?;
    move_placement(&graph, history, &v1, library, device, id, parent, after)
}

#[allow(clippy::too_many_arguments)]
fn move_placement(
    graph: &ItemGraph,
    history: &History,
    v1: &dyn V1Outline,
    library: LibraryId,
    device: u64,
    id: PlacementId,
    parent: Parent,
    after: Option<PlacementId>,
) -> Result<PreparedCommand, ItemsError> {
    if after == Some(id) {
        return Err(ItemsError::SelfAnchor(id));
    }
    let placement = graph
        .placement(id)
        .filter(|p| p.lifecycle == Lifecycle::Live)
        .ok_or(ItemsError::PlacementUnavailable(id))?;
    let child = placement.child;
    ensure_live_parent(graph, parent)?;
    if graph.would_cycle(child, parent, Some(id)) {
        return Err(ItemsError::WouldCycle {
            placement: id,
            child,
            parent,
        });
    }
    let plan = graph.plan_position(parent, after, Some(id));

    let mut legacy_builder = LegacyBuilder::new(history, device)?;
    mirror_v1_move(graph, v1, &mut legacy_builder, id, &plan.position)?;

    let (command, legacy) = finish_command(
        history,
        library,
        device,
        legacy_builder,
        vec![PlacementCommand::Move {
            id,
            position: plan.position,
        }],
    )?;
    Ok(PreparedCommand {
        command,
        legacy,
        stale_anchor: plan.stale_anchor,
        created_item: None,
        created_placement: None,
    })
}

/// Tombstone a single placement while leaving the item and any other
/// placements intact.
pub fn remove_placement_command(
    history: &History,
    library: LibraryId,
    device: u64,
    id: PlacementId,
) -> Result<PreparedCommand, ItemsError> {
    let graph = ItemGraph::replay(history)?;
    remove_placement(&graph, history, library, device, id)
}

fn remove_placement(
    graph: &ItemGraph,
    history: &History,
    library: LibraryId,
    device: u64,
    id: PlacementId,
) -> Result<PreparedCommand, ItemsError> {
    if !graph
        .placement(id)
        .is_some_and(|p| p.lifecycle == Lifecycle::Live)
    {
        return Err(ItemsError::PlacementUnavailable(id));
    }
    let (command, legacy) = finish_command(
        history,
        library,
        device,
        LegacyBuilder::empty(),
        vec![PlacementCommand::Remove(id)],
    )?;
    Ok(PreparedCommand {
        command,
        legacy,
        stale_anchor: false,
        created_item: None,
        created_placement: None,
    })
}

/// Delete an item everywhere. In v1 for Go back, refiles surviving v1 children
/// via `CompatibilityOnly` moves and mirrors a single-item `Delete`.
pub fn delete_item_command(
    history: &History,
    library: LibraryId,
    device: u64,
    node: NodeId,
) -> Result<PreparedCommand, ItemsError> {
    let graph = ItemGraph::replay(history)?;
    let v1 = history.v1_snapshot()?;
    delete_item(&graph, history, &v1, library, device, node)
}

fn delete_item(
    graph: &ItemGraph,
    history: &History,
    v1: &dyn V1Outline,
    library: LibraryId,
    device: u64,
    node: NodeId,
) -> Result<PreparedCommand, ItemsError> {
    ensure_live_item(graph, node)?;

    let mut legacy_builder = LegacyBuilder::new(history, device)?;
    if v1.v1_parent(node)?.is_some() {
        for child in v1.v1_children(Some(node))? {
            legacy_builder.push(
                Change::Move {
                    node: child,
                    place: Place::default(),
                },
                LegacyRole::CompatibilityOnly,
                &[],
            )?;
        }
        legacy_builder.push(
            Change::Delete {
                members: [node].into_iter().collect(),
            },
            LegacyRole::Mirror,
            &[],
        )?;
    }

    let (command, legacy) = finish_command(
        history,
        library,
        device,
        legacy_builder,
        vec![PlacementCommand::DeleteItem(node)],
    )?;
    Ok(PreparedCommand {
        command,
        legacy,
        stale_anchor: false,
        created_item: None,
        created_placement: None,
    })
}

/// Restore an observed placement removal, optionally moving the placement to a
/// new destination in the same command.
pub fn restore_placement_command(
    history: &History,
    library: LibraryId,
    device: u64,
    id: PlacementId,
    removal: OperationId,
    new_destination: Option<(Parent, Option<PlacementId>)>,
) -> Result<PreparedCommand, ItemsError> {
    let graph = ItemGraph::replay(history)?;
    let v1 = history.v1_snapshot()?;
    let graph = &graph;
    if !graph.active_placement_removals(id).contains(&removal) {
        return Err(ItemsError::RemovalNotActive {
            placement: id,
            removal,
        });
    }
    let child = graph
        .placement(id)
        .map(|p| p.child)
        .ok_or(ItemsError::PlacementUnavailable(id))?;

    let mut changes = vec![PlacementCommand::RestorePlacement { id, removal }];
    let mut stale_anchor = false;
    let mut legacy_builder = LegacyBuilder::empty();
    if let Some((parent, after)) = new_destination {
        if after == Some(id) {
            return Err(ItemsError::SelfAnchor(id));
        }
        ensure_live_parent(graph, parent)?;
        if graph.would_cycle(child, parent, Some(id)) {
            return Err(ItemsError::WouldCycle {
                placement: id,
                child,
                parent,
            });
        }
        let plan = graph.plan_position(parent, after, Some(id));
        stale_anchor = plan.stale_anchor;
        // A removed placement stays where v1 showed it; restoring it to a new
        // place moves the v1 note too, so Go back sees the same order.
        legacy_builder = LegacyBuilder::new(history, device)?;
        mirror_v1_move(graph, &v1, &mut legacy_builder, id, &plan.position)?;
        changes.push(PlacementCommand::Move {
            id,
            position: plan.position,
        });
    }

    let (command, legacy) = finish_command(history, library, device, legacy_builder, changes)?;
    Ok(PreparedCommand {
        command,
        legacy,
        stale_anchor,
        created_item: None,
        created_placement: None,
    })
}

/// Restore an observed item deletion. Mirrors a v1 `Restore` when the deletion
/// has a corresponding v1 `Change::Delete` edit.
pub fn restore_item_command(
    history: &History,
    library: LibraryId,
    device: u64,
    id: NodeId,
    deletion: OperationId,
) -> Result<PreparedCommand, ItemsError> {
    let graph = ItemGraph::replay(history)?;
    restore_item(&graph, history, library, device, id, deletion)
}

fn restore_item(
    graph: &ItemGraph,
    history: &History,
    library: LibraryId,
    device: u64,
    id: NodeId,
    deletion: OperationId,
) -> Result<PreparedCommand, ItemsError> {
    if !graph.active_item_deletions(id).contains(&deletion) {
        return Err(ItemsError::DeletionNotActive { item: id, deletion });
    }

    let mut legacy_builder = LegacyBuilder::new(history, device)?;
    // A v1 `Restore` brings back every member of the deletion in Go back.
    // While another member stays deleted here, Go back keeps the whole
    // deletion, so it never shows a note this build still hides. The last
    // member restored mirrors the v1 `Restore` for all of them.
    if let Some(v1_deletion) = legacy_deletion_for(history, deletion)
        && !restore_leaves_members_deleted(graph, history, v1_deletion, id, deletion)
    {
        legacy_builder.push(
            Change::Restore {
                deletion: v1_deletion,
            },
            LegacyRole::Mirror,
            &[v1_deletion],
        )?;
    }

    let (command, legacy) = finish_command(
        history,
        library,
        device,
        legacy_builder,
        vec![PlacementCommand::RestoreItem { id, deletion }],
    )?;
    Ok(PreparedCommand {
        command,
        legacy,
        stale_anchor: false,
        created_item: None,
        created_placement: None,
    })
}

/// Undo a ready operation authored by `device`, mirroring compatible v1 undos
/// for Go back.
pub fn undo_command(
    history: &History,
    library: LibraryId,
    device: u64,
    target: OperationId,
) -> Result<PreparedCommand, ItemsError> {
    let graph = ItemGraph::replay(history)?;
    undo(&graph, history, library, device, target)
}

fn undo(
    graph: &ItemGraph,
    history: &History,
    library: LibraryId,
    device: u64,
    target: OperationId,
) -> Result<PreparedCommand, ItemsError> {
    if graph.is_undone(target) {
        return Err(ItemsError::InvalidUndo(target, device));
    }
    let valid_target = match target {
        OperationId::Legacy(op) => {
            op.device == device
                && history.legacy.contains_key(&op)
                && !history.legacy_pending.contains(&op)
        }
        OperationId::Graph(cmd) => {
            cmd.device == device
                && history.commands.contains_key(&cmd)
                && !history.graph_pending.contains(&cmd)
        }
    };
    if !valid_target {
        return Err(ItemsError::InvalidUndo(target, device));
    }

    let mut legacy_builder = LegacyBuilder::new(history, device)?;
    match target {
        OperationId::Legacy(op) => {
            legacy_builder.push(Change::Undo { target: op }, LegacyRole::Mirror, &[op])?;
        }
        OperationId::Graph(cmd_id) => {
            if let Some(cmd) = history.commands.get(&cmd_id) {
                for member in cmd.legacy.iter().rev() {
                    if member.id.device == device {
                        legacy_builder.push(
                            Change::Undo { target: member.id },
                            LegacyRole::Mirror,
                            &[member.id],
                        )?;
                    }
                }
            }
        }
    }

    let (command, legacy) = finish_command(
        history,
        library,
        device,
        legacy_builder,
        vec![PlacementCommand::Undo(target)],
    )?;
    Ok(PreparedCommand {
        command,
        legacy,
        stale_anchor: false,
        created_item: None,
        created_placement: None,
    })
}

fn ensure_live_item(graph: &ItemGraph, item: NodeId) -> Result<(), ItemsError> {
    if graph
        .item(item)
        .is_some_and(|record| record.lifecycle == Lifecycle::Live)
    {
        Ok(())
    } else {
        Err(ItemsError::ItemUnavailable(item))
    }
}

fn ensure_live_parent(graph: &ItemGraph, parent: Parent) -> Result<(), ItemsError> {
    match parent {
        Parent::Root => Ok(()),
        Parent::Item(node) => {
            if graph
                .item(node)
                .is_some_and(|record| record.lifecycle == Lifecycle::Live)
            {
                Ok(())
            } else {
                Err(ItemsError::ParentUnavailable(parent))
            }
        }
    }
}

/// The commands the paged Outline publishes, prepared against a graph
/// already replayed for this revision and the paged v1 view of the same
/// revision, so preparing a command replays nothing.
#[cfg(feature = "runtime")]
impl ItemGraph {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn prepare_create(
        &self,
        history: &History,
        view: &rusqlite::Connection,
        library: LibraryId,
        device: u64,
        parent: Parent,
        after: Option<PlacementId>,
        text: String,
        tag: Option<NodeId>,
    ) -> Result<PreparedCommand, ItemsError> {
        create_item(
            self, history, view, library, device, parent, after, text, tag,
        )
    }

    pub(crate) fn prepare_place_existing(
        &self,
        history: &History,
        library: LibraryId,
        device: u64,
        child: NodeId,
        parent: Parent,
        after: Option<PlacementId>,
    ) -> Result<PreparedCommand, ItemsError> {
        place_existing(self, history, library, device, child, parent, after)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn prepare_move(
        &self,
        history: &History,
        view: &rusqlite::Connection,
        library: LibraryId,
        device: u64,
        id: PlacementId,
        parent: Parent,
        after: Option<PlacementId>,
    ) -> Result<PreparedCommand, ItemsError> {
        move_placement(self, history, view, library, device, id, parent, after)
    }

    pub(crate) fn prepare_remove(
        &self,
        history: &History,
        library: LibraryId,
        device: u64,
        id: PlacementId,
    ) -> Result<PreparedCommand, ItemsError> {
        remove_placement(self, history, library, device, id)
    }

    pub(crate) fn prepare_delete(
        &self,
        history: &History,
        view: &rusqlite::Connection,
        library: LibraryId,
        device: u64,
        node: NodeId,
    ) -> Result<PreparedCommand, ItemsError> {
        delete_item(self, history, view, library, device, node)
    }

    pub(crate) fn prepare_restore_item(
        &self,
        history: &History,
        library: LibraryId,
        device: u64,
        id: NodeId,
        deletion: OperationId,
    ) -> Result<PreparedCommand, ItemsError> {
        restore_item(self, history, library, device, id, deletion)
    }

    pub(crate) fn prepare_undo(
        &self,
        history: &History,
        library: LibraryId,
        device: u64,
        target: OperationId,
    ) -> Result<PreparedCommand, ItemsError> {
        undo(self, history, library, device, target)
    }
}

/// The v1 outline that Go back shows, as the commands read it: the snapshot
/// of the full history, or the paged view of the same revision.
trait V1Outline {
    /// The v1 parent of a note v1 shows (`Some(None)` at the outline root),
    /// or `None` when v1 hides the note.
    fn v1_parent(&self, node: NodeId) -> Result<Option<Option<NodeId>>, ItemsError>;
    /// The notes v1 shows under `parent`, in order.
    fn v1_children(&self, parent: Option<NodeId>) -> Result<Vec<NodeId>, ItemsError>;
}

impl V1Outline for Snapshot {
    fn v1_parent(&self, node: NodeId) -> Result<Option<Option<NodeId>>, ItemsError> {
        Ok(self.is_visible(node).then(|| self.parent(node)))
    }

    fn v1_children(&self, parent: Option<NodeId>) -> Result<Vec<NodeId>, ItemsError> {
        Ok(self.children(parent))
    }
}

/// The paged v1 view (`live_outline`) holds exactly the notes v1 shows, with
/// their parent and order, at the revision it is stamped with.
#[cfg(feature = "runtime")]
impl V1Outline for rusqlite::Connection {
    fn v1_parent(&self, node: NodeId) -> Result<Option<Option<NodeId>>, ItemsError> {
        use rusqlite::OptionalExtension;
        let parent: Option<String> = self
            .prepare_cached("SELECT parent FROM live_outline WHERE node=?1")
            .and_then(|mut query| {
                query
                    .query_row([view_key(Some(node))?], |row| row.get(0))
                    .optional()
            })
            .map_err(view_error)?;
        match parent {
            None => Ok(None),
            Some(parent) if parent.is_empty() => Ok(Some(None)),
            Some(parent) => Ok(Some(Some(
                serde_json::from_str(&parent).map_err(view_error)?,
            ))),
        }
    }

    fn v1_children(&self, parent: Option<NodeId>) -> Result<Vec<NodeId>, ItemsError> {
        let keys = self
            .prepare_cached("SELECT node FROM live_outline WHERE parent=?1 ORDER BY position")
            .and_then(|mut query| {
                query
                    .query_map([view_key(parent)?], |row| row.get::<_, String>(0))?
                    .collect::<Result<Vec<_>, _>>()
            })
            .map_err(view_error)?;
        keys.iter()
            .map(|key| serde_json::from_str(key).map_err(view_error))
            .collect()
    }
}

#[cfg(feature = "runtime")]
fn view_key(node: Option<NodeId>) -> rusqlite::Result<String> {
    node.map_or(Ok(String::new()), |node| {
        serde_json::to_string(&node)
            .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))
    })
}

#[cfg(feature = "runtime")]
fn view_error(error: impl std::fmt::Display) -> ItemsError {
    ItemsError::View(error.to_string())
}

/// The v1 parent for a graph parent: v1 files under a parent it shows, and
/// at the outline root otherwise.
fn v1_parent_for(v1: &dyn V1Outline, parent: Parent) -> Result<Option<NodeId>, ItemsError> {
    Ok(match parent {
        Parent::Root => None,
        Parent::Item(node) if v1.v1_parent(node)?.is_some() => Some(node),
        Parent::Item(_) => None,
    })
}

/// Where Go back shows a placement, so its order agrees with the graph's
/// among the notes v1 shows.
struct V1Target {
    place: Place,
    /// v1's `after: None` appends where the graph's means first. To put a
    /// note first, v1 places it after the first note shown and then moves
    /// that note after it.
    displaced: Option<NodeId>,
}

/// The v1 place for `node` at a graph `position`: after the nearest earlier
/// graph sibling that v1 shows under the same parent, or first when there is
/// none. A parent that v1 hides files the note at the end of the root, as
/// before.
fn v1_target(
    graph: &ItemGraph,
    v1: &dyn V1Outline,
    position: &Position,
    node: NodeId,
    moving: Option<PlacementId>,
) -> Result<V1Target, ItemsError> {
    if let Parent::Item(parent) = position.parent
        && v1.v1_parent(parent)?.is_none()
    {
        return Ok(V1Target {
            place: Place::default(),
            displaced: None,
        });
    }
    let parent = v1_parent_for(v1, position.parent)?;
    let shown: Vec<NodeId> = v1
        .v1_children(parent)?
        .into_iter()
        .filter(|child| *child != node)
        .collect();
    let shown_set: BTreeSet<NodeId> = shown.iter().copied().collect();
    let siblings: Vec<PlacementId> = graph
        .children(position.parent)
        .into_iter()
        .map(|placement| placement.id)
        .filter(|id| Some(*id) != moving)
        .collect();
    let earlier = match position.after {
        None => 0,
        Some(anchor) => siblings
            .iter()
            .position(|id| *id == anchor)
            .map_or(siblings.len(), |index| index + 1),
    };
    let anchor = siblings[..earlier].iter().rev().find_map(|id| match id {
        PlacementId::Legacy(sibling) if *sibling != node && shown_set.contains(sibling) => {
            Some(*sibling)
        }
        _ => None,
    });
    Ok(match (anchor, shown.first()) {
        (Some(anchor), _) => V1Target {
            place: Place {
                parent,
                after: Some(anchor),
            },
            displaced: None,
        },
        (None, None) => V1Target {
            place: Place {
                parent,
                after: None,
            },
            displaced: None,
        },
        (None, Some(&first)) => V1Target {
            place: Place {
                parent,
                after: Some(first),
            },
            displaced: Some(first),
        },
    })
}

/// After a canonical create appended at `created_at`, after `last_shown`,
/// add the compatibility-only moves that give Go back the graph's order.
/// The graph ignores them.
fn push_v1_order(
    builder: &mut LegacyBuilder,
    node: NodeId,
    created_at: Place,
    last_shown: Option<NodeId>,
    target: V1Target,
) -> Result<(), GraphError> {
    let appended = target.displaced.is_none()
        && target.place.parent == created_at.parent
        && target.place.after == last_shown;
    if !appended {
        builder.push(
            Change::Move {
                node,
                place: target.place,
            },
            LegacyRole::CompatibilityOnly,
            &[],
        )?;
    }
    if let Some(first) = target.displaced {
        builder.push(
            Change::Move {
                node: first,
                place: Place {
                    parent: target.place.parent,
                    after: Some(node),
                },
            },
            LegacyRole::CompatibilityOnly,
            &[],
        )?;
    }
    Ok(())
}

/// Mirror a graph move of a legacy placement into v1 when the old forest can
/// show it, in the graph's order. Replay applies the graph move once and
/// skips these members.
fn mirror_v1_move(
    graph: &ItemGraph,
    v1: &dyn V1Outline,
    builder: &mut LegacyBuilder,
    id: PlacementId,
    position: &Position,
) -> Result<(), ItemsError> {
    let PlacementId::Legacy(node) = id else {
        return Ok(());
    };
    if v1.v1_parent(node)?.is_none() || !can_move_in_v1(v1, node, position.parent)? {
        return Ok(());
    }
    let target = v1_target(graph, v1, position, node, Some(id))?;
    builder.push(
        Change::Move {
            node,
            place: target.place,
        },
        LegacyRole::Mirror,
        &[],
    )?;
    if let Some(first) = target.displaced {
        builder.push(
            Change::Move {
                node: first,
                place: Place {
                    parent: target.place.parent,
                    after: Some(node),
                },
            },
            LegacyRole::CompatibilityOnly,
            &[],
        )?;
    }
    Ok(())
}

fn can_move_in_v1(v1: &dyn V1Outline, node: NodeId, parent: Parent) -> Result<bool, ItemsError> {
    let Parent::Item(mut ancestor) = parent else {
        return Ok(true);
    };
    if v1.v1_parent(ancestor)?.is_none() {
        return Ok(false);
    }
    loop {
        if ancestor == node {
            return Ok(false);
        }
        let Some(Some(next)) = v1.v1_parent(ancestor)? else {
            return Ok(true);
        };
        ancestor = next;
    }
}

/// True when another member of the v1 deletion `v1_deletion` would stay
/// deleted by `deletion` after restoring `id`.
fn restore_leaves_members_deleted(
    graph: &ItemGraph,
    history: &History,
    v1_deletion: OpId,
    id: NodeId,
    deletion: OperationId,
) -> bool {
    let Some(Change::Delete { members }) = history.legacy.get(&v1_deletion).map(Edit::content)
    else {
        return false;
    };
    members
        .iter()
        .any(|&member| member != id && graph.active_item_deletions(member).contains(&deletion))
}

fn legacy_deletion_for(history: &History, deletion: OperationId) -> Option<OpId> {
    match deletion {
        OperationId::Legacy(op) => history
            .legacy
            .get(&op)
            .is_some_and(|edit| matches!(edit.change, Change::Delete { .. }))
            .then_some(op),
        OperationId::Graph(cmd_id) => history.commands.get(&cmd_id).and_then(|cmd| {
            cmd.legacy
                .iter()
                .rev()
                .find(|member| {
                    member.role == LegacyRole::Mirror
                        && history
                            .legacy
                            .get(&member.id)
                            .is_some_and(|edit| matches!(edit.change, Change::Delete { .. }))
                })
                .map(|member| member.id)
        }),
    }
}

struct LegacyBuilder {
    device: u64,
    next_clock: u64,
    next_deps: BTreeSet<OpId>,
    edits: Vec<Edit>,
    members: Vec<LegacyMember>,
}

impl LegacyBuilder {
    fn empty() -> Self {
        Self {
            device: 0,
            next_clock: 0,
            next_deps: BTreeSet::new(),
            edits: Vec::new(),
            members: Vec::new(),
        }
    }

    fn new(history: &History, device: u64) -> Result<Self, GraphError> {
        let (first, deps) = history.next_legacy(device)?;
        Ok(Self {
            device,
            next_clock: first.clock,
            next_deps: deps,
            edits: Vec::new(),
            members: Vec::new(),
        })
    }

    fn push(
        &mut self,
        change: Change,
        role: LegacyRole,
        extra_deps: &[OpId],
    ) -> Result<Edit, GraphError> {
        let id = OpId {
            clock: self.next_clock,
            device: self.device,
        };
        self.next_clock = self
            .next_clock
            .checked_add(1)
            .ok_or(GraphError::ClockExhausted)?;
        let mut dependencies = std::mem::take(&mut self.next_deps);
        dependencies.extend(extra_deps.iter().copied());
        let edit = Edit {
            id,
            dependencies,
            change,
        };
        self.next_deps = [id].into_iter().collect();
        self.edits.push(edit.clone());
        self.members.push(LegacyMember { id, role });
        Ok(edit)
    }
}

fn allocate_graph_id(
    history: &History,
    device: u64,
    members: &[LegacyMember],
) -> Result<(GraphOpId, BTreeSet<OperationId>), GraphError> {
    let (mut id, dependencies) = history.next_graph(device)?;
    if let Some(last) = members.last() {
        let above_last = last
            .id
            .clock
            .checked_add(1)
            .ok_or(GraphError::ClockExhausted)?;
        id.clock = id.clock.max(above_last);
    }
    Ok((id, dependencies))
}

fn finish_command(
    history: &History,
    library: LibraryId,
    device: u64,
    legacy_builder: LegacyBuilder,
    commands: Vec<PlacementCommand>,
) -> Result<(Command, Vec<Edit>), ItemsError> {
    if let Some(existing) = history.library
        && existing != library
    {
        return Err(GraphError::WrongLibrary.into());
    }
    let (id, dependencies) = allocate_graph_id(history, device, &legacy_builder.members)?;
    let mut changes = Vec::with_capacity(commands.len());
    for command in commands {
        changes.push(Subchange::encode(Domain::Items, PAYLOAD_VERSION, &command)?);
    }
    let command = Command {
        version: ENVELOPE_VERSION,
        library,
        id,
        dependencies,
        changes,
        legacy: legacy_builder.members,
    };
    Ok((command, legacy_builder.edits))
}
