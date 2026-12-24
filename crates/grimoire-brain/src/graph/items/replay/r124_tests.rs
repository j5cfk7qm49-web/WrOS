use std::collections::{BTreeMap, BTreeSet, VecDeque};

use crate::graph::items::{
    Item, ItemConflict, ItemGraph, ItemsError, OrderKey, PAYLOAD_VERSION, Parent, Placement,
    PlacementCommand, PlacementConflict, PlacementConflictReason, PlacementId, Position, TextToken,
    create_item_command, delete_item_command, move_placement_command, place_existing_command,
    remove_placement_command, restore_item_command, restore_placement_command, undo_command,
};
use crate::graph::publication::{
    Command, Domain, ENVELOPE_VERSION, History, LegacyMember, LegacyRole, Subchange,
};
use crate::graph::query::CancelHandle;
use crate::graph::step::{StepStatus, UNBOUNDED, run_to_completion};
use crate::graph::{Creation, GraphOpId, LibraryId, Lifecycle, OperationId, Version};
use crate::model::{Change, Edit, NodeId, OpId, Place};

use super::{
    CausalGraph, ItemReplayStepper, V1Replay, collect_pending_items, dag_reaches,
    go_back_undo_and_restore, op_device, translate_v1_positions_against_go_back,
};

const LIB: LibraryId = LibraryId(13201);
const DEV_A: u64 = 11;
const DEV_B: u64 = 22;
const DEV_C: u64 = 33;

const CHUNK_SIZES: [usize; 7] = [1, 2, 3, 7, 32, 128, UNBOUNDED];

/// Reference `maximal_candidates` moved from `items::replay` once
/// `ItemReplayStepper` made maximal search resumable.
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

/// Verbatim copy of the pre-stepper monolithic `ItemGraph::replay` body,
/// kept as the equivalence oracle for round 132.
fn replay_reference(history: &History) -> Result<ItemGraph, ItemsError> {
    let mut decoded_commands: BTreeMap<GraphOpId, Vec<PlacementCommand>> = BTreeMap::new();
    for (&cmd_id, command) in &history.commands {
        if history.graph_pending.contains(&cmd_id) {
            continue;
        }
        let mut decoded = Vec::new();
        for subchange in &command.changes {
            if subchange.domain == Domain::Items {
                decoded.push(subchange.decode::<PlacementCommand>(Domain::Items, PAYLOAD_VERSION)?);
            }
        }
        decoded_commands.insert(cmd_id, decoded);
    }

    let causal = CausalGraph { history };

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

    let mut canonical_overridden_placements: BTreeSet<(GraphOpId, PlacementId)> = BTreeSet::new();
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
                            if causal.depends_on(op, target_op) && edit_id.device == target.device {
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
                    canonical_overridden_placements.contains(&(cmd_id, PlacementId::Legacy(*node)))
                });
                v1.create(op, *node, *place, active, suppress_position, skip_order);
            }
            Change::CreateWork { place, edition } => {
                let node = NodeId::Note(edit_id);
                let suppress_position = owner_cmd.is_some_and(|cmd_id| {
                    canonical_overridden_placements.contains(&(cmd_id, PlacementId::Legacy(node)))
                });
                v1.create(op, node, *place, active, suppress_position, skip_order);
                v1.insert_text(edit_id, node, None, edition.title().to_owned(), active);
            }
            Change::CreateWithText { place, text, .. } => {
                let node = NodeId::Note(edit_id);
                let suppress_position = owner_cmd.is_some_and(|cmd_id| {
                    canonical_overridden_placements.contains(&(cmd_id, PlacementId::Legacy(node)))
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

    placement_conflicts.sort_by(|a, b| {
        (a.placement, a.origin, &a.reason).cmp(&(b.placement, b.origin, &b.reason))
    });
    item_conflicts.sort_by_key(|a| (a.item, a.deletion, a.edit));

    Ok(ItemGraph {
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

/// Lightweight in-memory history builder for unit tests.
#[derive(Default, Clone)]
struct MemHistory {
    legacy: BTreeMap<OpId, Edit>,
    commands: BTreeMap<GraphOpId, Command>,
}

impl MemHistory {
    fn history(&self) -> History {
        History::new(self.legacy.clone(), self.commands.clone()).unwrap()
    }

    fn next_v1(&self, device: u64) -> (OpId, BTreeSet<OpId>) {
        let h = self.history();
        let max_v1 = h.legacy.keys().next_back().map_or(0, |op| op.clock);
        let (_, deps) = h.next_legacy(device).unwrap();
        (
            OpId {
                clock: max_v1 + 1,
                device,
            },
            deps,
        )
    }

    fn append_v1(&mut self, device: u64, change: Change) -> OpId {
        let (id, dependencies) = self.next_v1(device);
        self.legacy.insert(
            id,
            Edit {
                id,
                dependencies,
                change,
            },
        );
        id
    }

    fn append_v1_with_deps(
        &mut self,
        id: OpId,
        dependencies: BTreeSet<OpId>,
        change: Change,
    ) -> OpId {
        self.legacy.insert(
            id,
            Edit {
                id,
                dependencies,
                change,
            },
        );
        id
    }

    fn apply_prepared(&mut self, prepared: crate::graph::items::PreparedCommand) -> GraphOpId {
        for edit in prepared.legacy {
            self.legacy.insert(edit.id, edit);
        }
        let id = prepared.command.id;
        self.commands.insert(id, prepared.command);
        id
    }

    fn append_raw_cmd(
        &mut self,
        id: GraphOpId,
        dependencies: BTreeSet<OperationId>,
        cmds: Vec<PlacementCommand>,
        legacy: Vec<LegacyMember>,
    ) {
        let changes = cmds
            .into_iter()
            .map(|c| Subchange::encode(Domain::Items, PAYLOAD_VERSION, &c).unwrap())
            .collect();
        self.commands.insert(
            id,
            Command {
                version: ENVELOPE_VERSION,
                library: LIB,
                id,
                dependencies,
                changes,
                legacy,
            },
        );
    }

    fn merge_from(&mut self, other: &Self) {
        for (&k, v) in &other.legacy {
            self.legacy.entry(k).or_insert_with(|| v.clone());
        }
        for (&k, v) in &other.commands {
            self.commands.entry(k).or_insert_with(|| v.clone());
        }
    }
}

/// Complex multi-writer history exercising pending edits/commands, canonical v1
/// members with pending parent commands, v1 Undo + Undo-of-Undo, graph Undo of
/// canonical members and Place, Restore/RestoreItem/RestorePlacement, deletions
/// with concurrent text edits and placements, competing moves, cycles, deleted
/// and missing parents, Unfiled roots, shared items, splits, and joins.
fn build_complex_history() -> History {
    let mut a = MemHistory::default();

    // Base v1 notes: A (with split + join), B, C.
    let a_op = a.append_v1(
        DEV_A,
        Change::CreateWithText {
            place: Place::default(),
            text: "Alpha".into(),
            tag: None,
        },
    );
    let node_a = NodeId::Note(a_op);
    let a_tok2 = a.append_v1(
        DEV_A,
        Change::InsertText {
            node: node_a,
            after: Some(a_op),
            text: " beta".into(),
        },
    );
    let split_right = NodeId::Note(OpId {
        clock: 1000,
        device: DEV_A,
    });
    a.append_v1(
        DEV_A,
        Change::Split {
            at: a_tok2,
            right: split_right,
        },
    );
    let b_op = a.append_v1(
        DEV_A,
        Change::CreateWithText {
            place: Place {
                parent: None,
                after: Some(node_a),
            },
            text: "Bravo".into(),
            tag: None,
        },
    );
    let node_b = NodeId::Note(b_op);
    let c_op = a.append_v1(
        DEV_A,
        Change::CreateWithText {
            place: Place {
                parent: Some(node_a),
                after: None,
            },
            text: "Charlie".into(),
            tag: None,
        },
    );
    let node_c = NodeId::Note(c_op);

    // Join split_right back into node_a (creates an alias).
    let join_extra = a.append_v1(
        DEV_A,
        Change::CreateWithText {
            place: Place {
                parent: None,
                after: Some(split_right),
            },
            text: "ToJoin".into(),
            tag: None,
        },
    );
    let node_join = NodeId::Note(join_extra);
    a.append_v1(
        DEV_A,
        Change::Join {
            left: split_right,
            right: node_join,
        },
    );

    // v1 Undo + Undo-of-Undo on a text edit.
    let edit_op = a.append_v1(
        DEV_A,
        Change::EditText {
            token: a_op,
            text: "Alpha!".into(),
        },
    );
    let undo1 = a.append_v1(DEV_A, Change::Undo { target: edit_op });
    let _undo2 = a.append_v1(DEV_A, Change::Undo { target: undo1 });

    // v1 Delete + Restore on node_c.
    let del_c = a.append_v1(
        DEV_A,
        Change::Delete {
            members: BTreeSet::from([node_c]),
        },
    );
    let _restore_c = a.append_v1(DEV_A, Change::Restore { deletion: del_c });

    // Graph create_item + place_existing (shared item under node_a and root).
    let prep_d = create_item_command(
        &a.history(),
        LIB,
        DEV_A,
        Parent::Root,
        None,
        "Delta".into(),
        None,
    )
    .unwrap();
    let node_d = prep_d.created_item.unwrap();
    let place_d = prep_d.created_placement.unwrap();
    let _cmd_d = a.apply_prepared(prep_d);

    let prep_d_shared =
        place_existing_command(&a.history(), LIB, DEV_A, node_d, Parent::Item(node_a), None)
            .unwrap();
    let place_d_shared = prep_d_shared.created_placement.unwrap();
    let _cmd_d_shared = a.apply_prepared(prep_d_shared);

    // Create item E and undo its creation via graph PlacementCommand::Undo
    // (undoes both the graph command and its canonical v1 member).
    let prep_e = create_item_command(
        &a.history(),
        LIB,
        DEV_A,
        Parent::Root,
        None,
        "Echo".into(),
        None,
    )
    .unwrap();
    let cmd_e = a.apply_prepared(prep_e);
    let prep_undo_e = undo_command(&a.history(), LIB, DEV_A, OperationId::Graph(cmd_e)).unwrap();
    let _ = a.apply_prepared(prep_undo_e);

    // Create item F, remove its only placement so it becomes an Unfiled root.
    let prep_f = create_item_command(
        &a.history(),
        LIB,
        DEV_A,
        Parent::Root,
        None,
        "Foxtrot".into(),
        None,
    )
    .unwrap();
    let place_f = prep_f.created_placement.unwrap();
    let _ = a.apply_prepared(prep_f);
    let prep_rem_f = remove_placement_command(&a.history(), LIB, DEV_A, place_f).unwrap();
    let _ = a.apply_prepared(prep_rem_f);

    // Create item G, remove its placement, then restore it.
    let prep_g = create_item_command(
        &a.history(),
        LIB,
        DEV_A,
        Parent::Root,
        None,
        "Golf".into(),
        None,
    )
    .unwrap();
    let place_g = prep_g.created_placement.unwrap();
    let _ = a.apply_prepared(prep_g);
    let prep_rem_g = remove_placement_command(&a.history(), LIB, DEV_A, place_g).unwrap();
    let cmd_rem_g = a.apply_prepared(prep_rem_g);
    let prep_rest_g = restore_placement_command(
        &a.history(),
        LIB,
        DEV_A,
        place_g,
        OperationId::Graph(cmd_rem_g),
        None,
    )
    .unwrap();
    let _ = a.apply_prepared(prep_rest_g);

    // Create item H, delete it, then restore it via RestoreItem.
    let prep_h = create_item_command(
        &a.history(),
        LIB,
        DEV_A,
        Parent::Root,
        None,
        "Hotel".into(),
        None,
    )
    .unwrap();
    let node_h = prep_h.created_item.unwrap();
    let _ = a.apply_prepared(prep_h);
    let prep_del_h = delete_item_command(&a.history(), LIB, DEV_A, node_h).unwrap();
    let cmd_del_h = a.apply_prepared(prep_del_h);
    let prep_rest_h = restore_item_command(
        &a.history(),
        LIB,
        DEV_A,
        node_h,
        OperationId::Graph(cmd_del_h),
    )
    .unwrap();
    let _ = a.apply_prepared(prep_rest_h);

    // Fork into DEV_B and DEV_C for concurrent conflicts!
    let mut b = a.clone();
    let mut c = a.clone();

    // 1. CompetingMove on place_d (B moves under node_b, C moves under node_h).
    let prep_move_b = move_placement_command(
        &b.history(),
        LIB,
        DEV_B,
        place_d,
        Parent::Item(node_b),
        None,
    )
    .unwrap();
    b.apply_prepared(prep_move_b);
    let prep_move_c = move_placement_command(
        &c.history(),
        LIB,
        DEV_C,
        place_d,
        Parent::Item(node_h),
        None,
    )
    .unwrap();
    c.apply_prepared(prep_move_c);

    // 2. Concurrent move + removal on place_d_shared.
    let prep_rem_b = remove_placement_command(&b.history(), LIB, DEV_B, place_d_shared).unwrap();
    b.apply_prepared(prep_rem_b);
    let prep_mv_c = move_placement_command(
        &c.history(),
        LIB,
        DEV_C,
        place_d_shared,
        Parent::Item(node_b),
        None,
    )
    .unwrap();
    c.apply_prepared(prep_mv_c);

    // 3. Concurrent delete + text edit + placement on node_b -> ItemConflict + DeletedItem.
    let prep_del_b = delete_item_command(&b.history(), LIB, DEV_B, node_b).unwrap();
    b.apply_prepared(prep_del_b);
    c.append_v1(
        DEV_C,
        Change::EditText {
            token: b_op,
            text: "Bravo concurrent edit".into(),
        },
    );
    let prep_place_del =
        place_existing_command(&c.history(), LIB, DEV_C, node_b, Parent::Item(node_h), None)
            .unwrap();
    c.apply_prepared(prep_place_del);

    // 4. Indirect cycle: B moves node_a under node_c (remember node_c is under node_a).
    let raw_cycle_id = GraphOpId {
        clock: 500,
        device: DEV_B,
    };
    b.append_raw_cmd(
        raw_cycle_id,
        BTreeSet::new(),
        vec![
            PlacementCommand::Move {
                id: PlacementId::Legacy(node_a),
                position: Position {
                    parent: Parent::Item(node_c),
                    after: None,
                    order: OrderKey(vec![1]),
                },
            },
            // Self-cycle on node_h
            PlacementCommand::Place(Placement {
                id: PlacementId::Created(Creation {
                    operation: raw_cycle_id,
                    slot: 0,
                }),
                child: node_h,
                position: Position {
                    parent: Parent::Item(node_h),
                    after: None,
                    order: OrderKey(vec![1]),
                },
                lifecycle: Lifecycle::Live,
            }),
            // Deleted parent (node_b will be deleted)
            PlacementCommand::Place(Placement {
                id: PlacementId::Created(Creation {
                    operation: raw_cycle_id,
                    slot: 1,
                }),
                child: node_h,
                position: Position {
                    parent: Parent::Item(node_b),
                    after: None,
                    order: OrderKey(vec![1]),
                },
                lifecycle: Lifecycle::Live,
            }),
            // Missing parent
            PlacementCommand::Place(Placement {
                id: PlacementId::Created(Creation {
                    operation: raw_cycle_id,
                    slot: 2,
                }),
                child: node_h,
                position: Position {
                    parent: Parent::Item(NodeId::Note(OpId {
                        clock: 9999,
                        device: 99,
                    })),
                    after: None,
                    order: OrderKey(vec![1]),
                },
                lifecycle: Lifecycle::Live,
            }),
        ],
        Vec::new(),
    );

    // 5. Undone Place creation with a concurrent Move (exercises undone_creations conflict).
    let place_undone_cmd = GraphOpId {
        clock: 400,
        device: DEV_B,
    };
    let place_undone_id = PlacementId::Created(Creation {
        operation: place_undone_cmd,
        slot: 0,
    });
    b.append_raw_cmd(
        place_undone_cmd,
        BTreeSet::new(),
        vec![PlacementCommand::Place(Placement {
            id: place_undone_id,
            child: node_h,
            position: Position {
                parent: Parent::Root,
                after: None,
                order: OrderKey(vec![9]),
            },
            lifecycle: Lifecycle::Live,
        })],
        Vec::new(),
    );
    let undo_place_cmd = GraphOpId {
        clock: 401,
        device: DEV_B,
    };
    b.append_raw_cmd(
        undo_place_cmd,
        BTreeSet::from([OperationId::Graph(place_undone_cmd)]),
        vec![PlacementCommand::Undo(OperationId::Graph(place_undone_cmd))],
        Vec::new(),
    );
    let move_undone_cmd = GraphOpId {
        clock: 402,
        device: DEV_C,
    };
    c.append_raw_cmd(
        move_undone_cmd,
        BTreeSet::from([OperationId::Graph(place_undone_cmd)]),
        vec![PlacementCommand::Move {
            id: place_undone_id,
            position: Position {
                parent: Parent::Item(node_a),
                after: None,
                order: OrderKey(vec![2]),
            },
        }],
        Vec::new(),
    );

    // 6. Pending legacy edit (missing legacy dep) + pending graph command with
    // canonical v1 member (missing graph dep).
    let missing_legacy = OpId {
        clock: 8888,
        device: 88,
    };
    a.append_v1_with_deps(
        OpId {
            clock: 8889,
            device: DEV_A,
        },
        BTreeSet::from([missing_legacy]),
        Change::CreateWithText {
            place: Place::default(),
            text: "PendingLegacy".into(),
            tag: None,
        },
    );
    let pending_canon_v1 = a.append_v1(
        DEV_A,
        Change::CreateWithText {
            place: Place::default(),
            text: "PendingCanonMember".into(),
            tag: None,
        },
    );
    let missing_graph = GraphOpId {
        clock: 8950,
        device: 77,
    };
    a.append_raw_cmd(
        GraphOpId {
            clock: 8951,
            device: DEV_A,
        },
        BTreeSet::from([OperationId::Graph(missing_graph)]),
        vec![PlacementCommand::Place(Placement {
            id: PlacementId::Legacy(NodeId::Note(pending_canon_v1)),
            child: NodeId::Note(pending_canon_v1),
            position: Position {
                parent: Parent::Root,
                after: None,
                order: OrderKey(vec![10]),
            },
            lifecycle: Lifecycle::Live,
        })],
        vec![LegacyMember {
            id: pending_canon_v1,
            role: LegacyRole::Canonical,
        }],
    );

    a.merge_from(&b);
    a.merge_from(&c);
    a.history()
}

/// Round-123 mirrored v1 reorder fixture: three writers mixing mirrored and
/// compatibility-only graph moves with plain rc35 Create, CreateWithText, Move,
/// Split (with `after` anchors), Join, Delete, Undo, Restore, and legacy-free
/// graph commands.
fn build_mirrored_v1_reorders_history() -> History {
    let mut old_a = MemHistory::default();

    let a_op = old_a.append_v1(
        DEV_A,
        Change::CreateWithText {
            place: Place::default(),
            text: "A".into(),
            tag: None,
        },
    );
    let a = NodeId::Note(a_op);
    let b_op = old_a.append_v1(
        DEV_A,
        Change::CreateWithText {
            place: Place {
                parent: None,
                after: Some(a),
            },
            text: "B".into(),
            tag: None,
        },
    );
    let b = NodeId::Note(b_op);
    let e_op = old_a.append_v1(
        DEV_A,
        Change::CreateWithText {
            place: Place {
                parent: None,
                after: Some(b),
            },
            text: "E".into(),
            tag: None,
        },
    );
    let e = NodeId::Note(e_op);
    let e_tok2 = old_a.append_v1(
        DEV_A,
        Change::InsertText {
            node: e,
            after: Some(e_op),
            text: " tail".into(),
        },
    );

    // A v1 Delete + Restore and a v1 Undo so go_back_undo_and_restore and
    // go_back_deletions are both non-empty.
    let tmp_op = old_a.append_v1(
        DEV_A,
        Change::CreateWithText {
            place: Place {
                parent: None,
                after: Some(e),
            },
            text: "Temp".into(),
            tag: None,
        },
    );
    let tmp = NodeId::Note(tmp_op);
    let del_tmp = old_a.append_v1(
        DEV_A,
        Change::Delete {
            members: BTreeSet::from([tmp]),
        },
    );
    let undone_op = old_a.append_v1(
        DEV_A,
        Change::CreateWithText {
            place: Place {
                parent: None,
                after: Some(a),
            },
            text: "Undone".into(),
            tag: None,
        },
    );
    old_a.append_v1(DEV_A, Change::Undo { target: undone_op });
    let restored_op = old_a.append_v1(
        DEV_A,
        Change::CreateWithText {
            place: Place {
                parent: None,
                after: Some(b),
            },
            text: "Restored".into(),
            tag: None,
        },
    );
    let restored = NodeId::Note(restored_op);
    let del_rest = old_a.append_v1(
        DEV_A,
        Change::Delete {
            members: BTreeSet::from([restored]),
        },
    );
    old_a.append_v1(DEV_A, Change::Restore { deletion: del_rest });
    let _ = del_tmp;

    let mut new_b = old_a.clone();

    // RC36 inserts C after A and moves E after C (emits Mirror/CompatibilityOnly move).
    let g_before = replay_reference(&new_b.history()).unwrap();
    let after_a = g_before
        .children(Parent::Root)
        .iter()
        .find(|p| p.child == a)
        .unwrap()
        .id;
    let prep_c = create_item_command(
        &new_b.history(),
        LIB,
        DEV_B,
        Parent::Root,
        Some(after_a),
        "C".into(),
        None,
    )
    .unwrap();
    let c = prep_c.created_item.unwrap();
    let c_place = prep_c.created_placement.unwrap();
    new_b.apply_prepared(prep_c);

    let g_mid = replay_reference(&new_b.history()).unwrap();
    let e_place = g_mid
        .children(Parent::Root)
        .iter()
        .find(|p| p.child == e)
        .unwrap()
        .id;
    let prep_move_e = move_placement_command(
        &new_b.history(),
        LIB,
        DEV_B,
        e_place,
        Parent::Root,
        Some(c_place),
    )
    .unwrap();
    new_b.apply_prepared(prep_move_e);

    // Also add a legacy-free graph command moving `restored` so
    // `legacy_free_cmds` in TranslateGoBack is exercised.
    let free_cmd_id = GraphOpId {
        clock: 30,
        device: DEV_B,
    };
    new_b.append_raw_cmd(
        free_cmd_id,
        BTreeSet::new(),
        vec![PlacementCommand::Move {
            id: PlacementId::Legacy(restored),
            position: Position {
                parent: Parent::Root,
                after: Some(c_place),
                order: OrderKey(vec![9000]),
            },
        }],
        Vec::new(),
    );

    old_a.merge_from(&new_b);
    let mut old_c = old_a.clone();

    // RC35 writer A inserts D after C, moves B after D, and splits E!
    let d_op = old_a.append_v1(
        DEV_A,
        Change::CreateWithText {
            place: Place {
                parent: None,
                after: Some(c),
            },
            text: "D".into(),
            tag: None,
        },
    );
    let d = NodeId::Note(d_op);
    old_a.append_v1(
        DEV_A,
        Change::Move {
            node: b,
            place: Place {
                parent: None,
                after: Some(d),
            },
        },
    );
    let split_e_right = NodeId::Note(OpId {
        clock: 900,
        device: DEV_A,
    });
    old_a.append_v1(
        DEV_A,
        Change::Split {
            at: e_tok2,
            right: split_e_right,
        },
    );

    // RC35 writer C concurrently inserts F after C with plain Change::Create!
    let f_node = NodeId::Note(OpId {
        clock: 901,
        device: DEV_C,
    });
    old_c.append_v1(
        DEV_C,
        Change::Create {
            node: f_node,
            place: Place {
                parent: None,
                after: Some(c),
            },
        },
    );

    old_a.merge_from(&old_c);
    // A later legacy writer uses the graph-only move as its left boundary.
    let (_, deps) = old_a.next_v1(DEV_A);
    old_a.append_v1_with_deps(
        OpId {
            clock: 31,
            device: DEV_A,
        },
        deps,
        Change::CreateWithText {
            place: Place {
                parent: None,
                after: Some(restored),
            },
            text: "After the graph move".into(),
            tag: None,
        },
    );
    old_a.history()
}

/// Combined history that exercises both the complex conflict/lifecycle graph
/// AND the round-123 mirrored v1 reorder translation in one history.
fn build_all_substages_history() -> History {
    let mut combined = MemHistory::default();
    let complex = build_complex_history();
    let mirrored = build_mirrored_v1_reorders_history();
    // Use mirrored as base and add complex-style conflict/pending/cycle/unfiled ops.
    for (&k, v) in &mirrored.legacy {
        combined.legacy.insert(k, v.clone());
    }
    for (&k, v) in &mirrored.commands {
        combined.commands.insert(k, v.clone());
    }
    // Add a pending legacy edit, an unfiled item, and an item conflict.
    let missing = OpId {
        clock: 9990,
        device: 99,
    };
    combined.append_v1_with_deps(
        OpId {
            clock: 9991,
            device: DEV_A,
        },
        BTreeSet::from([missing]),
        Change::CreateWithText {
            place: Place::default(),
            text: "Pending".into(),
            tag: None,
        },
    );
    let prep_u = create_item_command(
        &combined.history(),
        LIB,
        DEV_B,
        Parent::Root,
        None,
        "Unfiled".into(),
        None,
    )
    .unwrap();
    let place_u = prep_u.created_placement.unwrap();
    combined.apply_prepared(prep_u);
    let prep_rem_u = remove_placement_command(&combined.history(), LIB, DEV_B, place_u).unwrap();
    combined.apply_prepared(prep_rem_u);

    // Concurrent delete + text edit for ItemConflicts.
    let target_op = combined.append_v1(
        DEV_A,
        Change::CreateWithText {
            place: Place::default(),
            text: "ConflictTarget".into(),
            tag: None,
        },
    );
    let target_node = NodeId::Note(target_op);
    let mut branch = combined.clone();
    let prep_del = delete_item_command(&combined.history(), LIB, DEV_B, target_node).unwrap();
    combined.apply_prepared(prep_del);
    branch.append_v1(
        DEV_C,
        Change::EditText {
            token: target_op,
            text: "Edited concurrently".into(),
        },
    );
    combined.merge_from(&branch);
    let _ = complex;
    combined.history()
}

fn drive_with_budget_checks(history: &History, budget: usize) -> (ItemGraph, usize) {
    let cancel = CancelHandle::default();
    let mut stepper = ItemReplayStepper::new();
    let mut steps = 0usize;
    loop {
        steps += 1;
        match stepper.step(history, budget, &cancel).unwrap() {
            StepStatus::More { units } => {
                assert!(
                    units <= budget,
                    "step {steps} exceeded budget: {units} > {budget}"
                );
            }
            StepStatus::Done { value, units } => {
                assert!(
                    units <= budget,
                    "final step {steps} exceeded budget: {units} > {budget}"
                );
                return (value, steps);
            }
        }
    }
}

#[test]
fn item_stepper_matches_replay_on_complex_history_all_chunk_sizes() {
    let history = build_complex_history();
    let expected = replay_reference(&history).unwrap();

    // Sanity-check that our complex fixture actually exercises conflicts,
    // pending items, aliases, unfiled roots, and undone ops.
    assert!(!expected.pending_items.is_empty());
    assert!(!expected.aliases.is_empty());
    assert!(!expected.unfiled_roots.is_empty());
    assert!(!expected.placement_conflicts.is_empty());
    assert!(!expected.item_conflicts.is_empty());
    assert!(!expected.undone.is_empty());

    for &budget in &CHUNK_SIZES {
        let (actual, _) = drive_with_budget_checks(&history, budget);
        assert_eq!(
            actual, expected,
            "mismatch on complex history at budget={budget}"
        );
    }

    // Plain history with no mirrored reorders exercises the skip path
    // (skipping MinimalReorders, TranslatedEdits, and TranslateGoBack).
    let mut plain = MemHistory::default();
    let p1 = plain.append_v1(
        DEV_A,
        Change::CreateWithText {
            place: Place::default(),
            text: "PlainOne".into(),
            tag: None,
        },
    );
    let _p2 = plain.append_v1(
        DEV_A,
        Change::CreateWithText {
            place: Place {
                parent: None,
                after: Some(NodeId::Note(p1)),
            },
            text: "PlainTwo".into(),
            tag: None,
        },
    );
    let plain_history = plain.history();
    let plain_expected = replay_reference(&plain_history).unwrap();
    for &budget in &CHUNK_SIZES {
        let (actual, _) = drive_with_budget_checks(&plain_history, budget);
        assert_eq!(
            actual, plain_expected,
            "mismatch on plain history at budget={budget}"
        );
    }

    // Empty history also matches at every chunk size.
    let empty = History::new(BTreeMap::new(), BTreeMap::new()).unwrap();
    let empty_expected = replay_reference(&empty).unwrap();
    for &budget in &CHUNK_SIZES {
        let (actual, _) = drive_with_budget_checks(&empty, budget);
        assert_eq!(
            actual, empty_expected,
            "mismatch on empty history at budget={budget}"
        );
    }

    // Monolithic wrapper stays equivalent and keeps FULL_REPLAYS accounting.
    let before = ItemGraph::full_replays_on_this_thread();
    let wrapped = ItemGraph::replay(&history).unwrap();
    assert_eq!(ItemGraph::full_replays_on_this_thread(), before + 1);
    assert_eq!(wrapped, expected);
}

#[test]
fn item_stepper_matches_replay_on_mirrored_v1_reorders_r123() {
    let history = build_mirrored_v1_reorders_history();
    let expected = replay_reference(&history).unwrap();
    let later = PlacementId::Legacy(NodeId::Note(OpId {
        clock: 31,
        device: DEV_A,
    }));
    assert_eq!(
        expected.placement(later).unwrap().position.order,
        OrderKey(vec![9001])
    );

    for &budget in &CHUNK_SIZES {
        let (actual, _) = drive_with_budget_checks(&history, budget);
        assert_eq!(
            actual, expected,
            "mismatch on mirrored v1 reorder history at budget={budget}"
        );
    }

    let wrapped = ItemGraph::replay(&history).unwrap();
    assert_eq!(wrapped, expected);
}

#[test]
fn item_stepper_respects_budget_and_cancels_inside_every_substage() {
    let history = build_all_substages_history();
    let expected = replay_reference(&history).unwrap();

    // Step through at budget=1 and record which step indices belong to each sub-stage.
    let uncancelled = CancelHandle::default();
    let mut probe = ItemReplayStepper::new();
    let mut stage_steps: BTreeMap<&'static str, Vec<usize>> = BTreeMap::new();
    let mut step_idx = 0usize;
    let probe_result = loop {
        let stage = probe.stage_name();
        stage_steps.entry(stage).or_default().push(step_idx);
        match probe.step(&history, 1, &uncancelled).unwrap() {
            StepStatus::More { units } => {
                assert!(
                    units <= 1,
                    "budget=1 step returned {units} units in {stage}"
                );
                step_idx += 1;
            }
            StepStatus::Done { value, units } => {
                assert!(
                    units <= 1,
                    "budget=1 final step returned {units} units in {stage}"
                );
                break value;
            }
        }
    };
    assert_eq!(probe_result, expected);

    // Every sub-stage in the design must be visited on this fixture.
    let required_stages = [
        "DecodeCommands",
        "PartitionLegacy",
        "ResolveUndoRestore",
        "ActiveDeletionsLegacy",
        "ActiveDeletionsGraph",
        "GoBackUndoRestore",
        "MirroredReorderCmds",
        "MinimalReorders",
        "TranslatedEdits",
        "ReplayV1",
        "TranslatePrepNonTranslated",
        "TranslatePrepCommands",
        "TranslatePrepDeletions",
        "TranslateReplayGoBack",
        "CollectV1Candidates",
        "CollectGraphCandidates",
        "BuildItems",
        "PartitionPlacements",
        "AdmitPlacements",
        "BuildPlacements",
        "SortChildren",
        "SortItemPlacements",
        "ReachabilityBfs",
        "UnfiledRoots",
        "ItemConflicts",
    ];
    for stage in required_stages {
        assert!(
            stage_steps.contains_key(stage),
            "expected sub-stage {stage} to be visited; visited: {:?}",
            stage_steps.keys().collect::<Vec<_>>()
        );
    }

    // Cancel at up to 3 points (first, middle, last) inside EVERY sub-stage,
    // verify stopping within 1 unit with StepStatus::More, and verify resuming
    // to completion produces the exact reference ItemGraph.
    for (&stage, indices) in &stage_steps {
        let sample_points: BTreeSet<usize> = [
            indices[0],
            indices[indices.len() / 2],
            indices[indices.len() - 1],
        ]
        .into_iter()
        .collect();

        for target_step in sample_points {
            let mut stepper = ItemReplayStepper::new();
            for _ in 0..target_step {
                match stepper.step(&history, 1, &uncancelled).unwrap() {
                    StepStatus::More { units } => assert!(units <= 1),
                    StepStatus::Done { .. } => panic!("finished before target step {target_step}"),
                }
            }
            assert_eq!(stepper.stage_name(), stage);

            let cancelled = CancelHandle::default();
            cancelled.cancel();
            match stepper.step(&history, 128, &cancelled).unwrap() {
                StepStatus::More { units } => {
                    assert!(
                        units <= 1,
                        "cancel in {stage} at step {target_step} did {units} units (> 1)"
                    );
                }
                StepStatus::Done { .. } => {
                    panic!("cancel in {stage} at step {target_step} did not stop early");
                }
            }

            // Resume with a fresh uncancelled handle and finish to the exact same graph.
            let resumed =
                run_to_completion(7, &uncancelled, |b, c| stepper.step(&history, b, c)).unwrap();
            assert_eq!(
                resumed, expected,
                "resumed graph after cancel in {stage} at step {target_step} differed"
            );
        }
    }

    // Larger budgets must take strictly fewer steps than budget=1.
    let (_, steps_1) = drive_with_budget_checks(&history, 1);
    let (_, steps_7) = drive_with_budget_checks(&history, 7);
    let (_, steps_unbounded) = drive_with_budget_checks(&history, UNBOUNDED);
    assert!(
        steps_1 > steps_7 && steps_7 > steps_unbounded && steps_unbounded == 1,
        "expected step counts to shrink with budget: steps_1={steps_1}, steps_7={steps_7}, steps_unbounded={steps_unbounded}"
    );
}

fn build_many_moves_one_placement_history(total_moves: usize) -> History {
    let create_op = OpId {
        clock: 1,
        device: DEV_A,
    };
    let item = NodeId::Note(create_op);
    let placement = PlacementId::Legacy(item);

    let mut legacy = BTreeMap::new();
    legacy.insert(
        create_op,
        Edit {
            id: create_op,
            dependencies: BTreeSet::new(),
            change: Change::CreateWithText {
                place: Place::default(),
                text: "One placement with many moves".into(),
                tag: None,
            },
        },
    );

    let devices = [DEV_A, DEV_B, DEV_C];
    let mut branch_tips = [OperationId::Legacy(create_op); 3];
    let mut commands = BTreeMap::new();

    for idx in 0..total_moves {
        let branch = idx % 3;
        let device = devices[branch];
        let mut deps = BTreeSet::new();
        // Periodically merge all branches so the history mixes long chains,
        // merges, and concurrent branches, while leaving concurrent final tips.
        if idx > 0 && idx % 30 == 0 && idx + 6 < total_moves {
            for tip in branch_tips {
                deps.insert(tip);
            }
        } else {
            deps.insert(branch_tips[branch]);
        }

        let cmd_id = GraphOpId {
            clock: 2 + idx as u64,
            device,
        };
        let move_cmd = PlacementCommand::Move {
            id: placement,
            position: Position {
                parent: Parent::Root,
                order: OrderKey(vec![idx as u64 + 1]),
                after: None,
            },
        };
        let subchange = Subchange::encode(Domain::Items, PAYLOAD_VERSION, &move_cmd).unwrap();
        let command = Command {
            version: ENVELOPE_VERSION,
            library: LIB,
            id: cmd_id,
            dependencies: deps,
            changes: vec![subchange],
            legacy: Vec::new(),
        };
        commands.insert(cmd_id, command);
        branch_tips[branch] = OperationId::Graph(cmd_id);
    }

    History::new(legacy, commands).unwrap()
}

#[test]
fn item_stepper_bounds_move_comparison_for_one_placement() {
    let history = build_many_moves_one_placement_history(240);
    let expected = replay_reference(&history).unwrap();
    let uncancelled = CancelHandle::default();

    for budget in [1usize, 2, 7] {
        let mut stepper = ItemReplayStepper::new();
        let mut partition_steps = 0usize;
        let actual = loop {
            let in_partition = stepper.stage_name() == "PartitionPlacements";
            match stepper.step(&history, budget, &uncancelled).unwrap() {
                StepStatus::More { units } => {
                    assert!(
                        units <= budget,
                        "step exceeded budget={budget}: units={units}"
                    );
                    if in_partition || stepper.stage_name() == "PartitionPlacements" {
                        partition_steps += 1;
                    }
                }
                StepStatus::Done { value, units } => {
                    assert!(
                        units <= budget,
                        "final step exceeded budget={budget}: units={units}"
                    );
                    if in_partition || stepper.stage_name() == "PartitionPlacements" {
                        partition_steps += 1;
                    }
                    break value;
                }
            }
        };
        assert!(
            partition_steps > 10,
            "single placement move comparison should span many steps at budget={budget}, got {partition_steps}"
        );
        assert_eq!(
            actual, expected,
            "final ItemGraph diverged from replay_reference at budget={budget}"
        );
    }
}

#[test]
fn item_stepper_cancels_inside_move_comparison_and_resumes() {
    let history = build_many_moves_one_placement_history(120);
    let expected = replay_reference(&history).unwrap();
    let uncancelled = CancelHandle::default();

    let mut stepper = ItemReplayStepper::new();
    while stepper.stage_name() != "PartitionPlacements" {
        match stepper.step(&history, 1, &uncancelled).unwrap() {
            StepStatus::More { units } => assert!(units <= 1),
            StepStatus::Done { .. } => panic!("finished before PartitionPlacements"),
        }
    }

    // Charge one unit inside the move comparison; must still be in PartitionPlacements.
    match stepper.step(&history, 1, &uncancelled).unwrap() {
        StepStatus::More { units } => assert_eq!(units, 1),
        StepStatus::Done { .. } => panic!("finished after 1 unit in PartitionPlacements"),
    }
    assert_eq!(
        stepper.stage_name(),
        "PartitionPlacements",
        "single placement move comparison should still be in progress after 1 unit"
    );

    // Cancel and verify the next call returns before charging another unit.
    let cancelled = CancelHandle::default();
    cancelled.cancel();
    match stepper.step(&history, 128, &cancelled).unwrap() {
        StepStatus::More { units } => {
            assert_eq!(
                units, 0,
                "cancelled step inside move comparison should return before next unit"
            );
        }
        StepStatus::Done { .. } => panic!("cancelled step returned Done"),
    }
    assert_eq!(stepper.stage_name(), "PartitionPlacements");

    // Resume to completion and verify equivalence.
    let resumed = run_to_completion(7, &uncancelled, |b, c| stepper.step(&history, b, c)).unwrap();
    assert_eq!(resumed, expected);
}

fn build_same_origin_moves_one_command_history(total_moves: usize) -> History {
    let create_op = OpId {
        clock: 1,
        device: DEV_A,
    };
    let item = NodeId::Note(create_op);
    let placement = PlacementId::Legacy(item);

    let mut legacy = BTreeMap::new();
    legacy.insert(
        create_op,
        Edit {
            id: create_op,
            dependencies: BTreeSet::new(),
            change: Change::CreateWithText {
                place: Place::default(),
                text: "One command with many moves".into(),
                tag: None,
            },
        },
    );

    let cmd_id = GraphOpId {
        clock: 2,
        device: DEV_A,
    };
    let mut changes = Vec::with_capacity(total_moves + 1);
    let place_cmd = PlacementCommand::Place(Placement {
        id: placement,
        child: item,
        position: Position {
            parent: Parent::Root,
            order: OrderKey(vec![1]),
            after: None,
        },
        lifecycle: Lifecycle::Live,
    });
    changes.push(Subchange::encode(Domain::Items, PAYLOAD_VERSION, &place_cmd).unwrap());
    for idx in 0..total_moves {
        let move_cmd = PlacementCommand::Move {
            id: placement,
            position: Position {
                parent: Parent::Root,
                order: OrderKey(vec![idx as u64 + 2]),
                after: None,
            },
        };
        changes.push(Subchange::encode(Domain::Items, PAYLOAD_VERSION, &move_cmd).unwrap());
    }

    let mut commands = BTreeMap::new();
    commands.insert(
        cmd_id,
        Command {
            version: ENVELOPE_VERSION,
            library: LIB,
            id: cmd_id,
            dependencies: BTreeSet::new(),
            changes,
            legacy: vec![LegacyMember {
                id: create_op,
                role: LegacyRole::Canonical,
            }],
        },
    );

    History::new(legacy, commands).unwrap()
}

fn build_concurrent_moves_and_removals_history(num_moves: usize, num_removals: usize) -> History {
    let create_op = OpId {
        clock: 1,
        device: DEV_A,
    };
    let item = NodeId::Note(create_op);
    let placement = PlacementId::Legacy(item);

    let mut legacy = BTreeMap::new();
    legacy.insert(
        create_op,
        Edit {
            id: create_op,
            dependencies: BTreeSet::new(),
            change: Change::CreateWithText {
                place: Place::default(),
                text: "Concurrent moves and removals".into(),
                tag: None,
            },
        },
    );

    let mut commands = BTreeMap::new();
    let create_dep: BTreeSet<OperationId> = [OperationId::Legacy(create_op)].into_iter().collect();

    for idx in 0..num_moves {
        let cmd_id = GraphOpId {
            clock: 2 + idx as u64,
            device: 1000 + idx as u64,
        };
        let move_cmd = PlacementCommand::Move {
            id: placement,
            position: Position {
                parent: Parent::Root,
                order: OrderKey(vec![idx as u64 + 1]),
                after: None,
            },
        };
        let subchange = Subchange::encode(Domain::Items, PAYLOAD_VERSION, &move_cmd).unwrap();
        commands.insert(
            cmd_id,
            Command {
                version: ENVELOPE_VERSION,
                library: LIB,
                id: cmd_id,
                dependencies: create_dep.clone(),
                changes: vec![subchange],
                legacy: Vec::new(),
            },
        );
    }

    for idx in 0..num_removals {
        let cmd_id = GraphOpId {
            clock: 2 + num_moves as u64 + idx as u64,
            device: 2000 + idx as u64,
        };
        let remove_cmd = PlacementCommand::Remove(placement);
        let subchange = Subchange::encode(Domain::Items, PAYLOAD_VERSION, &remove_cmd).unwrap();
        commands.insert(
            cmd_id,
            Command {
                version: ENVELOPE_VERSION,
                library: LIB,
                id: cmd_id,
                dependencies: create_dep.clone(),
                changes: vec![subchange],
                legacy: Vec::new(),
            },
        );
    }

    History::new(legacy, commands).unwrap()
}

fn build_concurrent_moves_and_deletions_history(num_moves: usize, num_deletions: usize) -> History {
    let create_op = OpId {
        clock: 1,
        device: DEV_A,
    };
    let item = NodeId::Note(create_op);
    let placement = PlacementId::Legacy(item);

    let mut legacy = BTreeMap::new();
    legacy.insert(
        create_op,
        Edit {
            id: create_op,
            dependencies: BTreeSet::new(),
            change: Change::CreateWithText {
                place: Place::default(),
                text: "Concurrent moves and deletions".into(),
                tag: None,
            },
        },
    );

    let mut commands = BTreeMap::new();
    let create_dep: BTreeSet<OperationId> = [OperationId::Legacy(create_op)].into_iter().collect();

    for idx in 0..num_moves {
        let cmd_id = GraphOpId {
            clock: 2 + idx as u64,
            device: 1000 + idx as u64,
        };
        let move_cmd = PlacementCommand::Move {
            id: placement,
            position: Position {
                parent: Parent::Root,
                order: OrderKey(vec![idx as u64 + 1]),
                after: None,
            },
        };
        let subchange = Subchange::encode(Domain::Items, PAYLOAD_VERSION, &move_cmd).unwrap();
        commands.insert(
            cmd_id,
            Command {
                version: ENVELOPE_VERSION,
                library: LIB,
                id: cmd_id,
                dependencies: create_dep.clone(),
                changes: vec![subchange],
                legacy: Vec::new(),
            },
        );
    }

    for idx in 0..num_deletions {
        let cmd_id = GraphOpId {
            clock: 2 + num_moves as u64 + idx as u64,
            device: 2000 + idx as u64,
        };
        let delete_cmd = PlacementCommand::DeleteItem(item);
        let subchange = Subchange::encode(Domain::Items, PAYLOAD_VERSION, &delete_cmd).unwrap();
        commands.insert(
            cmd_id,
            Command {
                version: ENVELOPE_VERSION,
                library: LIB,
                id: cmd_id,
                dependencies: create_dep.clone(),
                changes: vec![subchange],
                legacy: Vec::new(),
            },
        );
    }

    History::new(legacy, commands).unwrap()
}

#[test]
fn item_stepper_charges_same_origin_moves_in_one_command() {
    let total_moves = 240usize;
    let history = build_same_origin_moves_one_command_history(total_moves);
    let expected = replay_reference(&history).unwrap();
    let uncancelled = CancelHandle::default();

    for budget in [1usize, 2, 7] {
        let mut stepper = ItemReplayStepper::new();
        let mut partition_steps = 0usize;
        let actual = loop {
            let in_partition = stepper.stage_name() == "PartitionPlacements";
            match stepper.step(&history, budget, &uncancelled).unwrap() {
                StepStatus::More { units } => {
                    assert!(
                        units <= budget,
                        "step exceeded budget={budget}: units={units}"
                    );
                    if in_partition || stepper.stage_name() == "PartitionPlacements" {
                        partition_steps += 1;
                    }
                }
                StepStatus::Done { value, units } => {
                    assert!(
                        units <= budget,
                        "final step exceeded budget={budget}: units={units}"
                    );
                    if in_partition || stepper.stage_name() == "PartitionPlacements" {
                        partition_steps += 1;
                    }
                    break value;
                }
            }
        };
        let min_pairs = (total_moves + 1) * (total_moves + 1);
        assert!(
            partition_steps >= min_pairs.div_ceil(budget),
            "same-origin move search should span many steps at budget={budget}, got {partition_steps}"
        );
        assert_eq!(
            actual, expected,
            "final ItemGraph diverged from replay_reference at budget={budget}"
        );
    }

    // Cancel after one charged unit inside the same-origin search and resume.
    let mut stepper = ItemReplayStepper::new();
    while stepper.stage_name() != "PartitionPlacements" {
        match stepper.step(&history, 1, &uncancelled).unwrap() {
            StepStatus::More { units } => assert!(units <= 1),
            StepStatus::Done { .. } => panic!("finished before PartitionPlacements"),
        }
    }
    match stepper.step(&history, 1, &uncancelled).unwrap() {
        StepStatus::More { units } => assert_eq!(units, 1),
        StepStatus::Done { .. } => panic!("finished after 1 unit in PartitionPlacements"),
    }
    assert_eq!(
        stepper.stage_name(),
        "PartitionPlacements",
        "same-origin search should remain in PartitionPlacements after 1 unit"
    );

    let cancelled = CancelHandle::default();
    cancelled.cancel();
    match stepper.step(&history, 128, &cancelled).unwrap() {
        StepStatus::More { units } => {
            assert_eq!(
                units, 0,
                "cancelled step inside same-origin search should return before next unit"
            );
        }
        StepStatus::Done { .. } => panic!("cancelled step returned Done"),
    }
    assert_eq!(stepper.stage_name(), "PartitionPlacements");

    let resumed = run_to_completion(7, &uncancelled, |b, c| stepper.step(&history, b, c)).unwrap();
    assert_eq!(resumed, expected);
}

#[test]
fn item_stepper_bounds_removal_conflict_collection() {
    let num_moves = 150usize;
    let num_removals = 150usize;
    let history = build_concurrent_moves_and_removals_history(num_moves, num_removals);
    let expected = replay_reference(&history).unwrap();
    assert_eq!(expected.placement_conflicts.len(), num_moves * num_removals);
    let uncancelled = CancelHandle::default();

    for budget in [1usize, 2, 7] {
        let mut stepper = ItemReplayStepper::new();
        let mut partition_steps = 0usize;
        let mut partition_units = 0usize;
        let mut conflict_steps = 0usize;
        let actual = loop {
            let in_partition = stepper.stage_name() == "PartitionPlacements";
            let before_conflicts = stepper.placement_conflicts.len();
            match stepper.step(&history, budget, &uncancelled).unwrap() {
                StepStatus::More { units } => {
                    assert!(
                        units <= budget,
                        "step exceeded budget={budget}: units={units}"
                    );
                    if in_partition || stepper.stage_name() == "PartitionPlacements" {
                        partition_steps += 1;
                        partition_units += units;
                    }
                    if stepper.placement_conflicts.len() > before_conflicts {
                        conflict_steps += 1;
                    }
                }
                StepStatus::Done { value, units } => {
                    assert!(
                        units <= budget,
                        "final step exceeded budget={budget}: units={units}"
                    );
                    if in_partition || stepper.stage_name() == "PartitionPlacements" {
                        partition_steps += 1;
                        partition_units += units;
                    }
                    break value;
                }
            }
        };
        let min_conflict_steps = (num_moves * num_removals).div_ceil(budget);
        assert!(
            conflict_steps >= min_conflict_steps,
            "removal conflict collection should span many steps at budget={budget}: got {conflict_steps}, expected >= {min_conflict_steps}"
        );
        assert!(
            partition_units >= num_moves * num_moves + num_moves * num_removals,
            "PartitionPlacements should charge both search and removal conflicts: units={partition_units}, steps={partition_steps}"
        );
        assert_eq!(
            actual, expected,
            "final ItemGraph (including placement conflicts in order) diverged at budget={budget}"
        );
    }
}

#[test]
fn item_stepper_bounds_deletion_conflict_collection() {
    let num_moves = 150usize;
    let num_deletions = 150usize;
    let history = build_concurrent_moves_and_deletions_history(num_moves, num_deletions);
    let expected = replay_reference(&history).unwrap();
    assert_eq!(
        expected.placement_conflicts.len(),
        num_moves * num_deletions
    );
    let uncancelled = CancelHandle::default();

    for budget in [1usize, 2, 7] {
        let mut stepper = ItemReplayStepper::new();
        let mut partition_steps = 0usize;
        let mut partition_units = 0usize;
        let mut conflict_steps = 0usize;
        let actual = loop {
            let in_partition = stepper.stage_name() == "PartitionPlacements";
            let before_conflicts = stepper.placement_conflicts.len();
            match stepper.step(&history, budget, &uncancelled).unwrap() {
                StepStatus::More { units } => {
                    assert!(
                        units <= budget,
                        "step exceeded budget={budget}: units={units}"
                    );
                    if in_partition || stepper.stage_name() == "PartitionPlacements" {
                        partition_steps += 1;
                        partition_units += units;
                    }
                    if stepper.placement_conflicts.len() > before_conflicts {
                        conflict_steps += 1;
                    }
                }
                StepStatus::Done { value, units } => {
                    assert!(
                        units <= budget,
                        "final step exceeded budget={budget}: units={units}"
                    );
                    if in_partition || stepper.stage_name() == "PartitionPlacements" {
                        partition_steps += 1;
                        partition_units += units;
                    }
                    break value;
                }
            }
        };
        let min_conflict_steps = (num_moves * num_deletions).div_ceil(budget);
        assert!(
            conflict_steps >= min_conflict_steps,
            "deletion conflict collection should span many steps at budget={budget}: got {conflict_steps}, expected >= {min_conflict_steps}"
        );
        assert!(
            partition_units >= num_moves * num_moves + num_moves * num_deletions,
            "PartitionPlacements should charge both search and deletion conflicts: units={partition_units}, steps={partition_steps}"
        );
        assert_eq!(
            actual, expected,
            "final ItemGraph (including placement conflicts in order) diverged at budget={budget}"
        );
    }
}

#[test]
fn item_stepper_cancels_inside_conflict_collection_and_resumes() {
    let cases = [
        (
            "removals",
            build_concurrent_moves_and_removals_history(12, 12),
        ),
        (
            "deletions",
            build_concurrent_moves_and_deletions_history(12, 12),
        ),
    ];

    for (label, history) in cases {
        let expected = replay_reference(&history).unwrap();
        assert_eq!(expected.placement_conflicts.len(), 144);
        let uncancelled = CancelHandle::default();

        let mut stepper = ItemReplayStepper::new();
        while stepper.placement_conflicts.is_empty() {
            match stepper.step(&history, 1, &uncancelled).unwrap() {
                StepStatus::More { units } => assert!(units <= 1),
                StepStatus::Done { .. } => {
                    panic!("{label}: finished before collecting any conflict")
                }
            }
        }
        assert_eq!(
            stepper.placement_conflicts.len(),
            1,
            "{label}: should pause after 1 charged unit inside conflict collection"
        );
        assert_eq!(
            stepper.stage_name(),
            "PartitionPlacements",
            "{label}: should remain in PartitionPlacements after 1 conflict unit"
        );

        let cancelled = CancelHandle::default();
        cancelled.cancel();
        match stepper.step(&history, 128, &cancelled).unwrap() {
            StepStatus::More { units } => {
                assert_eq!(
                    units, 0,
                    "{label}: cancelled step inside conflict collection should return before next unit"
                );
            }
            StepStatus::Done { .. } => panic!("{label}: cancelled step returned Done"),
        }
        assert_eq!(stepper.placement_conflicts.len(), 1);
        assert_eq!(stepper.stage_name(), "PartitionPlacements");

        let resumed =
            run_to_completion(7, &uncancelled, |b, c| stepper.step(&history, b, c)).unwrap();
        assert_eq!(resumed, expected, "{label}: resumed graph diverged");
    }
}

#[test]
fn rc36_cr250_006_direct_move_keeps_removed_placement_hidden() {
    use crate::graph::items::PlacementReplay;
    let mut graph = ItemGraph::replay(&build_many_moves_one_placement_history(0)).unwrap();
    let placement = graph.children(Parent::Root)[0].clone();
    let op = |clock| {
        OperationId::Graph(GraphOpId {
            clock,
            device: DEV_A,
        })
    };
    graph
        .apply_placement(op(2), &PlacementCommand::Remove(placement.id))
        .unwrap();
    assert!(
        graph
            .apply_placement(
                op(3),
                &PlacementCommand::Move {
                    id: placement.id,
                    position: placement.position
                }
            )
            .is_err()
    );
    assert!(graph.children(Parent::Root).is_empty());
    assert!(graph.is_explicitly_removed(placement.id));
}

#[test]
fn rc36_cr250_007_restore_cannot_leave_orphaned_children() {
    use crate::graph::items::PlacementReplay;
    let mut edits = MemHistory::default();
    let root = NodeId::Note(edits.append_v1(
        DEV_A,
        Change::CreateWithText {
            place: Place::default(),
            text: "root".into(),
            tag: None,
        },
    ));
    let child = NodeId::Note(edits.append_v1(
        DEV_A,
        Change::CreateWithText {
            place: Place {
                parent: Some(root),
                after: None,
            },
            text: "child".into(),
            tag: None,
        },
    ));
    let mut graph = ItemGraph::replay(&edits.history()).unwrap();
    let deletion = OperationId::Graph(GraphOpId {
        clock: 3,
        device: DEV_A,
    });
    graph
        .apply_placement(deletion, &PlacementCommand::DeleteItem(root))
        .unwrap();
    let deleted = graph.clone();
    if graph
        .apply_placement(
            OperationId::Graph(GraphOpId {
                clock: 4,
                device: DEV_A,
            }),
            &PlacementCommand::RestoreItem { id: root, deletion },
        )
        .is_err()
    {
        assert_eq!(graph, deleted);
    } else {
        assert_eq!(graph.children(Parent::Root)[0].child, root);
        assert_eq!(graph.children(Parent::Item(root))[0].child, child);
    }
}

#[test]
fn restoring_a_note_whose_parent_never_arrived_does_not_hide_it() {
    use crate::graph::items::PlacementReplay;
    let missing = NodeId::Note(OpId {
        clock: 99,
        device: DEV_A,
    });
    let mut edits = MemHistory::default();
    let note = NodeId::Note(edits.append_v1(
        DEV_A,
        Change::CreateWithText {
            place: Place::default(),
            text: "note".into(),
            tag: None,
        },
    ));
    let mut graph = ItemGraph::replay(&edits.history()).unwrap();
    let first = graph.children(Parent::Root)[0].clone();
    let op = |clock| {
        OperationId::Graph(GraphOpId {
            clock,
            device: DEV_A,
        })
    };
    // Its only place left is under an item that isn't here.
    let mut lost = first.clone();
    lost.id = PlacementId::Created(Creation {
        operation: GraphOpId {
            clock: 3,
            device: DEV_A,
        },
        slot: 0,
    });
    lost.position.parent = Parent::Item(missing);
    for (clock, command) in [
        (3, PlacementCommand::Place(lost)),
        (4, PlacementCommand::Remove(first.id)),
        (5, PlacementCommand::DeleteItem(note)),
        (
            6,
            PlacementCommand::RestoreItem {
                id: note,
                deletion: op(5),
            },
        ),
    ] {
        graph.apply_placement(op(clock), &command).unwrap();
    }
    assert!(graph.children(Parent::Item(missing)).is_empty());
    assert_eq!(graph.unfiled_roots(), [note]);
}

#[test]
fn rc36_cr250_008_multi_change_requires_replay_without_mutation() {
    let mut mem = MemHistory::default();
    let mut note = |text: &str| {
        NodeId::Note(mem.append_v1(
            DEV_A,
            Change::CreateWithText {
                place: Place::default(),
                text: text.into(),
                tag: None,
            },
        ))
    };
    let (a, b) = (note("A"), note("B"));
    let previous = mem.history();
    let mut graph = ItemGraph::replay(&previous).unwrap();
    let before = graph.clone();
    let id = GraphOpId {
        clock: 3,
        device: DEV_A,
    };
    let place = |slot, child, parent| {
        PlacementCommand::Place(Placement {
            id: PlacementId::Created(Creation {
                operation: id,
                slot,
            }),
            child,
            lifecycle: Lifecycle::Live,
            position: Position {
                parent: Parent::Item(parent),
                order: OrderKey::initial(),
                after: None,
            },
        })
    };
    mem.append_raw_cmd(
        id,
        previous.tips().clone(),
        vec![place(0, a, b), place(1, b, a)],
        vec![],
    );
    assert!(!graph.advance(&mem.history(), id).unwrap());
    assert_eq!(graph, before);
}

#[test]
fn rc36_cr255_008_long_comparison_yields_with_its_pair_unfinished() {
    let history = build_many_moves_one_placement_history(240);
    let child = NodeId::Note(OpId {
        clock: 1,
        device: DEV_A,
    });
    let id = PlacementId::Legacy(child);
    let position = Position {
        parent: Parent::Root,
        order: OrderKey::initial(),
        after: None,
    };
    let mut stepper = ItemReplayStepper::new();
    stepper.placement_children.insert(id, child);
    stepper.position_candidates.insert(
        id,
        vec![
            (
                OperationId::Graph(*history.commands.keys().next().unwrap()),
                position.clone(),
            ),
            (
                OperationId::Graph(*history.commands.keys().next_back().unwrap()),
                position,
            ),
        ],
    );
    let mut units = 0;
    stepper.step_partition_placements(&history, None, 6, &CancelHandle::default(), &mut units);
    assert_eq!(units, 6);
    let search = stepper
        .maximal_search
        .as_ref()
        .expect("must pause during dependency walk");
    assert_eq!((search.i, search.j), (0, 1));
    let mut resumed = 0;
    stepper.step_partition_placements(&history, None, 1000, &CancelHandle::default(), &mut resumed);
    assert!(stepper.maximal_search.is_none());
}
