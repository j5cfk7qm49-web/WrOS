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
    ensure_live_parent(&graph, parent)?;
    let plan = graph.plan_position(parent, after, None);
    let v1 = history.v1_snapshot()?;
    let legacy_place = v1_place_for(&v1, &plan.position, None);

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
    ensure_live_item(&graph, child)?;
    ensure_live_parent(&graph, parent)?;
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
    if after == Some(id) {
        return Err(ItemsError::SelfAnchor(id));
    }
    let graph = ItemGraph::replay(history)?;
    let placement = graph
        .placement(id)
        .filter(|p| p.lifecycle == Lifecycle::Live)
        .ok_or(ItemsError::PlacementUnavailable(id))?;
    let child = placement.child;
    ensure_live_parent(&graph, parent)?;
    if graph.would_cycle(child, parent, Some(id)) {
        return Err(ItemsError::WouldCycle {
            placement: id,
            child,
            parent,
        });
    }
    let plan = graph.plan_position(parent, after, Some(id));

    let mut legacy_builder = LegacyBuilder::new(history, device)?;
    if let PlacementId::Legacy(node) = id {
        let v1 = history.v1_snapshot()?;
        if v1.is_visible(node) && can_move_in_v1(&v1, node, plan.position.parent) {
            let legacy_place = v1_place_for(&v1, &plan.position, Some(node));
            legacy_builder.push(
                Change::Move {
                    node,
                    place: legacy_place,
                },
                LegacyRole::Mirror,
                &[],
            )?;
        }
    }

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
    ensure_live_item(&graph, node)?;

    let mut legacy_builder = LegacyBuilder::new(history, device)?;
    let v1 = history.v1_snapshot()?;
    if v1.is_visible(node) {
        for child in v1.children(Some(node)) {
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
    if let Some((parent, after)) = new_destination {
        if after == Some(id) {
            return Err(ItemsError::SelfAnchor(id));
        }
        ensure_live_parent(&graph, parent)?;
        if graph.would_cycle(child, parent, Some(id)) {
            return Err(ItemsError::WouldCycle {
                placement: id,
                child,
                parent,
            });
        }
        let plan = graph.plan_position(parent, after, Some(id));
        stale_anchor = plan.stale_anchor;
        changes.push(PlacementCommand::Move {
            id,
            position: plan.position,
        });
    }

    let (command, legacy) =
        finish_command(history, library, device, LegacyBuilder::empty(), changes)?;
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
    if !graph.active_item_deletions(id).contains(&deletion) {
        return Err(ItemsError::DeletionNotActive { item: id, deletion });
    }

    let mut legacy_builder = LegacyBuilder::new(history, device)?;
    if let Some(v1_deletion) = legacy_deletion_for(history, deletion) {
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

fn v1_place_for(v1: &Snapshot, position: &Position, moving: Option<NodeId>) -> Place {
    let parent = match position.parent {
        Parent::Root => None,
        Parent::Item(node) if v1.is_visible(node) => Some(node),
        Parent::Item(_) => None,
    };
    let after = match position.after {
        Some(PlacementId::Legacy(anchor))
            if Some(anchor) != moving && v1.children(parent).contains(&anchor) =>
        {
            Some(anchor)
        }
        _ => None,
    };
    Place { parent, after }
}

fn can_move_in_v1(v1: &Snapshot, node: NodeId, parent: Parent) -> bool {
    let Parent::Item(mut ancestor) = parent else {
        return true;
    };
    if !v1.is_visible(ancestor) {
        return false;
    }
    loop {
        if ancestor == node {
            return false;
        }
        let Some(next) = v1.parent(ancestor) else {
            return true;
        };
        ancestor = next;
    }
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
