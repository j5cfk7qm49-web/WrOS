//! Deterministic replay of items, placements, lifecycles, conflicts, Unfiled,
//! restore and Undo over `publication::History`.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::ops::Bound;

use thiserror::Error;

use crate::graph::publication::{Domain, GraphError, History, LegacyRole};
use crate::graph::query::CancelHandle;
use crate::graph::step::StepStatus;
use crate::graph::{GraphOpId, Lifecycle, NotBuiltYet, OperationId, Version};
use crate::model::{Change, ModelError, NodeId, OpId, Place};

use super::order::{PositionPlan, plan_position};
use super::{
    Item, ItemStatus, OrderKey, PAYLOAD_VERSION, Parent, Placement, PlacementCommand, PlacementId,
    PlacementReplay, Position, Route, TextToken,
};

#[derive(Debug, Error)]
pub enum ItemsError {
    #[error(transparent)]
    NotBuiltYet(#[from] NotBuiltYet),
    #[error(transparent)]
    Graph(#[from] GraphError),
    #[error("Brain legacy model error: {0:?}")]
    Model(ModelError),
    #[error("Item {0:?} was not found or is not live")]
    ItemUnavailable(NodeId),
    #[error("Placement {0:?} was not found or is not live")]
    PlacementUnavailable(PlacementId),
    #[error("Parent {0:?} is not live")]
    ParentUnavailable(Parent),
    #[error("Placement {placement:?} of {child:?} under {parent:?} would create a cycle")]
    WouldCycle {
        placement: PlacementId,
        child: NodeId,
        parent: Parent,
    },
    #[error("Invalid order key")]
    InvalidOrderKey,
    #[error("Placement {0:?} cannot be anchored after itself")]
    SelfAnchor(PlacementId),
    #[error("Operation {0:?} cannot be undone by device {1}")]
    InvalidUndo(OperationId, u64),
    #[error("No active deletion {deletion:?} for item {item:?}")]
    DeletionNotActive { item: NodeId, deletion: OperationId },
    #[error("No active removal {removal:?} for placement {placement:?}")]
    RemovalNotActive {
        placement: PlacementId,
        removal: OperationId,
    },
    #[error("Brain outline view error: {0}")]
    View(String),
}

/// Why a causally maximal placement candidate could not be admitted as the
/// active position of its placement.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum PlacementConflictReason {
    /// Another causally maximal candidate won for the same placement.
    CompetingMove,
    /// Admitting this candidate would introduce a cycle or self-placement.
    Cycle,
    /// The destination parent item is deleted.
    DeletedParent { parent: NodeId },
    /// The destination parent item does not exist or is not live.
    MissingParent { parent: NodeId },
    /// A move was concurrent with removal (or undone creation) of the same placement.
    ConcurrentMoveWithRemoval { removal: OperationId },
    /// A placement or move was concurrent with global deletion of its child item.
    DeletedItem { deletion: OperationId },
}

/// A preserved, non-admitted placement candidate kept for conflict review and
/// explicit recovery.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlacementConflict {
    pub placement: PlacementId,
    pub child: NodeId,
    pub origin: OperationId,
    pub destination: Position,
    pub reason: PlacementConflictReason,
}

/// A text edit concurrent with an active global item deletion. The deletion
/// still controls visibility while the edit remains preserved for comparison
/// and explicit restore.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ItemConflict {
    pub item: NodeId,
    pub deletion: OperationId,
    pub edit: OperationId,
}

/// Preview of editing or removing a placement inside a parent's child list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SharedParentPreview {
    pub parent: Parent,
    pub shared: bool,
    pub parent_routes: Vec<Route>,
}

/// Result of refreshing a cursor route against the current replayed graph.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RouteRefresh {
    pub valid: bool,
    pub surviving_ancestor: Route,
    pub item_routes: Vec<Route>,
}

/// Deterministic reference projection of items, placements, lifecycles,
/// Unfiled roots, aliases, and placement/item conflicts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ItemGraph {
    items: BTreeMap<NodeId, Item>,
    placements: BTreeMap<PlacementId, Placement>,
    admitted: BTreeMap<PlacementId, Position>,
    children_by_parent: BTreeMap<Parent, Vec<PlacementId>>,
    placements_by_item: BTreeMap<NodeId, Vec<PlacementId>>,
    aliases: BTreeMap<NodeId, NodeId>,
    active_item_deletions: BTreeMap<NodeId, BTreeSet<OperationId>>,
    active_placement_removals: BTreeMap<PlacementId, BTreeSet<OperationId>>,
    explicitly_removed: BTreeSet<PlacementId>,
    reachable_from_root: BTreeSet<NodeId>,
    unfiled_roots: Vec<NodeId>,
    pending_items: BTreeSet<NodeId>,
    placement_conflicts: Vec<PlacementConflict>,
    item_conflicts: Vec<ItemConflict>,
    undone: BTreeSet<OperationId>,
}

impl From<ModelError> for ItemsError {
    fn from(err: ModelError) -> Self {
        Self::Model(err)
    }
}

thread_local! {
    static FULL_REPLAYS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// Placements visited while listing or counting routes. Tests use it to
    /// check that route work stays bounded.
    static ROUTE_VISITS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

impl ItemGraph {
    /// How many full replays this thread has run. Tests use it to check that
    /// a command applies its delta instead of replaying the whole history.
    #[doc(hidden)]
    pub fn full_replays_on_this_thread() -> u64 {
        FULL_REPLAYS.with(std::cell::Cell::get)
    }

    /// How many placements this thread has visited while listing or counting
    /// routes. Tests use it to check that route work stays bounded.
    #[doc(hidden)]
    pub fn route_visits_on_this_thread() -> u64 {
        ROUTE_VISITS.with(std::cell::Cell::get)
    }

    /// Replay the full `publication::History` into a deterministic `ItemGraph`.
    pub fn replay(history: &History) -> Result<Self, ItemsError> {
        FULL_REPLAYS.with(|count| count.set(count.get() + 1));
        let mut decoded_commands: BTreeMap<GraphOpId, Vec<PlacementCommand>> = BTreeMap::new();
        for (&cmd_id, command) in &history.commands {
            if history.graph_pending.contains(&cmd_id) {
                continue;
            }
            let mut decoded = Vec::new();
            for subchange in &command.changes {
                if subchange.domain == Domain::Items {
                    decoded.push(
                        subchange.decode::<PlacementCommand>(Domain::Items, PAYLOAD_VERSION)?,
                    );
                }
            }
            decoded_commands.insert(cmd_id, decoded);
        }

        let causal = CausalGraph { history };

        // Determine which legacy edits are applicable to canonical graph replay.
        // Mirror and CompatibilityOnly members repeat or adapt graph actions for
        // Go back and must not be applied a second time.
        let mut applicable_legacy: BTreeSet<OpId> = BTreeSet::new();
        let mut canonical_members_by_cmd: BTreeMap<GraphOpId, Vec<OpId>> = BTreeMap::new();
        let mut pending_items: BTreeSet<NodeId> = BTreeSet::new();

        for (&edit_id, edit) in &history.legacy {
            if history.legacy_pending.contains(&edit_id) {
                collect_pending_items(edit_id, edit.content(), &mut pending_items);
                continue;
            }
            match history.members.get(&edit_id) {
                None => {
                    applicable_legacy.insert(edit_id);
                }
                Some(&(cmd_id, LegacyRole::Canonical)) => {
                    if history.graph_pending.contains(&cmd_id) {
                        collect_pending_items(edit_id, edit.content(), &mut pending_items);
                    } else {
                        applicable_legacy.insert(edit_id);
                        canonical_members_by_cmd
                            .entry(cmd_id)
                            .or_default()
                            .push(edit_id);
                    }
                }
                Some(&(_, LegacyRole::Mirror | LegacyRole::CompatibilityOnly)) => {}
            }
        }

        // Track legacy placements whose initial position is supplied by a graph
        // PlacementCommand in the same command as their Canonical v1 creation.
        let mut canonical_overridden_placements: BTreeSet<(GraphOpId, PlacementId)> =
            BTreeSet::new();
        for (&cmd_id, commands) in &decoded_commands {
            for command in commands {
                match command {
                    PlacementCommand::Place(placement) => {
                        canonical_overridden_placements.insert((cmd_id, placement.id));
                    }
                    PlacementCommand::Move { id, .. } => {
                        canonical_overridden_placements.insert((cmd_id, *id));
                    }
                    _ => {}
                }
            }
        }

        // Collect all ready operations and resolve Undo and Restore backwards in
        // descending OperationId order so undoing an Undo restores its target.
        let mut all_ready_ops: BTreeSet<OperationId> = BTreeSet::new();
        for &edit_id in &applicable_legacy {
            all_ready_ops.insert(OperationId::Legacy(edit_id));
        }
        for &cmd_id in decoded_commands.keys() {
            all_ready_ops.insert(OperationId::Graph(cmd_id));
        }

        let mut undone: BTreeSet<OperationId> = BTreeSet::new();
        let mut undone_by: BTreeMap<OperationId, OperationId> = BTreeMap::new();
        let mut restored_v1_deletions: BTreeSet<OpId> = BTreeSet::new();
        let mut restored_item_deletions: BTreeSet<(NodeId, OperationId)> = BTreeSet::new();
        let mut restored_placement_removals: BTreeSet<(PlacementId, OperationId)> = BTreeSet::new();

        for &op in all_ready_ops.iter().rev() {
            if undone.contains(&op) {
                continue;
            }
            match op {
                OperationId::Legacy(edit_id) => {
                    if let Some(edit) = history.legacy.get(&edit_id) {
                        match edit.change {
                            Change::Undo { target } => {
                                let target_op = OperationId::Legacy(target);
                                if causal.depends_on(op, target_op)
                                    && edit_id.device == target.device
                                {
                                    undone.insert(target_op);
                                    undone_by.entry(target_op).or_insert(op);
                                }
                            }
                            Change::Restore { deletion }
                                if causal.depends_on(op, OperationId::Legacy(deletion)) =>
                            {
                                restored_v1_deletions.insert(deletion);
                            }
                            _ => {}
                        }
                    }
                }
                OperationId::Graph(cmd_id) => {
                    if let Some(commands) = decoded_commands.get(&cmd_id) {
                        for command in commands {
                            match command {
                                PlacementCommand::Undo(target) => {
                                    if causal.depends_on(op, *target)
                                        && cmd_id.device == op_device(*target)
                                    {
                                        undone.insert(*target);
                                        undone_by.entry(*target).or_insert(op);
                                        // Undoing a graph command also undoes its canonical
                                        // v1 members so they do not apply separately.
                                        if let OperationId::Graph(target_cmd) = *target
                                            && let Some(members) =
                                                canonical_members_by_cmd.get(&target_cmd)
                                        {
                                            for &member_id in members {
                                                let member_op = OperationId::Legacy(member_id);
                                                undone.insert(member_op);
                                                undone_by.entry(member_op).or_insert(op);
                                            }
                                        }
                                    }
                                }
                                PlacementCommand::RestoreItem { id, deletion }
                                    if causal.depends_on(op, *deletion) =>
                                {
                                    restored_item_deletions.insert((*id, *deletion));
                                }
                                PlacementCommand::RestorePlacement { id, removal }
                                    if causal.depends_on(op, *removal) =>
                                {
                                    restored_placement_removals.insert((*id, *removal));
                                }
                                _ => {}
                            }
                        }
                    }
                }
            }
        }

        // Active (non-undone, non-restored) item deletions.
        let mut active_item_deletions: BTreeMap<NodeId, BTreeSet<OperationId>> = BTreeMap::new();
        for &edit_id in &applicable_legacy {
            let op = OperationId::Legacy(edit_id);
            if undone.contains(&op) || restored_v1_deletions.contains(&edit_id) {
                continue;
            }
            if let Some(edit) = history.legacy.get(&edit_id)
                && let Change::Delete { members } = &edit.change
            {
                for &member in members {
                    if !restored_item_deletions.contains(&(member, op)) {
                        active_item_deletions.entry(member).or_default().insert(op);
                    }
                }
            }
        }
        for (&cmd_id, commands) in &decoded_commands {
            let op = OperationId::Graph(cmd_id);
            if undone.contains(&op) {
                continue;
            }
            for command in commands {
                if let PlacementCommand::DeleteItem(node) = command
                    && !restored_item_deletions.contains(&(*node, op))
                {
                    active_item_deletions.entry(*node).or_default().insert(op);
                }
            }
        }

        // Detect mirrored or compatibility-only v1 reorders (as RC35 "Go back"
        // sees them). When none exist, plain v1 replay keeps its exact v1 order
        // keys. When any exist, plain v1 inserts/moves with an `after` anchor
        // that were not already part of the pre-reorder v1 prefix are
        // translated against the Go-back forest so they keep the place Go back
        // showed without renumbering earlier v1 siblings.
        let (go_back_undone, go_back_restored) = go_back_undo_and_restore(history);
        let mirrored_reorder_cmds: BTreeSet<GraphOpId> = history
            .legacy
            .iter()
            .filter(|&(&edit_id, edit)| {
                !history.legacy_pending.contains(&edit_id)
                    && !go_back_undone.contains(&edit_id)
                    && matches!(edit.content(), Change::Move { .. })
            })
            .filter_map(|(&edit_id, _)| match history.members.get(&edit_id) {
                Some(&(cmd_id, LegacyRole::Mirror | LegacyRole::CompatibilityOnly))
                    if !history.graph_pending.contains(&cmd_id)
                        && !undone.contains(&OperationId::Graph(cmd_id)) =>
                {
                    Some(cmd_id)
                }
                _ => None,
            })
            .collect();
        let minimal_reorders: Vec<GraphOpId> = mirrored_reorder_cmds
            .iter()
            .copied()
            .filter(|&cmd_id| {
                !mirrored_reorder_cmds.iter().any(|&other| {
                    other != cmd_id
                        && causal.depends_on(OperationId::Graph(cmd_id), OperationId::Graph(other))
                })
            })
            .collect();
        let mut translated_edits: BTreeSet<OpId> = BTreeSet::new();
        if !minimal_reorders.is_empty() {
            for &edit_id in &applicable_legacy {
                if history.members.contains_key(&edit_id)
                    || undone.contains(&OperationId::Legacy(edit_id))
                {
                    continue;
                }
                let Some(edit) = history.legacy.get(&edit_id) else {
                    continue;
                };
                let has_after_anchor = match edit.content() {
                    Change::Create { place, .. }
                    | Change::CreateWork { place, .. }
                    | Change::CreateWithText { place, .. }
                    | Change::Move { place, .. } => place.after.is_some(),
                    Change::Split { .. } => true,
                    _ => false,
                };
                if has_after_anchor
                    && !minimal_reorders.iter().any(|&cmd| {
                        causal.depends_on(OperationId::Graph(cmd), OperationId::Legacy(edit_id))
                    })
                {
                    translated_edits.insert(edit_id);
                }
            }
        }

        // Replay applicable v1 operations for items, body tokens, aliases, and
        // legacy placement position candidates.
        let mut v1 = V1Replay::default();
        let mut text_edits_per_item: BTreeMap<NodeId, Vec<OperationId>> = BTreeMap::new();

        for &edit_id in &applicable_legacy {
            let Some(edit) = history.legacy.get(&edit_id) else {
                continue;
            };
            let op = OperationId::Legacy(edit_id);
            let active = !undone.contains(&op);
            let skip_order = translated_edits.contains(&edit_id);
            let owner_cmd = history
                .members
                .get(&edit_id)
                .filter(|(_, role)| *role == LegacyRole::Canonical)
                .map(|(cmd_id, _)| *cmd_id);

            let blocked = |node: NodeId| {
                active_item_deletions
                    .get(&node)
                    .is_some_and(|dels| dels.iter().any(|&del_op| !causal.depends_on(del_op, op)))
            };

            let content = edit.content();
            match content {
                Change::Create { node, place } => {
                    let suppress_position = owner_cmd.is_some_and(|cmd_id| {
                        canonical_overridden_placements
                            .contains(&(cmd_id, PlacementId::Legacy(*node)))
                    });
                    v1.create(op, *node, *place, active, suppress_position, skip_order);
                }
                Change::CreateWork { place, edition } => {
                    let node = NodeId::Note(edit_id);
                    let suppress_position = owner_cmd.is_some_and(|cmd_id| {
                        canonical_overridden_placements
                            .contains(&(cmd_id, PlacementId::Legacy(node)))
                    });
                    v1.create(op, node, *place, active, suppress_position, skip_order);
                    v1.insert_text(edit_id, node, None, edition.title().to_owned(), active);
                }
                Change::CreateWithText { place, text, .. } => {
                    let node = NodeId::Note(edit_id);
                    let suppress_position = owner_cmd.is_some_and(|cmd_id| {
                        canonical_overridden_placements
                            .contains(&(cmd_id, PlacementId::Legacy(node)))
                    });
                    v1.create(op, node, *place, active, suppress_position, skip_order);
                    v1.insert_text(edit_id, node, None, text.clone(), active);
                }
                Change::InsertText { node, after, text } => {
                    let owner = v1.insert_text(edit_id, *node, *after, text.clone(), active);
                    if active {
                        text_edits_per_item.entry(owner).or_default().push(op);
                    }
                }
                Change::Split { right, .. } if !active => {
                    v1.nodes.entry(*right).or_default();
                }
                _ if !active => {}
                Change::Move { node, place } => {
                    v1.move_node_op(op, *node, *place, skip_order);
                }
                Change::Split { at, right } => {
                    if let Some(owner) = v1.tokens.get(at).map(|token| token.owner)
                        && !blocked(owner)
                    {
                        v1.split(op, owner, *at, *right, skip_order);
                    } else {
                        v1.nodes.entry(*right).or_default();
                    }
                }
                Change::Join { left, right } => {
                    let owner = v1.resolve(*left);
                    if !blocked(owner) && !blocked(*right) {
                        v1.join(op, owner, *right);
                    }
                }
                Change::EditText { token, text } => {
                    if let Some(tok) = v1.tokens.get_mut(token) {
                        tok.assign(&causal, op, text.clone());
                        text_edits_per_item.entry(tok.owner).or_default().push(op);
                    }
                }
                _ => {}
            }
        }

        let translated_orders = if translated_edits.is_empty() {
            BTreeMap::new()
        } else {
            translate_v1_positions_against_go_back(
                history,
                &causal,
                &decoded_commands,
                &undone,
                &go_back_undone,
                &go_back_restored,
                &translated_edits,
                &v1,
            )
        };

        // Convert v1 position events into deterministic position candidates.
        let mut placement_children: BTreeMap<PlacementId, NodeId> = BTreeMap::new();
        let mut placement_created_by: BTreeMap<PlacementId, OperationId> = BTreeMap::new();
        let mut position_candidates: BTreeMap<PlacementId, Vec<(OperationId, Position)>> =
            BTreeMap::new();

        for event in &v1.position_events {
            let placement_id = PlacementId::Legacy(event.node);
            placement_children.entry(placement_id).or_insert(event.node);
            placement_created_by.entry(placement_id).or_insert(event.op);
            let order = translated_orders
                .get(&(event.op, event.node))
                .cloned()
                .unwrap_or_else(|| v1.order_key_for(event.parent, event.node, event.op));
            let parent = event.parent.map_or(Parent::Root, Parent::Item);
            let after = event.after.map(PlacementId::Legacy);
            position_candidates.entry(placement_id).or_default().push((
                event.op,
                Position {
                    parent,
                    after,
                    order,
                },
            ));
        }

        // Collect graph placement commands (Place, Move, Remove).
        let mut active_placement_removals: BTreeMap<PlacementId, BTreeSet<OperationId>> =
            BTreeMap::new();
        let mut undone_creations: BTreeMap<PlacementId, OperationId> = BTreeMap::new();

        for (&cmd_id, commands) in &decoded_commands {
            let op = OperationId::Graph(cmd_id);
            let is_undone = undone.contains(&op);
            for command in commands {
                match command {
                    PlacementCommand::Place(placement) => {
                        placement_children
                            .entry(placement.id)
                            .or_insert(placement.child);
                        placement_created_by.entry(placement.id).or_insert(op);
                        if is_undone {
                            let undo_op = undone_by.get(&op).copied().unwrap_or(op);
                            undone_creations.insert(placement.id, undo_op);
                        } else {
                            position_candidates
                                .entry(placement.id)
                                .or_default()
                                .push((op, placement.position.clone()));
                        }
                    }
                    PlacementCommand::Move { id, position } => {
                        if !is_undone {
                            if let PlacementId::Legacy(node) = *id {
                                placement_children.entry(*id).or_insert(node);
                            }
                            position_candidates
                                .entry(*id)
                                .or_default()
                                .push((op, position.clone()));
                        }
                    }
                    PlacementCommand::Remove(id)
                        if !is_undone && !restored_placement_removals.contains(&(*id, op)) =>
                    {
                        active_placement_removals.entry(*id).or_default().insert(op);
                    }
                    _ => {}
                }
            }
        }

        // Build Item records.
        let mut items: BTreeMap<NodeId, Item> = BTreeMap::new();
        for (&id, note) in &v1.nodes {
            if note.created || !note.text.is_empty() {
                let is_live = note.created
                    && !active_item_deletions.contains_key(&id)
                    && !v1.aliases.contains_key(&id);
                let tokens: Vec<TextToken> = note
                    .text
                    .iter()
                    .filter_map(|token_id| {
                        let tok = v1.tokens.get(token_id)?;
                        Some(TextToken {
                            id: *token_id,
                            present: tok.present,
                            alternatives: tok
                                .text
                                .iter()
                                .map(|(origin, value)| Version {
                                    origin: *origin,
                                    value: value.clone(),
                                })
                                .collect(),
                        })
                    })
                    .collect();
                let body: String = tokens
                    .iter()
                    .filter(|token| token.present)
                    .filter_map(|token| token.alternatives.last().map(|v| v.value.as_str()))
                    .collect();
                items.insert(
                    id,
                    Item {
                        id,
                        lifecycle: if is_live {
                            Lifecycle::Live
                        } else {
                            Lifecycle::Removed
                        },
                        body,
                        tokens,
                    },
                );
            }
        }

        let is_live_item = |node: NodeId| -> bool {
            items
                .get(&node)
                .is_some_and(|item| item.lifecycle == Lifecycle::Live)
        };

        // Partition placements into explicitly removed, hidden by item deletion,
        // and eligible for deterministic DAG admission.
        let mut explicitly_removed: BTreeSet<PlacementId> = BTreeSet::new();
        let mut eligible_candidates: Vec<(OperationId, PlacementId, NodeId, Position)> = Vec::new();
        let mut latest_known_position: BTreeMap<PlacementId, Position> = BTreeMap::new();
        let mut placement_conflicts: Vec<PlacementConflict> = Vec::new();

        for (&placement_id, &child) in &placement_children {
            let candidates = position_candidates
                .get(&placement_id)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let maximal = maximal_candidates(&causal, candidates);
            if let Some((_, last_pos)) = maximal.last().or_else(|| candidates.last()) {
                latest_known_position.insert(placement_id, last_pos.clone());
            }

            let active_removals = active_placement_removals.get(&placement_id);
            let undone_creation = undone_creations.get(&placement_id).copied();

            if active_removals.is_some_and(|rems| !rems.is_empty()) || undone_creation.is_some() {
                explicitly_removed.insert(placement_id);
                // Any causally maximal move not observed by an active removal
                // (or undone creation) stays recoverable as a placement conflict.
                let created_by = placement_created_by.get(&placement_id).copied();
                for (cand_op, cand_pos) in maximal {
                    if let Some(rems) = active_removals {
                        for &rem_op in rems {
                            if !causal.depends_on(rem_op, cand_op) && Some(cand_op) != created_by {
                                placement_conflicts.push(PlacementConflict {
                                    placement: placement_id,
                                    child,
                                    origin: cand_op,
                                    destination: cand_pos.clone(),
                                    reason: PlacementConflictReason::ConcurrentMoveWithRemoval {
                                        removal: rem_op,
                                    },
                                });
                            }
                        }
                    } else if let Some(undo_op) = undone_creation
                        && !causal.depends_on(undo_op, cand_op)
                    {
                        placement_conflicts.push(PlacementConflict {
                            placement: placement_id,
                            child,
                            origin: cand_op,
                            destination: cand_pos,
                            reason: PlacementConflictReason::ConcurrentMoveWithRemoval {
                                removal: undo_op,
                            },
                        });
                    }
                }
                continue;
            }

            if let Some(dels) = active_item_deletions.get(&child) {
                // Global deletion controls visibility. Keep concurrent placement
                // or move proposals as conflicts for Deleted items review.
                for (cand_op, cand_pos) in maximal {
                    for &del_op in dels {
                        if !causal.depends_on(del_op, cand_op) {
                            placement_conflicts.push(PlacementConflict {
                                placement: placement_id,
                                child,
                                origin: cand_op,
                                destination: cand_pos.clone(),
                                reason: PlacementConflictReason::DeletedItem { deletion: del_op },
                            });
                        }
                    }
                }
                continue;
            }

            if !is_live_item(child) {
                continue;
            }

            for (cand_op, cand_pos) in maximal {
                eligible_candidates.push((cand_op, placement_id, child, cand_pos));
            }
        }

        // Visit causally maximal position candidates in descending
        // (OperationId, PlacementId) order and admit the first valid, acyclic
        // candidate per placement.
        eligible_candidates.sort_by_key(|a| std::cmp::Reverse((a.0, a.1)));

        let mut admitted: BTreeMap<PlacementId, Position> = BTreeMap::new();
        let mut admitted_dag: BTreeMap<NodeId, BTreeSet<NodeId>> = BTreeMap::new();

        for (origin, placement_id, child, position) in eligible_candidates {
            if admitted.contains_key(&placement_id) {
                placement_conflicts.push(PlacementConflict {
                    placement: placement_id,
                    child,
                    origin,
                    destination: position,
                    reason: PlacementConflictReason::CompetingMove,
                });
                continue;
            }
            if let Parent::Item(parent_id) = position.parent {
                if parent_id == child {
                    placement_conflicts.push(PlacementConflict {
                        placement: placement_id,
                        child,
                        origin,
                        destination: position,
                        reason: PlacementConflictReason::Cycle,
                    });
                    continue;
                }
                if active_item_deletions.contains_key(&parent_id) {
                    placement_conflicts.push(PlacementConflict {
                        placement: placement_id,
                        child,
                        origin,
                        destination: position,
                        reason: PlacementConflictReason::DeletedParent { parent: parent_id },
                    });
                    continue;
                }
                if !is_live_item(parent_id) {
                    placement_conflicts.push(PlacementConflict {
                        placement: placement_id,
                        child,
                        origin,
                        destination: position,
                        reason: PlacementConflictReason::MissingParent { parent: parent_id },
                    });
                    continue;
                }
                if dag_reaches(&admitted_dag, child, parent_id) {
                    placement_conflicts.push(PlacementConflict {
                        placement: placement_id,
                        child,
                        origin,
                        destination: position,
                        reason: PlacementConflictReason::Cycle,
                    });
                    continue;
                }
            }
            admitted.insert(placement_id, position.clone());
            if let Parent::Item(parent_id) = position.parent {
                admitted_dag.entry(parent_id).or_default().insert(child);
            }
        }

        // Build Placement map, parent child lists, and item placement index.
        let mut placements: BTreeMap<PlacementId, Placement> = BTreeMap::new();
        let mut children_by_parent: BTreeMap<Parent, Vec<PlacementId>> = BTreeMap::new();
        let mut placements_by_item: BTreeMap<NodeId, Vec<PlacementId>> = BTreeMap::new();

        for (&placement_id, &child) in &placement_children {
            if let Some(pos) = admitted.get(&placement_id) {
                placements.insert(
                    placement_id,
                    Placement {
                        id: placement_id,
                        child,
                        position: pos.clone(),
                        lifecycle: Lifecycle::Live,
                    },
                );
                children_by_parent
                    .entry(pos.parent)
                    .or_default()
                    .push(placement_id);
                placements_by_item
                    .entry(child)
                    .or_default()
                    .push(placement_id);
            } else if let Some(pos) = latest_known_position.get(&placement_id) {
                placements.insert(
                    placement_id,
                    Placement {
                        id: placement_id,
                        child,
                        position: pos.clone(),
                        lifecycle: Lifecycle::Removed,
                    },
                );
            }
        }

        for siblings in children_by_parent.values_mut() {
            siblings.sort_by(|a, b| {
                let pos_a = admitted.get(a);
                let pos_b = admitted.get(b);
                (pos_a.map(|p| &p.order), a).cmp(&(pos_b.map(|p| &p.order), b))
            });
        }
        for list in placements_by_item.values_mut() {
            list.sort();
        }

        // Compute reachability from Root and Unfiled roots.
        let mut reachable_from_root: BTreeSet<NodeId> = BTreeSet::new();
        let mut queue: VecDeque<Parent> = VecDeque::new();
        queue.push_back(Parent::Root);
        while let Some(parent) = queue.pop_front() {
            if let Some(children) = children_by_parent.get(&parent) {
                for &placement_id in children {
                    if let Some(placement) = placements.get(&placement_id)
                        && reachable_from_root.insert(placement.child)
                    {
                        queue.push_back(Parent::Item(placement.child));
                    }
                }
            }
        }

        let unfiled_roots: Vec<NodeId> = items
            .values()
            .filter(|item| {
                item.lifecycle == Lifecycle::Live
                    && placements_by_item.get(&item.id).is_none_or(Vec::is_empty)
            })
            .map(|item| item.id)
            .collect();

        // Record concurrent text edits against active global item deletions.
        let mut item_conflicts: Vec<ItemConflict> = Vec::new();
        for (&item_id, dels) in &active_item_deletions {
            if let Some(edits) = text_edits_per_item.get(&item_id) {
                for &edit_op in edits {
                    for &del_op in dels {
                        if !causal.depends_on(del_op, edit_op) {
                            item_conflicts.push(ItemConflict {
                                item: item_id,
                                deletion: del_op,
                                edit: edit_op,
                            });
                        }
                    }
                }
            }
        }

        // Deterministic sort for conflicts so convergence checks are exact.
        placement_conflicts.sort_by(|a, b| {
            (a.placement, a.origin, &a.reason).cmp(&(b.placement, b.origin, &b.reason))
        });
        item_conflicts.sort_by_key(|a| (a.item, a.deletion, a.edit));

        Ok(Self {
            items,
            placements,
            admitted,
            children_by_parent,
            placements_by_item,
            aliases: v1.aliases,
            active_item_deletions,
            active_placement_removals,
            explicitly_removed,
            reachable_from_root,
            unfiled_roots,
            pending_items,
            placement_conflicts,
            item_conflicts,
            undone,
        })
    }

    pub fn item(&self, id: NodeId) -> Option<&Item> {
        self.items.get(&id)
    }

    pub fn items(&self) -> &BTreeMap<NodeId, Item> {
        &self.items
    }

    pub fn status(&self, id: NodeId) -> ItemStatus {
        if self.active_item_deletions.contains_key(&id) || self.aliases.contains_key(&id) {
            return ItemStatus::Deleted;
        }
        if let Some(item) = self.items.get(&id)
            && item.lifecycle == Lifecycle::Live
        {
            if self.reachable_from_root.contains(&id) {
                return ItemStatus::Live;
            }
            return ItemStatus::Unfiled;
        }
        if self.pending_items.contains(&id) {
            return ItemStatus::Pending;
        }
        ItemStatus::Missing
    }

    pub fn placement(&self, id: PlacementId) -> Option<&Placement> {
        self.placements.get(&id)
    }

    pub fn placements(&self) -> &BTreeMap<PlacementId, Placement> {
        &self.placements
    }

    pub fn is_explicitly_removed(&self, id: PlacementId) -> bool {
        self.explicitly_removed.contains(&id)
    }

    pub fn active_item_deletions(&self, id: NodeId) -> Vec<OperationId> {
        self.active_item_deletions
            .get(&id)
            .map(|set| set.iter().copied().collect())
            .unwrap_or_default()
    }

    pub fn active_placement_removals(&self, id: PlacementId) -> Vec<OperationId> {
        self.active_placement_removals
            .get(&id)
            .map(|set| set.iter().copied().collect())
            .unwrap_or_default()
    }

    pub fn is_undone(&self, op: OperationId) -> bool {
        self.undone.contains(&op)
    }

    /// Active, admitted child placements of `parent`, ordered by
    /// `(OrderKey, PlacementId)`.
    pub fn children(&self, parent: Parent) -> Vec<&Placement> {
        self.children_by_parent
            .get(&parent)
            .into_iter()
            .flatten()
            .filter_map(|id| self.placements.get(id))
            .collect()
    }

    /// All live, admitted placements pointing to `item`.
    pub fn placements_of(&self, item: NodeId) -> Vec<&Placement> {
        self.placements_by_item
            .get(&item)
            .into_iter()
            .flatten()
            .filter_map(|id| self.placements.get(id))
            .collect()
    }

    /// Live items with no admitted placement. Opening an unfiled root exposes
    /// its own children via `children(Parent::Item(root))`.
    pub fn unfiled_roots(&self) -> &[NodeId] {
        &self.unfiled_roots
    }

    pub fn aliases(&self) -> &BTreeMap<NodeId, NodeId> {
        &self.aliases
    }

    pub fn resolve_alias(&self, mut node: NodeId) -> NodeId {
        while let Some(&next) = self.aliases.get(&node) {
            node = next;
        }
        node
    }

    pub fn placement_conflicts(&self) -> &[PlacementConflict] {
        &self.placement_conflicts
    }

    pub fn item_conflicts(&self) -> &[ItemConflict] {
        &self.item_conflicts
    }

    /// Plan a position under `parent` after `after` (falling back to append
    /// when `after` is stale).
    pub fn plan_position(
        &self,
        parent: Parent,
        after: Option<PlacementId>,
        moving: Option<PlacementId>,
    ) -> PositionPlan {
        let siblings = self.children(parent);
        plan_position(parent, &siblings, after, moving)
    }

    /// Check whether placing or moving `child` under `parent` (ignoring
    /// `moving_placement`'s existing edge if any) would create a cycle.
    pub fn would_cycle(
        &self,
        child: NodeId,
        parent: Parent,
        moving_placement: Option<PlacementId>,
    ) -> bool {
        let Parent::Item(parent_id) = parent else {
            return false;
        };
        if parent_id == child {
            return true;
        }
        let mut dag: BTreeMap<NodeId, BTreeSet<NodeId>> = BTreeMap::new();
        for (&placement_id, pos) in &self.admitted {
            if Some(placement_id) == moving_placement {
                continue;
            }
            if let (Parent::Item(p), Some(placement)) =
                (pos.parent, self.placements.get(&placement_id))
            {
                dag.entry(p).or_default().insert(placement.child);
            }
        }
        dag_reaches(&dag, child, parent_id)
    }

    /// All active routes from `Parent::Root` to `item` in deterministic sibling
    /// order. Branches that cannot reach `item` are skipped. A heavily shared
    /// item can have very many routes: prefer [`Self::routes_to_page`] and
    /// [`Self::route_count_to`] where the caller shows or counts them.
    pub fn routes_to(&self, item: NodeId) -> Vec<Route> {
        self.routes_to_page(item, usize::MAX)
    }

    /// The first `limit` routes to `item`, in the order [`Self::routes_to`]
    /// lists them. Only branches that hold an ancestor of `item` are walked,
    /// and the walk stops once `limit` routes are found.
    pub fn routes_to_page(&self, item: NodeId, limit: usize) -> Vec<Route> {
        self.routes_to_slice(item, 0, limit)
    }

    /// Up to `limit` routes to `item` starting at zero-based `offset`, in the
    /// order [`Self::routes_to`] lists them. Only branches that hold an
    /// ancestor of `item` are walked; when `offset > 0`, whole subtrees whose
    /// route count fits within the remaining skip are passed over without
    /// building their routes.
    pub fn routes_to_slice(&self, item: NodeId, offset: u64, limit: usize) -> Vec<Route> {
        let mut routes = Vec::new();
        if limit == 0 {
            return routes;
        }
        let (ancestors, ways_down) = if offset == 0 {
            (self.ancestors_of(item), None)
        } else {
            let (ancestors, ways) = self.ancestors_and_ways_down(item);
            (ancestors, Some(ways))
        };
        let mut stack = Vec::new();
        let mut skip = offset;
        self.collect_routes(
            Parent::Root,
            item,
            &ancestors,
            ways_down.as_ref(),
            &mut skip,
            limit,
            &mut stack,
            &mut routes,
        );
        routes
    }

    /// How many routes lead from `Parent::Root` to `item`, without building
    /// them. Saturates at `u64::MAX`.
    pub fn route_count_to(&self, item: NodeId) -> u64 {
        let mut memo = BTreeMap::new();
        let mut visiting = BTreeSet::new();
        self.count_routes(item, &mut memo, &mut visiting)
    }

    fn count_routes(
        &self,
        item: NodeId,
        memo: &mut BTreeMap<NodeId, u64>,
        visiting: &mut BTreeSet<NodeId>,
    ) -> u64 {
        if let Some(&count) = memo.get(&item) {
            return count;
        }
        if !visiting.insert(item) {
            // Admitted placements form no cycle; count none if one appears.
            return 0;
        }
        let mut total: u64 = 0;
        for &id in self.placements_by_item.get(&item).into_iter().flatten() {
            ROUTE_VISITS.with(|count| count.set(count.get() + 1));
            let via = match self.admitted.get(&id).map(|position| position.parent) {
                Some(Parent::Root) => 1,
                Some(Parent::Item(parent)) => self.count_routes(parent, memo, visiting),
                None => 0,
            };
            total = total.saturating_add(via);
        }
        visiting.remove(&item);
        memo.insert(item, total);
        total
    }

    /// Items with an admitted path down to `item`, found through the reverse
    /// placement index. Only these branches can hold a route to `item`.
    fn ancestors_of(&self, item: NodeId) -> BTreeSet<NodeId> {
        let mut ancestors = BTreeSet::new();
        let mut queue = vec![item];
        while let Some(next) = queue.pop() {
            for &id in self.placements_by_item.get(&next).into_iter().flatten() {
                ROUTE_VISITS.with(|count| count.set(count.get() + 1));
                if let Some(Parent::Item(parent)) =
                    self.admitted.get(&id).map(|position| position.parent)
                    && ancestors.insert(parent)
                {
                    queue.push(parent);
                }
            }
        }
        ancestors
    }

    /// Items with an admitted path down to `item`, plus for each such item
    /// (and `item` itself) the saturated count of admitted routes down to
    /// `item`.
    fn ancestors_and_ways_down(&self, item: NodeId) -> (BTreeSet<NodeId>, BTreeMap<NodeId, u64>) {
        let mut ancestors = BTreeSet::new();
        let mut forward: BTreeMap<NodeId, Vec<NodeId>> = BTreeMap::new();
        let mut queue = vec![item];
        while let Some(next) = queue.pop() {
            for &id in self.placements_by_item.get(&next).into_iter().flatten() {
                ROUTE_VISITS.with(|count| count.set(count.get() + 1));
                if let Some(Parent::Item(parent)) =
                    self.admitted.get(&id).map(|position| position.parent)
                {
                    forward.entry(parent).or_default().push(next);
                    if ancestors.insert(parent) {
                        queue.push(parent);
                    }
                }
            }
        }
        let mut memo = BTreeMap::new();
        let mut visiting = BTreeSet::new();
        memo.insert(item, 1);
        for &ancestor in &ancestors {
            count_ways_down(ancestor, item, &forward, &mut memo, &mut visiting);
        }
        (ancestors, memo)
    }

    /// Returns `true` once `limit` routes are collected.
    #[allow(clippy::too_many_arguments)]
    fn collect_routes(
        &self,
        parent: Parent,
        target: NodeId,
        ancestors: &BTreeSet<NodeId>,
        ways_down: Option<&BTreeMap<NodeId, u64>>,
        skip: &mut u64,
        limit: usize,
        current: &mut Route,
        out: &mut Vec<Route>,
    ) -> bool {
        for placement in self.children(parent) {
            let reaches = ancestors.contains(&placement.child);
            if placement.child != target && !reaches {
                continue;
            }
            if *skip > 0
                && let Some(ways) = ways_down
            {
                let count = ways.get(&placement.child).copied().unwrap_or(0);
                if count < u64::MAX && *skip >= count {
                    *skip -= count;
                    continue;
                }
            }
            ROUTE_VISITS.with(|count| count.set(count.get() + 1));
            current.push(placement.id);
            if placement.child == target {
                if *skip > 0 {
                    *skip -= 1;
                } else {
                    out.push(current.clone());
                    if out.len() >= limit {
                        current.pop();
                        return true;
                    }
                }
            }
            if reaches
                && self.collect_routes(
                    Parent::Item(placement.child),
                    target,
                    ancestors,
                    ways_down,
                    skip,
                    limit,
                    current,
                    out,
                )
            {
                current.pop();
                return true;
            }
            current.pop();
        }
        false
    }

    /// Validate a route from `Parent::Root` and return the item at its tip.
    pub fn resolve_route(&self, route: &[PlacementId]) -> Option<NodeId> {
        if route.is_empty() {
            return None;
        }
        let mut expected_parent = Parent::Root;
        let mut current_item = None;
        for &placement_id in route {
            let placement = self.placements.get(&placement_id)?;
            if placement.lifecycle != Lifecycle::Live
                || placement.position.parent != expected_parent
            {
                return None;
            }
            current_item = Some(placement.child);
            expected_parent = Parent::Item(placement.child);
        }
        current_item
    }

    /// Longest prefix of `route` that is still a valid admitted path from Root.
    pub fn surviving_ancestor(&self, route: &[PlacementId]) -> Route {
        let mut prefix = Vec::new();
        let mut expected_parent = Parent::Root;
        for &placement_id in route {
            let Some(placement) = self.placements.get(&placement_id) else {
                break;
            };
            if placement.lifecycle != Lifecycle::Live
                || placement.position.parent != expected_parent
            {
                break;
            }
            prefix.push(placement_id);
            expected_parent = Parent::Item(placement.child);
        }
        prefix
    }

    /// Check a cursor route for `item` without listing other routes: whether
    /// it is still valid, and its closest surviving ancestor prefix.
    pub fn check_route(&self, route: &[PlacementId], item: NodeId) -> (bool, Route) {
        (
            self.resolve_route(route) == Some(item),
            self.surviving_ancestor(route),
        )
    }

    /// Refresh a cursor route for `item`: reports whether the route is still
    /// valid, the closest surviving ancestor prefix, and any current routes.
    pub fn refresh_route(&self, route: &[PlacementId], item: NodeId) -> RouteRefresh {
        let valid = self.resolve_route(route) == Some(item);
        RouteRefresh {
            valid,
            surviving_ancestor: self.surviving_ancestor(route),
            item_routes: self.routes_to(item),
        }
    }

    /// Preview whether editing or removing a child under `parent` affects a
    /// shared parent appearing in multiple routes.
    pub fn shared_parent_preview(&self, parent: Parent) -> SharedParentPreview {
        match parent {
            Parent::Root => SharedParentPreview {
                parent,
                shared: false,
                parent_routes: Vec::new(),
            },
            Parent::Item(item) => {
                let parent_routes = self.routes_to(item);
                SharedParentPreview {
                    parent,
                    shared: parent_routes.len() > 1,
                    parent_routes,
                }
            }
        }
    }
}

impl PlacementReplay for ItemGraph {
    type Error = ItemsError;

    /// Direct single-command application for callers using the `PlacementReplay`
    /// trait outside a full `History` replay.
    fn apply_placement(
        &mut self,
        operation: OperationId,
        command: &PlacementCommand,
    ) -> Result<(), Self::Error> {
        match command {
            PlacementCommand::Place(placement) => {
                if !placement.position.order.is_valid() {
                    return Err(ItemsError::InvalidOrderKey);
                }
                if self.would_cycle(placement.child, placement.position.parent, None) {
                    return Err(ItemsError::WouldCycle {
                        placement: placement.id,
                        child: placement.child,
                        parent: placement.position.parent,
                    });
                }
                self.items.entry(placement.child).or_insert_with(|| Item {
                    id: placement.child,
                    lifecycle: Lifecycle::Live,
                    body: String::new(),
                    tokens: Vec::new(),
                });
                self.admitted
                    .insert(placement.id, placement.position.clone());
                self.placements.insert(
                    placement.id,
                    Placement {
                        lifecycle: Lifecycle::Live,
                        ..placement.clone()
                    },
                );
                self.explicitly_removed.remove(&placement.id);
                self.rebuild_indices();
                Ok(())
            }
            PlacementCommand::Move { id, position } => {
                if !position.order.is_valid() {
                    return Err(ItemsError::InvalidOrderKey);
                }
                if position.after == Some(*id) {
                    return Err(ItemsError::SelfAnchor(*id));
                }
                let child = self
                    .placements
                    .get(id)
                    .map(|p| p.child)
                    .ok_or(ItemsError::PlacementUnavailable(*id))?;
                if self.would_cycle(child, position.parent, Some(*id)) {
                    return Err(ItemsError::WouldCycle {
                        placement: *id,
                        child,
                        parent: position.parent,
                    });
                }
                self.admitted.insert(*id, position.clone());
                if let Some(placement) = self.placements.get_mut(id) {
                    placement.position = position.clone();
                    placement.lifecycle = Lifecycle::Live;
                }
                self.rebuild_indices();
                Ok(())
            }
            PlacementCommand::Remove(id) => {
                if !self.placements.contains_key(id) {
                    return Err(ItemsError::PlacementUnavailable(*id));
                }
                self.admitted.remove(id);
                self.explicitly_removed.insert(*id);
                self.active_placement_removals
                    .entry(*id)
                    .or_default()
                    .insert(operation);
                if let Some(placement) = self.placements.get_mut(id) {
                    placement.lifecycle = Lifecycle::Removed;
                }
                self.rebuild_indices();
                Ok(())
            }
            PlacementCommand::DeleteItem(node) => {
                self.active_item_deletions
                    .entry(*node)
                    .or_default()
                    .insert(operation);
                if let Some(item) = self.items.get_mut(node) {
                    item.lifecycle = Lifecycle::Removed;
                }
                let hidden: Vec<PlacementId> = self
                    .placements
                    .values()
                    .filter(|p| p.child == *node || p.position.parent == Parent::Item(*node))
                    .map(|p| p.id)
                    .collect();
                for id in hidden {
                    self.admitted.remove(&id);
                    if let Some(placement) = self.placements.get_mut(&id) {
                        placement.lifecycle = Lifecycle::Removed;
                    }
                }
                self.rebuild_indices();
                Ok(())
            }
            PlacementCommand::RestorePlacement { id, removal } => {
                if let Some(removals) = self.active_placement_removals.get_mut(id) {
                    removals.remove(removal);
                    if removals.is_empty() {
                        self.active_placement_removals.remove(id);
                        self.explicitly_removed.remove(id);
                        if let Some(placement) = self.placements.get(id).cloned()
                            && !self.would_cycle(placement.child, placement.position.parent, None)
                        {
                            self.admitted.insert(*id, placement.position.clone());
                            if let Some(slot) = self.placements.get_mut(id) {
                                slot.lifecycle = Lifecycle::Live;
                            }
                        }
                    }
                }
                self.rebuild_indices();
                Ok(())
            }
            PlacementCommand::RestoreItem { id, deletion } => {
                if let Some(deletions) = self.active_item_deletions.get_mut(id) {
                    deletions.remove(deletion);
                    if deletions.is_empty() {
                        self.active_item_deletions.remove(id);
                        if let Some(item) = self.items.get_mut(id) {
                            item.lifecycle = Lifecycle::Live;
                        }
                    }
                }
                self.rebuild_indices();
                Ok(())
            }
            PlacementCommand::Undo(target) => {
                self.undone.insert(*target);
                Ok(())
            }
        }
    }
}

impl ItemGraph {
    /// Apply `command`, the newest operation in `history`, to a graph that was
    /// replayed from the same history without it. Returns `false`, leaving the
    /// graph unchanged, unless the result provably equals a full replay of
    /// `history`; the caller then replays in full.
    ///
    /// The fast path covers a local create, place, move or remove that
    /// causally follows everything already applied: its candidate is then the
    /// only maximal one for its placement and the first admitted. A create is
    /// covered only when its canonical v1 member appends, because v1 order
    /// keys come from the old forest and an insert would renumber siblings.
    pub fn advance(&mut self, history: &History, command: GraphOpId) -> Result<bool, ItemsError> {
        if history.tips().len() != 1
            || !history.tips().contains(&OperationId::Graph(command))
            || !history.graph_pending.is_empty()
            || !history.legacy_pending.is_empty()
        {
            return Ok(false);
        }
        let Some(entry) = history.commands.get(&command) else {
            return Ok(false);
        };
        let mut changes = Vec::new();
        for subchange in &entry.changes {
            if subchange.domain != Domain::Items {
                return Ok(false);
            }
            changes.push(subchange.decode::<PlacementCommand>(Domain::Items, PAYLOAD_VERSION)?);
        }

        let mut created: Option<Item> = None;
        for member in &entry.legacy {
            if member.role != LegacyRole::Canonical {
                continue;
            }
            let Some(edit) = history.legacy.get(&member.id) else {
                return Ok(false);
            };
            let (node, text, place) = match edit.content() {
                Change::Create { node, place } => (*node, None, *place),
                Change::CreateWithText { place, text, .. } => {
                    (NodeId::Note(edit.id), Some(text.clone()), *place)
                }
                Change::CreateWork { place, edition } => (
                    NodeId::Note(edit.id),
                    Some(edition.title().to_owned()),
                    *place,
                ),
                _ => return Ok(false),
            };
            if created.is_some()
                || place.after.is_some()
                || self.items.contains_key(&node)
                || self.placements.contains_key(&PlacementId::Legacy(node))
                || !changes.iter().any(|change| {
                    matches!(change, PlacementCommand::Place(placement)
                        if placement.id == PlacementId::Legacy(node) && placement.child == node)
                })
            {
                return Ok(false);
            }
            created = Some(Item {
                id: node,
                lifecycle: Lifecycle::Live,
                body: text.clone().unwrap_or_default(),
                tokens: text
                    .map(|value| {
                        vec![TextToken {
                            id: edit.id,
                            present: true,
                            alternatives: vec![Version {
                                origin: OperationId::Legacy(edit.id),
                                value,
                            }],
                        }]
                    })
                    .unwrap_or_default(),
            });
        }

        let has_cycle_conflict = self
            .placement_conflicts
            .iter()
            .any(|conflict| conflict.reason == PlacementConflictReason::Cycle);
        let conflicted = |id: PlacementId| {
            self.placement_conflicts
                .iter()
                .any(|conflict| conflict.placement == id)
        };
        let created_id = created.as_ref().map(|item| item.id);
        let live = |node: NodeId| {
            Some(node) == created_id
                || self
                    .items
                    .get(&node)
                    .is_some_and(|item| item.lifecycle == Lifecycle::Live)
        };
        let parent_ok = |child: NodeId, parent: Parent| match parent {
            Parent::Root => true,
            Parent::Item(parent) => {
                parent != child && !self.active_item_deletions.contains_key(&parent) && live(parent)
            }
        };
        let mut touched = BTreeSet::new();
        for change in &changes {
            let ok = match change {
                PlacementCommand::Place(placement) => {
                    touched.insert(placement.id)
                        && placement.position.order.is_valid()
                        && placement.position.after != Some(placement.id)
                        && !self.placements.contains_key(&placement.id)
                        && live(placement.child)
                        && !self.active_item_deletions.contains_key(&placement.child)
                        && parent_ok(placement.child, placement.position.parent)
                        && !self.would_cycle(placement.child, placement.position.parent, None)
                }
                PlacementCommand::Move { id, position } => {
                    touched.insert(*id)
                        && !has_cycle_conflict
                        && !conflicted(*id)
                        && position.order.is_valid()
                        && position.after != Some(*id)
                        && self.admitted.contains_key(id)
                        && self.placements.get(id).is_some_and(|placement| {
                            parent_ok(placement.child, position.parent)
                                && !self.would_cycle(placement.child, position.parent, Some(*id))
                        })
                }
                PlacementCommand::Remove(id) => {
                    touched.insert(*id)
                        && !has_cycle_conflict
                        && !conflicted(*id)
                        && self.admitted.contains_key(id)
                }
                _ => false,
            };
            if !ok {
                return Ok(false);
            }
        }

        if let Some(item) = created {
            self.items.insert(item.id, item);
        }
        for change in &changes {
            self.apply_placement(OperationId::Graph(command), change)?;
        }
        Ok(true)
    }

    /// Apply `edit`, a plain v1 edit that is the newest legacy operation in
    /// `history`, to a graph that was replayed from the same history without
    /// it. Returns `false`, leaving the graph unchanged, unless the result
    /// provably equals a full replay of `history`; the caller then replays.
    ///
    /// The fast path covers what typing in a note publishes: a text edit or
    /// an insert into an existing item, and edits the item replay ignores
    /// (tags, fields, links, searches, reviews and editions). Full replay
    /// applies v1 edits in `OpId` order, so the newest edit comes last and
    /// changes only its own token. Its one other effect, an item conflict,
    /// needs an active deletion of the item, which takes the replay path. A
    /// create, move, split, join, delete, restore or undo always replays.
    pub fn advance_legacy(&mut self, history: &History, edit: OpId) -> Result<bool, ItemsError> {
        if !history.graph_pending.is_empty()
            || !history.legacy_pending.is_empty()
            || history.members.contains_key(&edit)
            || history.legacy.keys().next_back() != Some(&edit)
            || history
                .commands
                .keys()
                .any(|command| command.clock >= edit.clock)
        {
            return Ok(false);
        }
        let Some(entry) = history.legacy.get(&edit) else {
            return Ok(false);
        };
        let op = OperationId::Legacy(edit);
        let item_of = |token: OpId| {
            self.items
                .values()
                .find(|item| item.tokens.iter().any(|found| found.id == token))
                .map(|item| item.id)
        };
        match entry.content() {
            Change::SetField { .. }
            | Change::SetTag { .. }
            | Change::DefineField { .. }
            | Change::SetLink { .. }
            | Change::SetSearch { .. }
            | Change::ReviewCard { .. }
            | Change::PutEdition { .. } => Ok(true),
            Change::EditText { token, text } => {
                let Some(owner) = item_of(*token) else {
                    return Ok(false);
                };
                if self.active_item_deletions.contains_key(&owner) {
                    return Ok(false);
                }
                let causal = CausalGraph { history };
                let Some(item) = self.items.get_mut(&owner) else {
                    return Ok(false);
                };
                let Some(found) = item.tokens.iter_mut().find(|found| found.id == *token) else {
                    return Ok(false);
                };
                found
                    .alternatives
                    .retain(|version| !causal.depends_on(op, version.origin));
                found.alternatives.push(Version {
                    origin: op,
                    value: text.clone(),
                });
                item.body = item_body(&item.tokens);
                Ok(true)
            }
            Change::InsertText { node, after, text } => {
                if item_of(edit).is_some() {
                    return Ok(false);
                }
                let owner = match after {
                    Some(anchor) => match item_of(*anchor) {
                        Some(owner) => owner,
                        None => return Ok(false),
                    },
                    None => self.resolve_alias(*node),
                };
                if self.active_item_deletions.contains_key(&owner) {
                    return Ok(false);
                }
                let Some(item) = self.items.get_mut(&owner) else {
                    return Ok(false);
                };
                let at = after
                    .and_then(|anchor| item.tokens.iter().position(|found| found.id == anchor))
                    .map_or(item.tokens.len(), |position| position + 1);
                item.tokens.insert(
                    at,
                    TextToken {
                        id: edit,
                        present: true,
                        alternatives: vec![Version {
                            origin: op,
                            value: text.clone(),
                        }],
                    },
                );
                item.body = item_body(&item.tokens);
                Ok(true)
            }
            _ => Ok(false),
        }
    }
}

/// An item's body as full replay builds it: the newest value of each present
/// token, in order.
fn item_body(tokens: &[TextToken]) -> String {
    tokens
        .iter()
        .filter(|token| token.present)
        .filter_map(|token| token.alternatives.last().map(|v| v.value.as_str()))
        .collect()
}

impl ItemGraph {
    fn rebuild_indices(&mut self) {
        self.children_by_parent.clear();
        self.placements_by_item.clear();
        for (&id, pos) in &self.admitted {
            if let Some(placement) = self.placements.get(&id) {
                self.children_by_parent
                    .entry(pos.parent)
                    .or_default()
                    .push(id);
                self.placements_by_item
                    .entry(placement.child)
                    .or_default()
                    .push(id);
            }
        }
        for siblings in self.children_by_parent.values_mut() {
            siblings.sort_by(|a, b| {
                let pos_a = self.admitted.get(a);
                let pos_b = self.admitted.get(b);
                (pos_a.map(|p| &p.order), a).cmp(&(pos_b.map(|p| &p.order), b))
            });
        }
        for list in self.placements_by_item.values_mut() {
            list.sort();
        }
        self.reachable_from_root.clear();
        let mut queue = VecDeque::new();
        queue.push_back(Parent::Root);
        while let Some(parent) = queue.pop_front() {
            if let Some(children) = self.children_by_parent.get(&parent) {
                for &id in children {
                    if let Some(placement) = self.placements.get(&id)
                        && self.reachable_from_root.insert(placement.child)
                    {
                        queue.push_back(Parent::Item(placement.child));
                    }
                }
            }
        }
        self.unfiled_roots = self
            .items
            .values()
            .filter(|item| {
                item.lifecycle == Lifecycle::Live
                    && self
                        .placements_by_item
                        .get(&item.id)
                        .is_none_or(Vec::is_empty)
            })
            .map(|item| item.id)
            .collect();
    }
}

struct CausalGraph<'a> {
    history: &'a History,
}

impl CausalGraph<'_> {
    /// Returns true when `op` causally observes `dep`.
    /// A v1 action only follows v1 dependencies and can never establish that
    /// its author observed a graph-only operation.
    fn depends_on(&self, op: OperationId, dep: OperationId) -> bool {
        if op.clock() <= dep.clock() {
            return false;
        }
        let mut visit = Vec::new();
        self.push_direct_deps(op, &mut visit);
        // A save names the token it replaces among its direct dependencies,
        // so most checks end here instead of walking the whole history.
        if visit.contains(&dep) {
            return true;
        }
        let mut seen = BTreeSet::new();
        while let Some(current) = visit.pop() {
            if current == dep {
                return true;
            }
            if current.clock() <= dep.clock() || !seen.insert(current) {
                continue;
            }
            self.push_direct_deps(current, &mut visit);
        }
        false
    }

    fn push_direct_deps(&self, op: OperationId, out: &mut Vec<OperationId>) {
        match op {
            OperationId::Legacy(id) => {
                if let Some(edit) = self.history.legacy.get(&id) {
                    out.extend(edit.dependencies.iter().copied().map(OperationId::Legacy));
                }
            }
            OperationId::Graph(id) => {
                if let Some(command) = self.history.commands.get(&id) {
                    out.extend(command.dependencies.iter().copied());
                    out.extend(
                        command
                            .legacy
                            .iter()
                            .map(|member| OperationId::Legacy(member.id)),
                    );
                }
            }
        }
    }
}

fn op_device(op: OperationId) -> u64 {
    match op {
        OperationId::Legacy(id) => id.device,
        OperationId::Graph(id) => id.device,
    }
}

fn maximal_candidates(
    causal: &CausalGraph<'_>,
    candidates: &[(OperationId, Position)],
) -> Vec<(OperationId, Position)> {
    candidates
        .iter()
        .filter(|(op_i, _)| {
            !candidates
                .iter()
                .any(|(op_j, _)| op_j != op_i && causal.depends_on(*op_j, *op_i))
        })
        .cloned()
        .collect()
}

fn dag_reaches(dag: &BTreeMap<NodeId, BTreeSet<NodeId>>, start: NodeId, goal: NodeId) -> bool {
    if start == goal {
        return true;
    }
    let mut visit = vec![start];
    let mut seen = BTreeSet::new();
    while let Some(current) = visit.pop() {
        if !seen.insert(current) {
            continue;
        }
        if let Some(children) = dag.get(&current) {
            if children.contains(&goal) {
                return true;
            }
            visit.extend(children.iter().copied());
        }
    }
    false
}

fn collect_pending_items(edit_id: OpId, content: &Change, pending: &mut BTreeSet<NodeId>) {
    match content {
        Change::Create { node, .. } => {
            pending.insert(*node);
        }
        Change::CreateWithText { .. } | Change::CreateWork { .. } => {
            pending.insert(NodeId::Note(edit_id));
        }
        Change::Split { right, .. } => {
            pending.insert(*right);
        }
        _ => {}
    }
}

#[derive(Default)]
struct V1Note {
    created: bool,
    parent: Option<NodeId>,
    text: Vec<OpId>,
}

struct V1Token {
    owner: NodeId,
    present: bool,
    text: Vec<(OperationId, String)>,
}

impl V1Token {
    fn assign(&mut self, causal: &CausalGraph<'_>, op: OperationId, value: String) {
        self.text
            .retain(|(previous, _)| !causal.depends_on(op, *previous));
        self.text.push((op, value));
    }
}

struct V1PositionEvent {
    op: OperationId,
    node: NodeId,
    parent: Option<NodeId>,
    after: Option<NodeId>,
}

#[derive(Default)]
struct V1Replay {
    nodes: BTreeMap<NodeId, V1Note>,
    order: BTreeMap<Option<NodeId>, Vec<NodeId>>,
    tokens: BTreeMap<OpId, V1Token>,
    aliases: BTreeMap<NodeId, NodeId>,
    position_events: Vec<V1PositionEvent>,
}

impl V1Replay {
    fn resolve(&self, mut node: NodeId) -> NodeId {
        while let Some(&next) = self.aliases.get(&node) {
            node = next;
        }
        node
    }

    fn parent(&self, node: NodeId) -> Option<NodeId> {
        self.nodes.get(&node)?.parent
    }

    fn create(
        &mut self,
        op: OperationId,
        node: NodeId,
        place: Place,
        active: bool,
        suppress_position: bool,
        skip_order: bool,
    ) {
        let note = self.nodes.entry(node).or_default();
        if !active || note.created {
            return;
        }
        note.created = true;
        let final_place = if self.move_node_v1_forest(node, place, skip_order) {
            place
        } else {
            self.move_node_v1_forest(node, Place::default(), skip_order);
            Place::default()
        };
        if !suppress_position {
            let parent = final_place.parent.map(|id| self.resolve(id));
            let after = if skip_order {
                final_place.after.map(|a| self.resolve(a))
            } else {
                self.sibling_before(parent, node)
            };
            self.position_events.push(V1PositionEvent {
                op,
                node,
                parent,
                after,
            });
        }
    }

    fn move_node_op(&mut self, op: OperationId, node: NodeId, place: Place, skip_order: bool) {
        let resolved_parent = place.parent.map(|id| self.resolve(id));
        if self.move_node_v1_forest(node, place, skip_order) {
            let after = if skip_order {
                place.after.map(|a| self.resolve(a))
            } else {
                self.sibling_before(resolved_parent, node)
            };
            self.position_events.push(V1PositionEvent {
                op,
                node,
                parent: resolved_parent,
                after,
            });
        } else if self.nodes.get(&node).is_some_and(|n| n.created) {
            // Preserve even cycle-inducing or missing-parent rollback moves as
            // position candidates so the graph DAG resolver records a conflict
            // instead of silently dropping them.
            self.position_events.push(V1PositionEvent {
                op,
                node,
                parent: resolved_parent,
                after: place.after.map(|a| self.resolve(a)),
            });
        }
    }

    fn move_node_v1_forest(&mut self, node: NodeId, place: Place, skip_order: bool) -> bool {
        if place.after == Some(node) {
            return false;
        }
        let parent = place.parent.map(|id| self.resolve(id));
        let mut ancestor = parent;
        while let Some(id) = ancestor {
            if id == node || !self.nodes.contains_key(&id) {
                return false;
            }
            ancestor = self.parent(id);
        }
        let Some(note) = self.nodes.get_mut(&node) else {
            return false;
        };
        if !skip_order {
            self.order
                .entry(note.parent)
                .or_default()
                .retain(|id| *id != node);
        }
        note.parent = parent;
        if !skip_order {
            let siblings = self.order.entry(parent).or_default();
            siblings.insert(after_index(siblings, place.after), node);
        }
        true
    }

    fn sibling_before(&self, parent: Option<NodeId>, node: NodeId) -> Option<NodeId> {
        let siblings = self.order.get(&parent)?;
        let pos = siblings.iter().position(|&id| id == node)?;
        pos.checked_sub(1).map(|prev| siblings[prev])
    }

    fn order_key_for(&self, parent: Option<NodeId>, node: NodeId, op: OperationId) -> OrderKey {
        if let Some(siblings) = self.order.get(&parent)
            && let Some(index) = siblings.iter().position(|&id| id == node)
        {
            return OrderKey(vec![index as u64 + 1]);
        }
        OrderKey(vec![op.clock().max(1)])
    }

    fn insert_text(
        &mut self,
        id: OpId,
        note: NodeId,
        anchor: Option<OpId>,
        text: String,
        active: bool,
    ) -> NodeId {
        let owner = anchor
            .and_then(|anchor| self.tokens.get(&anchor).map(|token| token.owner))
            .unwrap_or_else(|| self.resolve(note));
        let list = &mut self.nodes.entry(owner).or_default().text;
        list.insert(after_index(list, anchor), id);
        self.tokens.insert(
            id,
            V1Token {
                owner,
                present: active,
                text: vec![(OperationId::Legacy(id), text)],
            },
        );
        owner
    }

    fn split(&mut self, op: OperationId, left: NodeId, at: OpId, right: NodeId, skip_order: bool) {
        if right == left || self.nodes.get(&right).is_some_and(|note| note.created) {
            return;
        }
        let Some(tokens) = self.nodes.get(&left).map(|note| &note.text) else {
            return;
        };
        let Some(boundary) = tokens.iter().position(|id| *id == at) else {
            return;
        };
        let parent = self.parent(left);
        self.create(
            op,
            right,
            Place {
                parent,
                after: Some(left),
            },
            true,
            false,
            skip_order,
        );
        let Some(note) = self.nodes.get_mut(&left) else {
            return;
        };
        let suffix = note.text.split_off(boundary);
        self.transfer_text(right, suffix);
    }

    fn join(&mut self, op: OperationId, left: NodeId, right: NodeId) {
        if left == right
            || self.aliases.contains_key(&right)
            || !self.nodes.get(&left).is_some_and(|note| note.created)
            || self.parent(left) != self.parent(right)
        {
            return;
        }
        let Some(note) = self.nodes.get_mut(&right).filter(|note| note.created) else {
            return;
        };
        let suffix = std::mem::take(&mut note.text);
        self.transfer_text(left, suffix);
        for child in self.order.get(&Some(right)).cloned().unwrap_or_default() {
            self.move_node_op(
                op,
                child,
                Place {
                    parent: Some(left),
                    after: None,
                },
                false,
            );
        }
        self.aliases.insert(right, left);
    }

    fn transfer_text(&mut self, owner: NodeId, tokens: Vec<OpId>) {
        if let Some(note) = self.nodes.get_mut(&owner) {
            note.text.extend(tokens.into_iter().filter(|id| {
                let Some(token) = self.tokens.get_mut(id) else {
                    return false;
                };
                token.owner = owner;
                true
            }));
        }
    }
}

fn after_index<T: PartialEq>(items: &[T], anchor: Option<T>) -> usize {
    anchor
        .as_ref()
        .and_then(|a| items.iter().position(|item| item == a))
        .map_or(items.len(), |position| position + 1)
}

fn go_back_undo_and_restore(history: &History) -> (BTreeSet<OpId>, BTreeSet<OpId>) {
    let mut undone = BTreeSet::new();
    let mut restored = BTreeSet::new();
    for (&edit_id, edit) in history.legacy.iter().rev() {
        if history.legacy_pending.contains(&edit_id) || undone.contains(&edit_id) {
            continue;
        }
        match edit.change {
            Change::Undo { target } => {
                undone.insert(target);
            }
            Change::Restore { deletion } => {
                restored.insert(deletion);
            }
            _ => {}
        }
    }
    (undone, restored)
}

/// Replay the full v1 forest (including `Mirror` and `CompatibilityOnly`
/// members, as RC35 "Go back" builds it) alongside graph placement keys, and
/// compute translated `OrderKey`s for plain v1 inserts/moves with an `after`
/// anchor.
#[allow(clippy::too_many_arguments)]
fn translate_v1_positions_against_go_back(
    history: &History,
    causal: &CausalGraph<'_>,
    decoded_commands: &BTreeMap<GraphOpId, Vec<PlacementCommand>>,
    graph_undone: &BTreeSet<OperationId>,
    go_back_undone: &BTreeSet<OpId>,
    go_back_restored: &BTreeSet<OpId>,
    translated_edits: &BTreeSet<OpId>,
    v1: &V1Replay,
) -> BTreeMap<(OperationId, NodeId), OrderKey> {
    let mut non_translated_keys: BTreeMap<OperationId, Vec<(NodeId, Parent, OrderKey)>> =
        BTreeMap::new();
    for event in &v1.position_events {
        if let OperationId::Legacy(edit_id) = event.op
            && translated_edits.contains(&edit_id)
        {
            continue;
        }
        let parent = event.parent.map_or(Parent::Root, Parent::Item);
        let order = v1.order_key_for(event.parent, event.node, event.op);
        non_translated_keys
            .entry(event.op)
            .or_default()
            .push((event.node, parent, order));
    }

    // Apply each ready, non-undone graph command's legacy placement keys as
    // soon as its last v1 member is seen (since an RC35 edit observing that
    // member can have a clock equal to the graph command's clock), or by clock
    // order when the command has no v1 members.
    let mut cmd_after_legacy: BTreeMap<OpId, Vec<GraphOpId>> = BTreeMap::new();
    let mut legacy_free_cmds: Vec<GraphOpId> = Vec::new();
    for &cmd_id in decoded_commands.keys() {
        if graph_undone.contains(&OperationId::Graph(cmd_id)) {
            continue;
        }
        if let Some(last_member) = history
            .commands
            .get(&cmd_id)
            .and_then(|cmd| cmd.legacy.last())
        {
            cmd_after_legacy
                .entry(last_member.id)
                .or_default()
                .push(cmd_id);
        } else {
            legacy_free_cmds.push(cmd_id);
        }
    }

    let go_back_deletions: Vec<(OpId, &BTreeSet<NodeId>)> = history
        .legacy
        .iter()
        .filter(|&(id, _)| {
            !history.legacy_pending.contains(id)
                && !go_back_undone.contains(id)
                && !go_back_restored.contains(id)
        })
        .filter_map(|(id, edit)| match &edit.change {
            Change::Delete { members } => Some((*id, members)),
            _ => None,
        })
        .collect();

    let mut go_back = V1Replay::default();
    let mut graph_keys: BTreeMap<NodeId, (Parent, OrderKey)> = BTreeMap::new();
    let mut translated_orders: BTreeMap<(OperationId, NodeId), OrderKey> = BTreeMap::new();
    let mut free_idx = 0;

    let apply_cmd_keys = |cmd_id: GraphOpId, keys: &mut BTreeMap<NodeId, (Parent, OrderKey)>| {
        if let Some(commands) = decoded_commands.get(&cmd_id) {
            for command in commands {
                match command {
                    PlacementCommand::Place(placement) => {
                        if let PlacementId::Legacy(node) = placement.id {
                            keys.insert(
                                node,
                                (placement.position.parent, placement.position.order.clone()),
                            );
                        }
                    }
                    PlacementCommand::Move {
                        id: PlacementId::Legacy(node),
                        position,
                    } => {
                        keys.insert(*node, (position.parent, position.order.clone()));
                    }
                    _ => {}
                }
            }
        }
    };

    for (&edit_id, edit) in &history.legacy {
        if history.legacy_pending.contains(&edit_id) {
            continue;
        }
        while free_idx < legacy_free_cmds.len() && legacy_free_cmds[free_idx].clock < edit_id.clock
        {
            apply_cmd_keys(legacy_free_cmds[free_idx], &mut graph_keys);
            free_idx += 1;
        }

        let op = OperationId::Legacy(edit_id);
        let active = !go_back_undone.contains(&edit_id);
        let blocked = |node: NodeId| {
            go_back_deletions.iter().any(|&(deletion, members)| {
                members.contains(&node) && !causal.depends_on(OperationId::Legacy(deletion), op)
            })
        };

        let mut moved_or_created: Option<(NodeId, Option<NodeId>)> = None;
        match edit.content() {
            Change::Create { node, place } => {
                go_back.create(op, *node, *place, active, false, false);
                if active {
                    moved_or_created = Some((*node, place.after));
                }
            }
            Change::CreateWork { place, edition } => {
                let node = NodeId::Note(edit_id);
                go_back.create(op, node, *place, active, false, false);
                go_back.insert_text(edit_id, node, None, edition.title().to_owned(), active);
                if active {
                    moved_or_created = Some((node, place.after));
                }
            }
            Change::CreateWithText { place, text, .. } => {
                let node = NodeId::Note(edit_id);
                go_back.create(op, node, *place, active, false, false);
                go_back.insert_text(edit_id, node, None, text.clone(), active);
                if active {
                    moved_or_created = Some((node, place.after));
                }
            }
            Change::InsertText { node, after, text } => {
                go_back.insert_text(edit_id, *node, *after, text.clone(), active);
            }
            Change::Split { right, .. } if !active => {
                go_back.nodes.entry(*right).or_default();
            }
            _ if !active => {}
            Change::Move { node, place } => {
                if go_back.move_node_v1_forest(*node, *place, false) {
                    moved_or_created = Some((*node, place.after));
                }
            }
            Change::Split { at, right } => {
                if let Some(owner) = go_back.tokens.get(at).map(|token| token.owner)
                    && !blocked(owner)
                {
                    go_back.split(op, owner, *at, *right, false);
                    moved_or_created = Some((*right, Some(owner)));
                } else {
                    go_back.nodes.entry(*right).or_default();
                }
            }
            Change::Join { left, right } => {
                let owner = go_back.resolve(*left);
                if !blocked(owner) && !blocked(*right) {
                    go_back.join(op, owner, *right);
                }
            }
            _ => {}
        }

        if let Some(cmds) = cmd_after_legacy.get(&edit_id) {
            for &cmd_id in cmds {
                apply_cmd_keys(cmd_id, &mut graph_keys);
            }
        }

        if translated_edits.contains(&edit_id) {
            if let Some((node, raw_after)) = moved_or_created {
                let go_back_parent = go_back.parent(node);
                let target_parent = go_back_parent.map_or(Parent::Root, Parent::Item);
                if let Some(siblings) = go_back.order.get(&go_back_parent)
                    && let Some(idx) = siblings.iter().position(|&id| id == node)
                {
                    let left_key = if idx > 0 && Some(siblings[idx - 1]) == raw_after {
                        graph_keys
                            .get(&siblings[idx - 1])
                            .filter(|(p, _)| *p == target_parent)
                            .map(|(_, k)| k.clone())
                    } else {
                        None
                    };
                    let right_key = siblings[idx + 1..].iter().find_map(|sib| {
                        let (p, k) = graph_keys.get(sib)?;
                        if *p == target_parent && left_key.as_ref().is_none_or(|lk| k > lk) {
                            Some(k.clone())
                        } else {
                            None
                        }
                    });
                    let order = match (&left_key, &right_key) {
                        (Some(left), Some(right)) => OrderKey::between(Some(left), Some(right)),
                        (Some(left), None) => OrderKey::between(Some(left), None),
                        (None, Some(right)) => OrderKey::between(None, Some(right)),
                        (None, None) => {
                            let max_key = graph_keys
                                .values()
                                .filter(|(p, _)| *p == target_parent)
                                .map(|(_, k)| k)
                                .max();
                            OrderKey::between(max_key, None)
                        }
                    };
                    graph_keys.insert(node, (target_parent, order.clone()));
                    translated_orders.insert((op, node), order);
                }
            }
        } else if let Some(entries) = non_translated_keys.get(&op) {
            for (node, parent, order) in entries {
                graph_keys.insert(*node, (*parent, order.clone()));
            }
        }
    }

    translated_orders
}

fn count_ways_down(
    node: NodeId,
    target: NodeId,
    forward: &BTreeMap<NodeId, Vec<NodeId>>,
    memo: &mut BTreeMap<NodeId, u64>,
    visiting: &mut BTreeSet<NodeId>,
) -> u64 {
    if let Some(&count) = memo.get(&node) {
        return count;
    }
    if !visiting.insert(node) {
        return 0;
    }
    let mut total: u64 = u64::from(node == target);
    for &child in forward.get(&node).into_iter().flatten() {
        let via = count_ways_down(child, target, forward, memo, visiting);
        total = total.saturating_add(via);
    }
    visiting.remove(&node);
    memo.insert(node, total);
    total
}

type CandidateEntry = (OperationId, PlacementId, NodeId, Position);

#[derive(Default)]
struct TranslateGoBackState<'a> {
    non_translated_keys: BTreeMap<OperationId, Vec<(NodeId, Parent, OrderKey)>>,
    cmd_after_legacy: BTreeMap<OpId, Vec<GraphOpId>>,
    legacy_free_cmds: Vec<GraphOpId>,
    go_back_deletions: Vec<(OpId, &'a BTreeSet<NodeId>)>,
    go_back: V1Replay,
    graph_keys: BTreeMap<NodeId, (Parent, OrderKey)>,
    free_idx: usize,
}

enum ItemReplayStage {
    DecodeCommands {
        cursor: Option<GraphOpId>,
    },
    PartitionLegacy {
        cursor: Option<OpId>,
    },
    ResolveUndoRestore {
        legacy_cursor: Option<OpId>,
        cmd_cursor: Option<GraphOpId>,
    },
    ActiveDeletionsLegacy {
        cursor: Option<OpId>,
    },
    ActiveDeletionsGraph {
        cursor: Option<GraphOpId>,
    },
    GoBackUndoRestore {
        cursor: Option<OpId>,
    },
    MirroredReorderCmds {
        cursor: Option<OpId>,
    },
    MinimalReorders {
        cursor: Option<GraphOpId>,
    },
    TranslatedEdits {
        cursor: Option<OpId>,
    },
    ReplayV1 {
        cursor: Option<OpId>,
    },
    TranslatePrepNonTranslated {
        index: usize,
    },
    TranslatePrepCommands {
        cursor: Option<GraphOpId>,
    },
    TranslatePrepDeletions {
        cursor: Option<OpId>,
    },
    TranslateReplayGoBack {
        cursor: Option<OpId>,
    },
    CollectV1Candidates {
        index: usize,
    },
    CollectGraphCandidates {
        cursor: Option<GraphOpId>,
    },
    BuildItems {
        cursor: Option<NodeId>,
    },
    PartitionPlacements {
        cursor: Option<PlacementId>,
    },
    AdmitPlacements,
    BuildPlacements {
        cursor: Option<PlacementId>,
    },
    SortChildren {
        cursor: Option<Parent>,
    },
    SortItemPlacements {
        cursor: Option<NodeId>,
    },
    ReachabilityBfs {
        current: Option<(Parent, usize)>,
    },
    UnfiledRoots {
        cursor: Option<NodeId>,
    },
    ItemConflicts {
        cursor: Option<NodeId>,
    },
    Done,
}

/// Bounded, resumable stepper for replaying `publication::History` into an
/// `ItemGraph`, including round-123 Go-back position translation.
#[allow(dead_code)]
pub(crate) struct ItemReplayStepper<'a> {
    history: &'a History,
    stage: ItemReplayStage,
    decoded_commands: BTreeMap<GraphOpId, Vec<PlacementCommand>>,
    canonical_overridden_placements: BTreeSet<(GraphOpId, PlacementId)>,
    applicable_legacy: BTreeSet<OpId>,
    canonical_members_by_cmd: BTreeMap<GraphOpId, Vec<OpId>>,
    pending_items: BTreeSet<NodeId>,
    undone: BTreeSet<OperationId>,
    undone_by: BTreeMap<OperationId, OperationId>,
    restored_v1_deletions: BTreeSet<OpId>,
    restored_item_deletions: BTreeSet<(NodeId, OperationId)>,
    restored_placement_removals: BTreeSet<(PlacementId, OperationId)>,
    active_item_deletions: BTreeMap<NodeId, BTreeSet<OperationId>>,
    go_back_undone: BTreeSet<OpId>,
    go_back_restored: BTreeSet<OpId>,
    mirrored_reorder_cmds: BTreeSet<GraphOpId>,
    minimal_reorders: Vec<GraphOpId>,
    translated_edits: BTreeSet<OpId>,
    v1: V1Replay,
    text_edits_per_item: BTreeMap<NodeId, Vec<OperationId>>,
    translate_state: Option<TranslateGoBackState<'a>>,
    translated_orders: BTreeMap<(OperationId, NodeId), OrderKey>,
    placement_children: BTreeMap<PlacementId, NodeId>,
    placement_created_by: BTreeMap<PlacementId, OperationId>,
    position_candidates: BTreeMap<PlacementId, Vec<(OperationId, Position)>>,
    active_placement_removals: BTreeMap<PlacementId, BTreeSet<OperationId>>,
    undone_creations: BTreeMap<PlacementId, OperationId>,
    items: BTreeMap<NodeId, Item>,
    explicitly_removed: BTreeSet<PlacementId>,
    eligible_candidates: VecDeque<CandidateEntry>,
    latest_known_position: BTreeMap<PlacementId, Position>,
    placement_conflicts: Vec<PlacementConflict>,
    admitted: BTreeMap<PlacementId, Position>,
    admitted_dag: BTreeMap<NodeId, BTreeSet<NodeId>>,
    placements: BTreeMap<PlacementId, Placement>,
    children_by_parent: BTreeMap<Parent, Vec<PlacementId>>,
    placements_by_item: BTreeMap<NodeId, Vec<PlacementId>>,
    bfs_queue: VecDeque<Parent>,
    reachable_from_root: BTreeSet<NodeId>,
    unfiled_roots: Vec<NodeId>,
    item_conflicts: Vec<ItemConflict>,
}

#[allow(dead_code)]
impl<'a> ItemReplayStepper<'a> {
    pub(crate) fn new(history: &'a History) -> Self {
        Self {
            history,
            stage: ItemReplayStage::DecodeCommands { cursor: None },
            decoded_commands: BTreeMap::new(),
            canonical_overridden_placements: BTreeSet::new(),
            applicable_legacy: BTreeSet::new(),
            canonical_members_by_cmd: BTreeMap::new(),
            pending_items: BTreeSet::new(),
            undone: BTreeSet::new(),
            undone_by: BTreeMap::new(),
            restored_v1_deletions: BTreeSet::new(),
            restored_item_deletions: BTreeSet::new(),
            restored_placement_removals: BTreeSet::new(),
            active_item_deletions: BTreeMap::new(),
            go_back_undone: BTreeSet::new(),
            go_back_restored: BTreeSet::new(),
            mirrored_reorder_cmds: BTreeSet::new(),
            minimal_reorders: Vec::new(),
            translated_edits: BTreeSet::new(),
            v1: V1Replay::default(),
            text_edits_per_item: BTreeMap::new(),
            translate_state: None,
            translated_orders: BTreeMap::new(),
            placement_children: BTreeMap::new(),
            placement_created_by: BTreeMap::new(),
            position_candidates: BTreeMap::new(),
            active_placement_removals: BTreeMap::new(),
            undone_creations: BTreeMap::new(),
            items: BTreeMap::new(),
            explicitly_removed: BTreeSet::new(),
            eligible_candidates: VecDeque::new(),
            latest_known_position: BTreeMap::new(),
            placement_conflicts: Vec::new(),
            admitted: BTreeMap::new(),
            admitted_dag: BTreeMap::new(),
            placements: BTreeMap::new(),
            children_by_parent: BTreeMap::new(),
            placements_by_item: BTreeMap::new(),
            bfs_queue: VecDeque::new(),
            reachable_from_root: BTreeSet::new(),
            unfiled_roots: Vec::new(),
            item_conflicts: Vec::new(),
        }
    }

    #[cfg(test)]
    pub(crate) fn stage_name(&self) -> &'static str {
        match &self.stage {
            ItemReplayStage::DecodeCommands { .. } => "DecodeCommands",
            ItemReplayStage::PartitionLegacy { .. } => "PartitionLegacy",
            ItemReplayStage::ResolveUndoRestore { .. } => "ResolveUndoRestore",
            ItemReplayStage::ActiveDeletionsLegacy { .. } => "ActiveDeletionsLegacy",
            ItemReplayStage::ActiveDeletionsGraph { .. } => "ActiveDeletionsGraph",
            ItemReplayStage::GoBackUndoRestore { .. } => "GoBackUndoRestore",
            ItemReplayStage::MirroredReorderCmds { .. } => "MirroredReorderCmds",
            ItemReplayStage::MinimalReorders { .. } => "MinimalReorders",
            ItemReplayStage::TranslatedEdits { .. } => "TranslatedEdits",
            ItemReplayStage::ReplayV1 { .. } => "ReplayV1",
            ItemReplayStage::TranslatePrepNonTranslated { .. } => "TranslatePrepNonTranslated",
            ItemReplayStage::TranslatePrepCommands { .. } => "TranslatePrepCommands",
            ItemReplayStage::TranslatePrepDeletions { .. } => "TranslatePrepDeletions",
            ItemReplayStage::TranslateReplayGoBack { .. } => "TranslateReplayGoBack",
            ItemReplayStage::CollectV1Candidates { .. } => "CollectV1Candidates",
            ItemReplayStage::CollectGraphCandidates { .. } => "CollectGraphCandidates",
            ItemReplayStage::BuildItems { .. } => "BuildItems",
            ItemReplayStage::PartitionPlacements { .. } => "PartitionPlacements",
            ItemReplayStage::AdmitPlacements => "AdmitPlacements",
            ItemReplayStage::BuildPlacements { .. } => "BuildPlacements",
            ItemReplayStage::SortChildren { .. } => "SortChildren",
            ItemReplayStage::SortItemPlacements { .. } => "SortItemPlacements",
            ItemReplayStage::ReachabilityBfs { .. } => "ReachabilityBfs",
            ItemReplayStage::UnfiledRoots { .. } => "UnfiledRoots",
            ItemReplayStage::ItemConflicts { .. } => "ItemConflicts",
            ItemReplayStage::Done => "Done",
        }
    }

    pub(crate) fn step(
        &mut self,
        budget: usize,
        cancel: &CancelHandle,
    ) -> Result<StepStatus<ItemGraph>, ItemsError> {
        assert!(budget >= 1, "a step budget must be at least 1");
        let mut units = 0usize;

        while units < budget && !cancel.is_cancelled() {
            match self.stage {
                ItemReplayStage::DecodeCommands { cursor } => {
                    self.step_decode_commands(cursor, budget, cancel, &mut units)?;
                }
                ItemReplayStage::PartitionLegacy { cursor } => {
                    self.step_partition_legacy(cursor, budget, cancel, &mut units);
                }
                ItemReplayStage::ResolveUndoRestore {
                    legacy_cursor,
                    cmd_cursor,
                } => {
                    self.step_resolve_undo_restore(
                        legacy_cursor,
                        cmd_cursor,
                        budget,
                        cancel,
                        &mut units,
                    );
                }
                ItemReplayStage::ActiveDeletionsLegacy { cursor } => {
                    self.step_active_deletions_legacy(cursor, budget, cancel, &mut units);
                }
                ItemReplayStage::ActiveDeletionsGraph { cursor } => {
                    self.step_active_deletions_graph(cursor, budget, cancel, &mut units);
                }
                ItemReplayStage::GoBackUndoRestore { cursor } => {
                    self.step_go_back_undo_restore(cursor, budget, cancel, &mut units);
                }
                ItemReplayStage::MirroredReorderCmds { cursor } => {
                    self.step_mirrored_reorder_cmds(cursor, budget, cancel, &mut units);
                }
                ItemReplayStage::MinimalReorders { cursor } => {
                    self.step_minimal_reorders(cursor, budget, cancel, &mut units);
                }
                ItemReplayStage::TranslatedEdits { cursor } => {
                    self.step_translated_edits(cursor, budget, cancel, &mut units);
                }
                ItemReplayStage::ReplayV1 { cursor } => {
                    self.step_replay_v1(cursor, budget, cancel, &mut units);
                }
                ItemReplayStage::TranslatePrepNonTranslated { index } => {
                    self.step_translate_prep_non_translated(index, budget, cancel, &mut units);
                }
                ItemReplayStage::TranslatePrepCommands { cursor } => {
                    self.step_translate_prep_commands(cursor, budget, cancel, &mut units);
                }
                ItemReplayStage::TranslatePrepDeletions { cursor } => {
                    self.step_translate_prep_deletions(cursor, budget, cancel, &mut units);
                }
                ItemReplayStage::TranslateReplayGoBack { cursor } => {
                    self.step_translate_replay_go_back(cursor, budget, cancel, &mut units);
                }
                ItemReplayStage::CollectV1Candidates { index } => {
                    self.step_collect_v1_candidates(index, budget, cancel, &mut units);
                }
                ItemReplayStage::CollectGraphCandidates { cursor } => {
                    self.step_collect_graph_candidates(cursor, budget, cancel, &mut units);
                }
                ItemReplayStage::BuildItems { cursor } => {
                    self.step_build_items(cursor, budget, cancel, &mut units);
                }
                ItemReplayStage::PartitionPlacements { cursor } => {
                    self.step_partition_placements(cursor, budget, cancel, &mut units);
                }
                ItemReplayStage::AdmitPlacements => {
                    self.step_admit_placements(budget, cancel, &mut units);
                }
                ItemReplayStage::BuildPlacements { cursor } => {
                    self.step_build_placements(cursor, budget, cancel, &mut units);
                }
                ItemReplayStage::SortChildren { cursor } => {
                    self.step_sort_children(cursor, budget, cancel, &mut units);
                }
                ItemReplayStage::SortItemPlacements { cursor } => {
                    self.step_sort_item_placements(cursor, budget, cancel, &mut units);
                }
                ItemReplayStage::ReachabilityBfs { current } => {
                    self.step_reachability_bfs(current, budget, cancel, &mut units);
                }
                ItemReplayStage::UnfiledRoots { cursor } => {
                    self.step_unfiled_roots(cursor, budget, cancel, &mut units);
                }
                ItemReplayStage::ItemConflicts { cursor } => {
                    if self.step_item_conflicts(cursor, budget, cancel, &mut units) {
                        let graph = self.finish();
                        return Ok(StepStatus::Done {
                            value: graph,
                            units,
                        });
                    }
                }
                ItemReplayStage::Done => {
                    panic!("ItemReplayStepper stepped after completion");
                }
            }
        }

        Ok(StepStatus::More { units })
    }

    fn is_live_item(&self, node: NodeId) -> bool {
        self.items
            .get(&node)
            .is_some_and(|item| item.lifecycle == Lifecycle::Live)
    }

    fn step_decode_commands(
        &mut self,
        mut cursor: Option<GraphOpId>,
        budget: usize,
        cancel: &CancelHandle,
        units: &mut usize,
    ) -> Result<(), ItemsError> {
        let range = match cursor {
            None => self.history.commands.range(..),
            Some(last) => self
                .history
                .commands
                .range((Bound::Excluded(last), Bound::Unbounded)),
        };
        for (&cmd_id, command) in range {
            if *units >= budget || cancel.is_cancelled() {
                self.stage = ItemReplayStage::DecodeCommands { cursor };
                return Ok(());
            }
            cursor = Some(cmd_id);
            *units += 1;
            if self.history.graph_pending.contains(&cmd_id) {
                continue;
            }
            let mut decoded = Vec::new();
            for subchange in &command.changes {
                if subchange.domain == Domain::Items {
                    let placement_cmd =
                        subchange.decode::<PlacementCommand>(Domain::Items, PAYLOAD_VERSION)?;
                    match &placement_cmd {
                        PlacementCommand::Place(placement) => {
                            self.canonical_overridden_placements
                                .insert((cmd_id, placement.id));
                        }
                        PlacementCommand::Move { id, .. } => {
                            self.canonical_overridden_placements.insert((cmd_id, *id));
                        }
                        _ => {}
                    }
                    decoded.push(placement_cmd);
                }
            }
            self.decoded_commands.insert(cmd_id, decoded);
        }
        self.stage = ItemReplayStage::PartitionLegacy { cursor: None };
        Ok(())
    }

    fn step_partition_legacy(
        &mut self,
        mut cursor: Option<OpId>,
        budget: usize,
        cancel: &CancelHandle,
        units: &mut usize,
    ) {
        let range = match cursor {
            None => self.history.legacy.range(..),
            Some(last) => self
                .history
                .legacy
                .range((Bound::Excluded(last), Bound::Unbounded)),
        };
        for (&edit_id, edit) in range {
            if *units >= budget || cancel.is_cancelled() {
                self.stage = ItemReplayStage::PartitionLegacy { cursor };
                return;
            }
            cursor = Some(edit_id);
            *units += 1;
            if self.history.legacy_pending.contains(&edit_id) {
                collect_pending_items(edit_id, edit.content(), &mut self.pending_items);
                continue;
            }
            match self.history.members.get(&edit_id) {
                None => {
                    self.applicable_legacy.insert(edit_id);
                }
                Some(&(cmd_id, LegacyRole::Canonical)) => {
                    if self.history.graph_pending.contains(&cmd_id) {
                        collect_pending_items(edit_id, edit.content(), &mut self.pending_items);
                    } else {
                        self.applicable_legacy.insert(edit_id);
                        self.canonical_members_by_cmd
                            .entry(cmd_id)
                            .or_default()
                            .push(edit_id);
                    }
                }
                Some(&(_, LegacyRole::Mirror | LegacyRole::CompatibilityOnly)) => {}
            }
        }
        self.stage = ItemReplayStage::ResolveUndoRestore {
            legacy_cursor: None,
            cmd_cursor: None,
        };
    }

    fn step_resolve_undo_restore(
        &mut self,
        mut legacy_cursor: Option<OpId>,
        mut cmd_cursor: Option<GraphOpId>,
        budget: usize,
        cancel: &CancelHandle,
        units: &mut usize,
    ) {
        let causal = CausalGraph {
            history: self.history,
        };
        while *units < budget && !cancel.is_cancelled() {
            let next_legacy = match legacy_cursor {
                None => self.applicable_legacy.iter().next_back().copied(),
                Some(last) => self
                    .applicable_legacy
                    .range((Bound::Unbounded, Bound::Excluded(last)))
                    .next_back()
                    .copied(),
            };
            let next_cmd = match cmd_cursor {
                None => self.decoded_commands.keys().next_back().copied(),
                Some(last) => self
                    .decoded_commands
                    .range((Bound::Unbounded, Bound::Excluded(last)))
                    .next_back()
                    .map(|(&k, _)| k),
            };
            let op = match (next_legacy, next_cmd) {
                (None, None) => {
                    self.stage = ItemReplayStage::ActiveDeletionsLegacy { cursor: None };
                    return;
                }
                (Some(l), None) => {
                    legacy_cursor = Some(l);
                    OperationId::Legacy(l)
                }
                (None, Some(g)) => {
                    cmd_cursor = Some(g);
                    OperationId::Graph(g)
                }
                (Some(l), Some(g)) => {
                    let lop = OperationId::Legacy(l);
                    let gop = OperationId::Graph(g);
                    if lop >= gop {
                        legacy_cursor = Some(l);
                        lop
                    } else {
                        cmd_cursor = Some(g);
                        gop
                    }
                }
            };
            *units += 1;

            if self.undone.contains(&op) {
                continue;
            }
            match op {
                OperationId::Legacy(edit_id) => {
                    if let Some(edit) = self.history.legacy.get(&edit_id) {
                        match edit.change {
                            Change::Undo { target } => {
                                let target_op = OperationId::Legacy(target);
                                if causal.depends_on(op, target_op)
                                    && edit_id.device == target.device
                                {
                                    self.undone.insert(target_op);
                                    self.undone_by.entry(target_op).or_insert(op);
                                }
                            }
                            Change::Restore { deletion }
                                if causal.depends_on(op, OperationId::Legacy(deletion)) =>
                            {
                                self.restored_v1_deletions.insert(deletion);
                            }
                            _ => {}
                        }
                    }
                }
                OperationId::Graph(cmd_id) => {
                    if let Some(commands) = self.decoded_commands.get(&cmd_id) {
                        for command in commands {
                            match command {
                                PlacementCommand::Undo(target) => {
                                    if causal.depends_on(op, *target)
                                        && cmd_id.device == op_device(*target)
                                    {
                                        self.undone.insert(*target);
                                        self.undone_by.entry(*target).or_insert(op);
                                        if let OperationId::Graph(target_cmd) = *target
                                            && let Some(members) =
                                                self.canonical_members_by_cmd.get(&target_cmd)
                                        {
                                            for &member_id in members {
                                                let member_op = OperationId::Legacy(member_id);
                                                self.undone.insert(member_op);
                                                self.undone_by.entry(member_op).or_insert(op);
                                            }
                                        }
                                    }
                                }
                                PlacementCommand::RestoreItem { id, deletion }
                                    if causal.depends_on(op, *deletion) =>
                                {
                                    self.restored_item_deletions.insert((*id, *deletion));
                                }
                                PlacementCommand::RestorePlacement { id, removal }
                                    if causal.depends_on(op, *removal) =>
                                {
                                    self.restored_placement_removals.insert((*id, *removal));
                                }
                                _ => {}
                            }
                        }
                    }
                }
            }
        }
        self.stage = ItemReplayStage::ResolveUndoRestore {
            legacy_cursor,
            cmd_cursor,
        };
    }

    fn step_active_deletions_legacy(
        &mut self,
        mut cursor: Option<OpId>,
        budget: usize,
        cancel: &CancelHandle,
        units: &mut usize,
    ) {
        let range = match cursor {
            None => self.applicable_legacy.range(..),
            Some(last) => self
                .applicable_legacy
                .range((Bound::Excluded(last), Bound::Unbounded)),
        };
        for &edit_id in range {
            if *units >= budget || cancel.is_cancelled() {
                self.stage = ItemReplayStage::ActiveDeletionsLegacy { cursor };
                return;
            }
            cursor = Some(edit_id);
            *units += 1;
            let op = OperationId::Legacy(edit_id);
            if self.undone.contains(&op) || self.restored_v1_deletions.contains(&edit_id) {
                continue;
            }
            if let Some(edit) = self.history.legacy.get(&edit_id)
                && let Change::Delete { members } = &edit.change
            {
                for &member in members {
                    if !self.restored_item_deletions.contains(&(member, op)) {
                        self.active_item_deletions
                            .entry(member)
                            .or_default()
                            .insert(op);
                    }
                }
            }
        }
        self.stage = ItemReplayStage::ActiveDeletionsGraph { cursor: None };
    }

    fn step_active_deletions_graph(
        &mut self,
        mut cursor: Option<GraphOpId>,
        budget: usize,
        cancel: &CancelHandle,
        units: &mut usize,
    ) {
        let range = match cursor {
            None => self.decoded_commands.range(..),
            Some(last) => self
                .decoded_commands
                .range((Bound::Excluded(last), Bound::Unbounded)),
        };
        for (&cmd_id, commands) in range {
            if *units >= budget || cancel.is_cancelled() {
                self.stage = ItemReplayStage::ActiveDeletionsGraph { cursor };
                return;
            }
            cursor = Some(cmd_id);
            *units += 1;
            let op = OperationId::Graph(cmd_id);
            if self.undone.contains(&op) {
                continue;
            }
            for command in commands {
                if let PlacementCommand::DeleteItem(node) = command
                    && !self.restored_item_deletions.contains(&(*node, op))
                {
                    self.active_item_deletions
                        .entry(*node)
                        .or_default()
                        .insert(op);
                }
            }
        }
        self.stage = ItemReplayStage::GoBackUndoRestore { cursor: None };
    }

    fn step_go_back_undo_restore(
        &mut self,
        mut cursor: Option<OpId>,
        budget: usize,
        cancel: &CancelHandle,
        units: &mut usize,
    ) {
        let iter = match cursor {
            None => self.history.legacy.range(..).rev(),
            Some(last) => self
                .history
                .legacy
                .range((Bound::Unbounded, Bound::Excluded(last)))
                .rev(),
        };
        for (&edit_id, edit) in iter {
            if *units >= budget || cancel.is_cancelled() {
                self.stage = ItemReplayStage::GoBackUndoRestore { cursor };
                return;
            }
            cursor = Some(edit_id);
            *units += 1;
            if self.history.legacy_pending.contains(&edit_id)
                || self.go_back_undone.contains(&edit_id)
            {
                continue;
            }
            match edit.change {
                Change::Undo { target } => {
                    self.go_back_undone.insert(target);
                }
                Change::Restore { deletion } => {
                    self.go_back_restored.insert(deletion);
                }
                _ => {}
            }
        }
        self.stage = ItemReplayStage::MirroredReorderCmds { cursor: None };
    }

    fn step_mirrored_reorder_cmds(
        &mut self,
        mut cursor: Option<OpId>,
        budget: usize,
        cancel: &CancelHandle,
        units: &mut usize,
    ) {
        let range = match cursor {
            None => self.history.legacy.range(..),
            Some(last) => self
                .history
                .legacy
                .range((Bound::Excluded(last), Bound::Unbounded)),
        };
        for (&edit_id, edit) in range {
            if *units >= budget || cancel.is_cancelled() {
                self.stage = ItemReplayStage::MirroredReorderCmds { cursor };
                return;
            }
            cursor = Some(edit_id);
            *units += 1;
            if self.history.legacy_pending.contains(&edit_id)
                || self.go_back_undone.contains(&edit_id)
                || !matches!(edit.content(), Change::Move { .. })
            {
                continue;
            }
            if let Some(&(cmd_id, LegacyRole::Mirror | LegacyRole::CompatibilityOnly)) =
                self.history.members.get(&edit_id)
                && !self.history.graph_pending.contains(&cmd_id)
                && !self.undone.contains(&OperationId::Graph(cmd_id))
            {
                self.mirrored_reorder_cmds.insert(cmd_id);
            }
        }
        self.stage = if self.mirrored_reorder_cmds.is_empty() {
            ItemReplayStage::ReplayV1 { cursor: None }
        } else {
            ItemReplayStage::MinimalReorders { cursor: None }
        };
    }

    fn step_minimal_reorders(
        &mut self,
        mut cursor: Option<GraphOpId>,
        budget: usize,
        cancel: &CancelHandle,
        units: &mut usize,
    ) {
        let causal = CausalGraph {
            history: self.history,
        };
        let range = match cursor {
            None => self.mirrored_reorder_cmds.range(..),
            Some(last) => self
                .mirrored_reorder_cmds
                .range((Bound::Excluded(last), Bound::Unbounded)),
        };
        for &cmd_id in range {
            if *units >= budget || cancel.is_cancelled() {
                self.stage = ItemReplayStage::MinimalReorders { cursor };
                return;
            }
            cursor = Some(cmd_id);
            *units += 1;
            let dominated = self.mirrored_reorder_cmds.iter().any(|&other| {
                other != cmd_id
                    && causal.depends_on(OperationId::Graph(cmd_id), OperationId::Graph(other))
            });
            if !dominated {
                self.minimal_reorders.push(cmd_id);
            }
        }
        self.stage = if self.minimal_reorders.is_empty() {
            ItemReplayStage::ReplayV1 { cursor: None }
        } else {
            ItemReplayStage::TranslatedEdits { cursor: None }
        };
    }

    fn step_translated_edits(
        &mut self,
        mut cursor: Option<OpId>,
        budget: usize,
        cancel: &CancelHandle,
        units: &mut usize,
    ) {
        let causal = CausalGraph {
            history: self.history,
        };
        let range = match cursor {
            None => self.applicable_legacy.range(..),
            Some(last) => self
                .applicable_legacy
                .range((Bound::Excluded(last), Bound::Unbounded)),
        };
        for &edit_id in range {
            if *units >= budget || cancel.is_cancelled() {
                self.stage = ItemReplayStage::TranslatedEdits { cursor };
                return;
            }
            cursor = Some(edit_id);
            *units += 1;
            if self.history.members.contains_key(&edit_id)
                || self.undone.contains(&OperationId::Legacy(edit_id))
            {
                continue;
            }
            let Some(edit) = self.history.legacy.get(&edit_id) else {
                continue;
            };
            let has_after_anchor = match edit.content() {
                Change::Create { place, .. }
                | Change::CreateWork { place, .. }
                | Change::CreateWithText { place, .. }
                | Change::Move { place, .. } => place.after.is_some(),
                Change::Split { .. } => true,
                _ => false,
            };
            if has_after_anchor
                && !self.minimal_reorders.iter().any(|&cmd| {
                    causal.depends_on(OperationId::Graph(cmd), OperationId::Legacy(edit_id))
                })
            {
                self.translated_edits.insert(edit_id);
            }
        }
        self.stage = ItemReplayStage::ReplayV1 { cursor: None };
    }

    fn step_replay_v1(
        &mut self,
        mut cursor: Option<OpId>,
        budget: usize,
        cancel: &CancelHandle,
        units: &mut usize,
    ) {
        let causal = CausalGraph {
            history: self.history,
        };
        let range = match cursor {
            None => self.applicable_legacy.range(..),
            Some(last) => self
                .applicable_legacy
                .range((Bound::Excluded(last), Bound::Unbounded)),
        };
        for &edit_id in range {
            if *units >= budget || cancel.is_cancelled() {
                self.stage = ItemReplayStage::ReplayV1 { cursor };
                return;
            }
            cursor = Some(edit_id);
            *units += 1;
            let Some(edit) = self.history.legacy.get(&edit_id) else {
                continue;
            };
            let op = OperationId::Legacy(edit_id);
            let active = !self.undone.contains(&op);
            let skip_order = self.translated_edits.contains(&edit_id);
            let owner_cmd = self
                .history
                .members
                .get(&edit_id)
                .filter(|(_, role)| *role == LegacyRole::Canonical)
                .map(|(cmd_id, _)| *cmd_id);

            let blocked = |node: NodeId| {
                self.active_item_deletions
                    .get(&node)
                    .is_some_and(|dels| dels.iter().any(|&del_op| !causal.depends_on(del_op, op)))
            };

            let content = edit.content();
            match content {
                Change::Create { node, place } => {
                    let suppress_position = owner_cmd.is_some_and(|cmd_id| {
                        self.canonical_overridden_placements
                            .contains(&(cmd_id, PlacementId::Legacy(*node)))
                    });
                    self.v1
                        .create(op, *node, *place, active, suppress_position, skip_order);
                }
                Change::CreateWork { place, edition } => {
                    let node = NodeId::Note(edit_id);
                    let suppress_position = owner_cmd.is_some_and(|cmd_id| {
                        self.canonical_overridden_placements
                            .contains(&(cmd_id, PlacementId::Legacy(node)))
                    });
                    self.v1
                        .create(op, node, *place, active, suppress_position, skip_order);
                    self.v1
                        .insert_text(edit_id, node, None, edition.title().to_owned(), active);
                }
                Change::CreateWithText { place, text, .. } => {
                    let node = NodeId::Note(edit_id);
                    let suppress_position = owner_cmd.is_some_and(|cmd_id| {
                        self.canonical_overridden_placements
                            .contains(&(cmd_id, PlacementId::Legacy(node)))
                    });
                    self.v1
                        .create(op, node, *place, active, suppress_position, skip_order);
                    self.v1
                        .insert_text(edit_id, node, None, text.clone(), active);
                }
                Change::InsertText { node, after, text } => {
                    let owner = self
                        .v1
                        .insert_text(edit_id, *node, *after, text.clone(), active);
                    if active {
                        self.text_edits_per_item.entry(owner).or_default().push(op);
                    }
                }
                Change::Split { right, .. } if !active => {
                    self.v1.nodes.entry(*right).or_default();
                }
                _ if !active => {}
                Change::Move { node, place } => {
                    self.v1.move_node_op(op, *node, *place, skip_order);
                }
                Change::Split { at, right } => {
                    if let Some(owner) = self.v1.tokens.get(at).map(|token| token.owner)
                        && !blocked(owner)
                    {
                        self.v1.split(op, owner, *at, *right, skip_order);
                    } else {
                        self.v1.nodes.entry(*right).or_default();
                    }
                }
                Change::Join { left, right } => {
                    let owner = self.v1.resolve(*left);
                    if !blocked(owner) && !blocked(*right) {
                        self.v1.join(op, owner, *right);
                    }
                }
                Change::EditText { token, text } => {
                    if let Some(tok) = self.v1.tokens.get_mut(token) {
                        tok.assign(&causal, op, text.clone());
                        self.text_edits_per_item
                            .entry(tok.owner)
                            .or_default()
                            .push(op);
                    }
                }
                _ => {}
            }
        }
        if self.translated_edits.is_empty() {
            self.stage = ItemReplayStage::CollectV1Candidates { index: 0 };
        } else {
            self.translate_state = Some(TranslateGoBackState::default());
            self.stage = ItemReplayStage::TranslatePrepNonTranslated { index: 0 };
        }
    }

    fn step_translate_prep_non_translated(
        &mut self,
        mut index: usize,
        budget: usize,
        cancel: &CancelHandle,
        units: &mut usize,
    ) {
        let state = self
            .translate_state
            .as_mut()
            .expect("translate_state initialized");
        while index < self.v1.position_events.len() {
            if *units >= budget || cancel.is_cancelled() {
                self.stage = ItemReplayStage::TranslatePrepNonTranslated { index };
                return;
            }
            let event = &self.v1.position_events[index];
            index += 1;
            *units += 1;
            if let OperationId::Legacy(edit_id) = event.op
                && self.translated_edits.contains(&edit_id)
            {
                continue;
            }
            let parent = event.parent.map_or(Parent::Root, Parent::Item);
            let order = self.v1.order_key_for(event.parent, event.node, event.op);
            state
                .non_translated_keys
                .entry(event.op)
                .or_default()
                .push((event.node, parent, order));
        }
        self.stage = ItemReplayStage::TranslatePrepCommands { cursor: None };
    }

    fn step_translate_prep_commands(
        &mut self,
        mut cursor: Option<GraphOpId>,
        budget: usize,
        cancel: &CancelHandle,
        units: &mut usize,
    ) {
        let state = self
            .translate_state
            .as_mut()
            .expect("translate_state initialized");
        let range = match cursor {
            None => self.decoded_commands.range(..),
            Some(last) => self
                .decoded_commands
                .range((Bound::Excluded(last), Bound::Unbounded)),
        };
        for (&cmd_id, _) in range {
            if *units >= budget || cancel.is_cancelled() {
                self.stage = ItemReplayStage::TranslatePrepCommands { cursor };
                return;
            }
            cursor = Some(cmd_id);
            *units += 1;
            if self.undone.contains(&OperationId::Graph(cmd_id)) {
                continue;
            }
            if let Some(last_member) = self
                .history
                .commands
                .get(&cmd_id)
                .and_then(|cmd| cmd.legacy.last())
            {
                state
                    .cmd_after_legacy
                    .entry(last_member.id)
                    .or_default()
                    .push(cmd_id);
            } else {
                state.legacy_free_cmds.push(cmd_id);
            }
        }
        self.stage = ItemReplayStage::TranslatePrepDeletions { cursor: None };
    }

    fn step_translate_prep_deletions(
        &mut self,
        mut cursor: Option<OpId>,
        budget: usize,
        cancel: &CancelHandle,
        units: &mut usize,
    ) {
        let state = self
            .translate_state
            .as_mut()
            .expect("translate_state initialized");
        let range = match cursor {
            None => self.history.legacy.range(..),
            Some(last) => self
                .history
                .legacy
                .range((Bound::Excluded(last), Bound::Unbounded)),
        };
        for (&id, edit) in range {
            if *units >= budget || cancel.is_cancelled() {
                self.stage = ItemReplayStage::TranslatePrepDeletions { cursor };
                return;
            }
            cursor = Some(id);
            *units += 1;
            if self.history.legacy_pending.contains(&id)
                || self.go_back_undone.contains(&id)
                || self.go_back_restored.contains(&id)
            {
                continue;
            }
            if let Change::Delete { members } = &edit.change {
                state.go_back_deletions.push((id, members));
            }
        }
        self.stage = ItemReplayStage::TranslateReplayGoBack { cursor: None };
    }

    fn step_translate_replay_go_back(
        &mut self,
        mut cursor: Option<OpId>,
        budget: usize,
        cancel: &CancelHandle,
        units: &mut usize,
    ) {
        let causal = CausalGraph {
            history: self.history,
        };
        let state = self
            .translate_state
            .as_mut()
            .expect("translate_state initialized");

        while *units < budget && !cancel.is_cancelled() {
            let next_entry = match cursor {
                None => self.history.legacy.iter().next(),
                Some(last) => self
                    .history
                    .legacy
                    .range((Bound::Excluded(last), Bound::Unbounded))
                    .next(),
            };
            let Some((&edit_id, edit)) = next_entry else {
                self.translate_state = None;
                self.stage = ItemReplayStage::CollectV1Candidates { index: 0 };
                return;
            };

            if self.history.legacy_pending.contains(&edit_id) {
                cursor = Some(edit_id);
                *units += 1;
                continue;
            }

            if state.free_idx < state.legacy_free_cmds.len()
                && state.legacy_free_cmds[state.free_idx].clock < edit_id.clock
            {
                let cmd_id = state.legacy_free_cmds[state.free_idx];
                apply_cmd_keys(&self.decoded_commands, cmd_id, &mut state.graph_keys);
                state.free_idx += 1;
                *units += 1;
                continue;
            }

            cursor = Some(edit_id);
            *units += 1;

            let op = OperationId::Legacy(edit_id);
            let active = !self.go_back_undone.contains(&edit_id);
            let blocked = |node: NodeId| {
                state.go_back_deletions.iter().any(|&(deletion, members)| {
                    members.contains(&node) && !causal.depends_on(OperationId::Legacy(deletion), op)
                })
            };

            let mut moved_or_created: Option<(NodeId, Option<NodeId>)> = None;
            match edit.content() {
                Change::Create { node, place } => {
                    state
                        .go_back
                        .create(op, *node, *place, active, false, false);
                    if active {
                        moved_or_created = Some((*node, place.after));
                    }
                }
                Change::CreateWork { place, edition } => {
                    let node = NodeId::Note(edit_id);
                    state.go_back.create(op, node, *place, active, false, false);
                    state.go_back.insert_text(
                        edit_id,
                        node,
                        None,
                        edition.title().to_owned(),
                        active,
                    );
                    if active {
                        moved_or_created = Some((node, place.after));
                    }
                }
                Change::CreateWithText { place, text, .. } => {
                    let node = NodeId::Note(edit_id);
                    state.go_back.create(op, node, *place, active, false, false);
                    state
                        .go_back
                        .insert_text(edit_id, node, None, text.clone(), active);
                    if active {
                        moved_or_created = Some((node, place.after));
                    }
                }
                Change::InsertText { node, after, text } => {
                    state
                        .go_back
                        .insert_text(edit_id, *node, *after, text.clone(), active);
                }
                Change::Split { right, .. } if !active => {
                    state.go_back.nodes.entry(*right).or_default();
                }
                _ if !active => {}
                Change::Move { node, place } => {
                    if state.go_back.move_node_v1_forest(*node, *place, false) {
                        moved_or_created = Some((*node, place.after));
                    }
                }
                Change::Split { at, right } => {
                    if let Some(owner) = state.go_back.tokens.get(at).map(|token| token.owner)
                        && !blocked(owner)
                    {
                        state.go_back.split(op, owner, *at, *right, false);
                        moved_or_created = Some((*right, Some(owner)));
                    } else {
                        state.go_back.nodes.entry(*right).or_default();
                    }
                }
                Change::Join { left, right } => {
                    let owner = state.go_back.resolve(*left);
                    if !blocked(owner) && !blocked(*right) {
                        state.go_back.join(op, owner, *right);
                    }
                }
                _ => {}
            }

            if let Some(cmds) = state.cmd_after_legacy.get(&edit_id) {
                for &cmd_id in cmds {
                    apply_cmd_keys(&self.decoded_commands, cmd_id, &mut state.graph_keys);
                }
            }

            if self.translated_edits.contains(&edit_id) {
                if let Some((node, raw_after)) = moved_or_created {
                    let go_back_parent = state.go_back.parent(node);
                    let target_parent = go_back_parent.map_or(Parent::Root, Parent::Item);
                    if let Some(siblings) = state.go_back.order.get(&go_back_parent)
                        && let Some(idx) = siblings.iter().position(|&id| id == node)
                    {
                        let left_key = if idx > 0 && Some(siblings[idx - 1]) == raw_after {
                            state
                                .graph_keys
                                .get(&siblings[idx - 1])
                                .filter(|(p, _)| *p == target_parent)
                                .map(|(_, k)| k.clone())
                        } else {
                            None
                        };
                        let right_key = siblings[idx + 1..].iter().find_map(|sib| {
                            let (p, k) = state.graph_keys.get(sib)?;
                            if *p == target_parent && left_key.as_ref().is_none_or(|lk| k > lk) {
                                Some(k.clone())
                            } else {
                                None
                            }
                        });
                        let order = match (&left_key, &right_key) {
                            (Some(left), Some(right)) => OrderKey::between(Some(left), Some(right)),
                            (Some(left), None) => OrderKey::between(Some(left), None),
                            (None, Some(right)) => OrderKey::between(None, Some(right)),
                            (None, None) => {
                                let max_key = state
                                    .graph_keys
                                    .values()
                                    .filter(|(p, _)| *p == target_parent)
                                    .map(|(_, k)| k)
                                    .max();
                                OrderKey::between(max_key, None)
                            }
                        };
                        state
                            .graph_keys
                            .insert(node, (target_parent, order.clone()));
                        self.translated_orders.insert((op, node), order);
                    }
                }
            } else if let Some(entries) = state.non_translated_keys.get(&op) {
                for (node, parent, order) in entries {
                    state.graph_keys.insert(*node, (*parent, order.clone()));
                }
            }
        }
        self.stage = ItemReplayStage::TranslateReplayGoBack { cursor };
    }

    fn step_collect_v1_candidates(
        &mut self,
        mut index: usize,
        budget: usize,
        cancel: &CancelHandle,
        units: &mut usize,
    ) {
        while index < self.v1.position_events.len() {
            if *units >= budget || cancel.is_cancelled() {
                self.stage = ItemReplayStage::CollectV1Candidates { index };
                return;
            }
            let event = &self.v1.position_events[index];
            index += 1;
            *units += 1;
            let placement_id = PlacementId::Legacy(event.node);
            self.placement_children
                .entry(placement_id)
                .or_insert(event.node);
            self.placement_created_by
                .entry(placement_id)
                .or_insert(event.op);
            let order = self
                .translated_orders
                .get(&(event.op, event.node))
                .cloned()
                .unwrap_or_else(|| self.v1.order_key_for(event.parent, event.node, event.op));
            let parent = event.parent.map_or(Parent::Root, Parent::Item);
            let after = event.after.map(PlacementId::Legacy);
            self.position_candidates
                .entry(placement_id)
                .or_default()
                .push((
                    event.op,
                    Position {
                        parent,
                        after,
                        order,
                    },
                ));
        }
        self.stage = ItemReplayStage::CollectGraphCandidates { cursor: None };
    }

    fn step_collect_graph_candidates(
        &mut self,
        mut cursor: Option<GraphOpId>,
        budget: usize,
        cancel: &CancelHandle,
        units: &mut usize,
    ) {
        let range = match cursor {
            None => self.decoded_commands.range(..),
            Some(last) => self
                .decoded_commands
                .range((Bound::Excluded(last), Bound::Unbounded)),
        };
        for (&cmd_id, commands) in range {
            if *units >= budget || cancel.is_cancelled() {
                self.stage = ItemReplayStage::CollectGraphCandidates { cursor };
                return;
            }
            cursor = Some(cmd_id);
            *units += 1;
            let op = OperationId::Graph(cmd_id);
            let is_undone = self.undone.contains(&op);
            for command in commands {
                match command {
                    PlacementCommand::Place(placement) => {
                        self.placement_children
                            .entry(placement.id)
                            .or_insert(placement.child);
                        self.placement_created_by.entry(placement.id).or_insert(op);
                        if is_undone {
                            let undo_op = self.undone_by.get(&op).copied().unwrap_or(op);
                            self.undone_creations.insert(placement.id, undo_op);
                        } else {
                            self.position_candidates
                                .entry(placement.id)
                                .or_default()
                                .push((op, placement.position.clone()));
                        }
                    }
                    PlacementCommand::Move { id, position } => {
                        if !is_undone {
                            if let PlacementId::Legacy(node) = *id {
                                self.placement_children.entry(*id).or_insert(node);
                            }
                            self.position_candidates
                                .entry(*id)
                                .or_default()
                                .push((op, position.clone()));
                        }
                    }
                    PlacementCommand::Remove(id)
                        if !is_undone && !self.restored_placement_removals.contains(&(*id, op)) =>
                    {
                        self.active_placement_removals
                            .entry(*id)
                            .or_default()
                            .insert(op);
                    }
                    _ => {}
                }
            }
        }
        self.stage = ItemReplayStage::BuildItems { cursor: None };
    }

    fn step_build_items(
        &mut self,
        mut cursor: Option<NodeId>,
        budget: usize,
        cancel: &CancelHandle,
        units: &mut usize,
    ) {
        let range = match cursor {
            None => self.v1.nodes.range(..),
            Some(last) => self
                .v1
                .nodes
                .range((Bound::Excluded(last), Bound::Unbounded)),
        };
        for (&id, note) in range {
            if *units >= budget || cancel.is_cancelled() {
                self.stage = ItemReplayStage::BuildItems { cursor };
                return;
            }
            cursor = Some(id);
            *units += 1;
            if note.created || !note.text.is_empty() {
                let is_live = note.created
                    && !self.active_item_deletions.contains_key(&id)
                    && !self.v1.aliases.contains_key(&id);
                let tokens: Vec<TextToken> = note
                    .text
                    .iter()
                    .filter_map(|token_id| {
                        let tok = self.v1.tokens.get(token_id)?;
                        Some(TextToken {
                            id: *token_id,
                            present: tok.present,
                            alternatives: tok
                                .text
                                .iter()
                                .map(|(origin, value)| Version {
                                    origin: *origin,
                                    value: value.clone(),
                                })
                                .collect(),
                        })
                    })
                    .collect();
                let body: String = tokens
                    .iter()
                    .filter(|token| token.present)
                    .filter_map(|token| token.alternatives.last().map(|v| v.value.as_str()))
                    .collect();
                self.items.insert(
                    id,
                    Item {
                        id,
                        lifecycle: if is_live {
                            Lifecycle::Live
                        } else {
                            Lifecycle::Removed
                        },
                        body,
                        tokens,
                    },
                );
            }
        }
        self.stage = ItemReplayStage::PartitionPlacements { cursor: None };
    }

    fn step_partition_placements(
        &mut self,
        mut cursor: Option<PlacementId>,
        budget: usize,
        cancel: &CancelHandle,
        units: &mut usize,
    ) {
        let causal = CausalGraph {
            history: self.history,
        };
        let range = match cursor {
            None => self.placement_children.range(..),
            Some(last) => self
                .placement_children
                .range((Bound::Excluded(last), Bound::Unbounded)),
        };
        for (&placement_id, &child) in range {
            if *units >= budget || cancel.is_cancelled() {
                self.stage = ItemReplayStage::PartitionPlacements { cursor };
                return;
            }
            cursor = Some(placement_id);
            *units += 1;

            let candidates = self
                .position_candidates
                .get(&placement_id)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let maximal = maximal_candidates(&causal, candidates);
            if let Some((_, last_pos)) = maximal.last().or_else(|| candidates.last()) {
                self.latest_known_position
                    .insert(placement_id, last_pos.clone());
            }

            let active_removals = self.active_placement_removals.get(&placement_id);
            let undone_creation = self.undone_creations.get(&placement_id).copied();

            if active_removals.is_some_and(|rems| !rems.is_empty()) || undone_creation.is_some() {
                self.explicitly_removed.insert(placement_id);
                let created_by = self.placement_created_by.get(&placement_id).copied();
                for (cand_op, cand_pos) in maximal {
                    if let Some(rems) = active_removals {
                        for &rem_op in rems {
                            if !causal.depends_on(rem_op, cand_op) && Some(cand_op) != created_by {
                                self.placement_conflicts.push(PlacementConflict {
                                    placement: placement_id,
                                    child,
                                    origin: cand_op,
                                    destination: cand_pos.clone(),
                                    reason: PlacementConflictReason::ConcurrentMoveWithRemoval {
                                        removal: rem_op,
                                    },
                                });
                            }
                        }
                    } else if let Some(undo_op) = undone_creation
                        && !causal.depends_on(undo_op, cand_op)
                    {
                        self.placement_conflicts.push(PlacementConflict {
                            placement: placement_id,
                            child,
                            origin: cand_op,
                            destination: cand_pos,
                            reason: PlacementConflictReason::ConcurrentMoveWithRemoval {
                                removal: undo_op,
                            },
                        });
                    }
                }
                continue;
            }

            if let Some(dels) = self.active_item_deletions.get(&child) {
                for (cand_op, cand_pos) in maximal {
                    for &del_op in dels {
                        if !causal.depends_on(del_op, cand_op) {
                            self.placement_conflicts.push(PlacementConflict {
                                placement: placement_id,
                                child,
                                origin: cand_op,
                                destination: cand_pos.clone(),
                                reason: PlacementConflictReason::DeletedItem { deletion: del_op },
                            });
                        }
                    }
                }
                continue;
            }

            if !self.is_live_item(child) {
                continue;
            }

            for (cand_op, cand_pos) in maximal {
                self.eligible_candidates
                    .push_back((cand_op, placement_id, child, cand_pos));
            }
        }

        let mut sorted: Vec<CandidateEntry> = std::mem::take(&mut self.eligible_candidates).into();
        sorted.sort_by_key(|a| std::cmp::Reverse((a.0, a.1)));
        self.eligible_candidates = sorted.into();
        self.stage = ItemReplayStage::AdmitPlacements;
    }

    fn step_admit_placements(&mut self, budget: usize, cancel: &CancelHandle, units: &mut usize) {
        while *units < budget && !cancel.is_cancelled() {
            let Some((origin, placement_id, child, position)) =
                self.eligible_candidates.pop_front()
            else {
                self.stage = ItemReplayStage::BuildPlacements { cursor: None };
                return;
            };
            *units += 1;

            if self.admitted.contains_key(&placement_id) {
                self.placement_conflicts.push(PlacementConflict {
                    placement: placement_id,
                    child,
                    origin,
                    destination: position,
                    reason: PlacementConflictReason::CompetingMove,
                });
                continue;
            }
            if let Parent::Item(parent_id) = position.parent {
                if parent_id == child {
                    self.placement_conflicts.push(PlacementConflict {
                        placement: placement_id,
                        child,
                        origin,
                        destination: position,
                        reason: PlacementConflictReason::Cycle,
                    });
                    continue;
                }
                if self.active_item_deletions.contains_key(&parent_id) {
                    self.placement_conflicts.push(PlacementConflict {
                        placement: placement_id,
                        child,
                        origin,
                        destination: position,
                        reason: PlacementConflictReason::DeletedParent { parent: parent_id },
                    });
                    continue;
                }
                if !self.is_live_item(parent_id) {
                    self.placement_conflicts.push(PlacementConflict {
                        placement: placement_id,
                        child,
                        origin,
                        destination: position,
                        reason: PlacementConflictReason::MissingParent { parent: parent_id },
                    });
                    continue;
                }
                if dag_reaches(&self.admitted_dag, child, parent_id) {
                    self.placement_conflicts.push(PlacementConflict {
                        placement: placement_id,
                        child,
                        origin,
                        destination: position,
                        reason: PlacementConflictReason::Cycle,
                    });
                    continue;
                }
            }
            if let Parent::Item(parent_id) = position.parent {
                self.admitted_dag
                    .entry(parent_id)
                    .or_default()
                    .insert(child);
            }
            self.admitted.insert(placement_id, position);
        }
    }

    fn step_build_placements(
        &mut self,
        mut cursor: Option<PlacementId>,
        budget: usize,
        cancel: &CancelHandle,
        units: &mut usize,
    ) {
        let range = match cursor {
            None => self.placement_children.range(..),
            Some(last) => self
                .placement_children
                .range((Bound::Excluded(last), Bound::Unbounded)),
        };
        for (&placement_id, &child) in range {
            if *units >= budget || cancel.is_cancelled() {
                self.stage = ItemReplayStage::BuildPlacements { cursor };
                return;
            }
            cursor = Some(placement_id);
            *units += 1;
            if let Some(pos) = self.admitted.get(&placement_id) {
                self.placements.insert(
                    placement_id,
                    Placement {
                        id: placement_id,
                        child,
                        position: pos.clone(),
                        lifecycle: Lifecycle::Live,
                    },
                );
                self.children_by_parent
                    .entry(pos.parent)
                    .or_default()
                    .push(placement_id);
                self.placements_by_item
                    .entry(child)
                    .or_default()
                    .push(placement_id);
            } else if let Some(pos) = self.latest_known_position.get(&placement_id) {
                self.placements.insert(
                    placement_id,
                    Placement {
                        id: placement_id,
                        child,
                        position: pos.clone(),
                        lifecycle: Lifecycle::Removed,
                    },
                );
            }
        }
        self.stage = ItemReplayStage::SortChildren { cursor: None };
    }

    fn step_sort_children(
        &mut self,
        mut cursor: Option<Parent>,
        budget: usize,
        cancel: &CancelHandle,
        units: &mut usize,
    ) {
        let range = match cursor {
            None => self.children_by_parent.range_mut(..),
            Some(last) => self
                .children_by_parent
                .range_mut((Bound::Excluded(last), Bound::Unbounded)),
        };
        for (&parent, siblings) in range {
            if *units >= budget || cancel.is_cancelled() {
                self.stage = ItemReplayStage::SortChildren { cursor };
                return;
            }
            cursor = Some(parent);
            *units += 1;
            siblings.sort_by(|a, b| {
                let pos_a = self.admitted.get(a);
                let pos_b = self.admitted.get(b);
                (pos_a.map(|p| &p.order), a).cmp(&(pos_b.map(|p| &p.order), b))
            });
        }
        self.stage = ItemReplayStage::SortItemPlacements { cursor: None };
    }

    fn step_sort_item_placements(
        &mut self,
        mut cursor: Option<NodeId>,
        budget: usize,
        cancel: &CancelHandle,
        units: &mut usize,
    ) {
        let range = match cursor {
            None => self.placements_by_item.range_mut(..),
            Some(last) => self
                .placements_by_item
                .range_mut((Bound::Excluded(last), Bound::Unbounded)),
        };
        for (&item_id, list) in range {
            if *units >= budget || cancel.is_cancelled() {
                self.stage = ItemReplayStage::SortItemPlacements { cursor };
                return;
            }
            cursor = Some(item_id);
            *units += 1;
            list.sort();
        }
        self.bfs_queue.push_back(Parent::Root);
        self.stage = ItemReplayStage::ReachabilityBfs { current: None };
    }

    fn step_reachability_bfs(
        &mut self,
        mut current: Option<(Parent, usize)>,
        budget: usize,
        cancel: &CancelHandle,
        units: &mut usize,
    ) {
        while *units < budget && !cancel.is_cancelled() {
            if let Some((parent, idx)) = current {
                if let Some(children) = self.children_by_parent.get(&parent)
                    && idx < children.len()
                {
                    let placement_id = children[idx];
                    current = Some((parent, idx + 1));
                    *units += 1;
                    if let Some(placement) = self.placements.get(&placement_id)
                        && self.reachable_from_root.insert(placement.child)
                    {
                        self.bfs_queue.push_back(Parent::Item(placement.child));
                    }
                    continue;
                }
                current = None;
            }
            let Some(next_parent) = self.bfs_queue.pop_front() else {
                self.stage = ItemReplayStage::UnfiledRoots { cursor: None };
                return;
            };
            if self
                .children_by_parent
                .get(&next_parent)
                .is_some_and(|c| !c.is_empty())
            {
                current = Some((next_parent, 0));
            } else {
                *units += 1;
            }
        }
        self.stage = ItemReplayStage::ReachabilityBfs { current };
    }

    fn step_unfiled_roots(
        &mut self,
        mut cursor: Option<NodeId>,
        budget: usize,
        cancel: &CancelHandle,
        units: &mut usize,
    ) {
        let range = match cursor {
            None => self.items.range(..),
            Some(last) => self.items.range((Bound::Excluded(last), Bound::Unbounded)),
        };
        for (&item_id, item) in range {
            if *units >= budget || cancel.is_cancelled() {
                self.stage = ItemReplayStage::UnfiledRoots { cursor };
                return;
            }
            cursor = Some(item_id);
            *units += 1;
            if item.lifecycle == Lifecycle::Live
                && self
                    .placements_by_item
                    .get(&item_id)
                    .is_none_or(Vec::is_empty)
            {
                self.unfiled_roots.push(item_id);
            }
        }
        self.stage = ItemReplayStage::ItemConflicts { cursor: None };
    }

    fn step_item_conflicts(
        &mut self,
        mut cursor: Option<NodeId>,
        budget: usize,
        cancel: &CancelHandle,
        units: &mut usize,
    ) -> bool {
        let causal = CausalGraph {
            history: self.history,
        };
        let range = match cursor {
            None => self.active_item_deletions.range(..),
            Some(last) => self
                .active_item_deletions
                .range((Bound::Excluded(last), Bound::Unbounded)),
        };
        for (&item_id, dels) in range {
            if *units >= budget || cancel.is_cancelled() {
                self.stage = ItemReplayStage::ItemConflicts { cursor };
                return false;
            }
            cursor = Some(item_id);
            *units += 1;
            if let Some(edits) = self.text_edits_per_item.get(&item_id) {
                for &edit_op in edits {
                    for &del_op in dels {
                        if !causal.depends_on(del_op, edit_op) {
                            self.item_conflicts.push(ItemConflict {
                                item: item_id,
                                deletion: del_op,
                                edit: edit_op,
                            });
                        }
                    }
                }
            }
        }
        true
    }

    fn finish(&mut self) -> ItemGraph {
        self.stage = ItemReplayStage::Done;
        self.placement_conflicts.sort_by(|a, b| {
            (a.placement, a.origin, &a.reason).cmp(&(b.placement, b.origin, &b.reason))
        });
        self.item_conflicts
            .sort_by_key(|a| (a.item, a.deletion, a.edit));

        ItemGraph {
            items: std::mem::take(&mut self.items),
            placements: std::mem::take(&mut self.placements),
            admitted: std::mem::take(&mut self.admitted),
            children_by_parent: std::mem::take(&mut self.children_by_parent),
            placements_by_item: std::mem::take(&mut self.placements_by_item),
            aliases: std::mem::take(&mut self.v1.aliases),
            active_item_deletions: std::mem::take(&mut self.active_item_deletions),
            active_placement_removals: std::mem::take(&mut self.active_placement_removals),
            explicitly_removed: std::mem::take(&mut self.explicitly_removed),
            reachable_from_root: std::mem::take(&mut self.reachable_from_root),
            unfiled_roots: std::mem::take(&mut self.unfiled_roots),
            pending_items: std::mem::take(&mut self.pending_items),
            placement_conflicts: std::mem::take(&mut self.placement_conflicts),
            item_conflicts: std::mem::take(&mut self.item_conflicts),
            undone: std::mem::take(&mut self.undone),
        }
    }
}

fn apply_cmd_keys(
    decoded_commands: &BTreeMap<GraphOpId, Vec<PlacementCommand>>,
    cmd_id: GraphOpId,
    keys: &mut BTreeMap<NodeId, (Parent, OrderKey)>,
) {
    if let Some(commands) = decoded_commands.get(&cmd_id) {
        for command in commands {
            match command {
                PlacementCommand::Place(placement) => {
                    if let PlacementId::Legacy(node) = placement.id {
                        keys.insert(
                            node,
                            (placement.position.parent, placement.position.order.clone()),
                        );
                    }
                }
                PlacementCommand::Move {
                    id: PlacementId::Legacy(node),
                    position,
                } => {
                    keys.insert(*node, (position.parent, position.order.clone()));
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod r124_tests;
