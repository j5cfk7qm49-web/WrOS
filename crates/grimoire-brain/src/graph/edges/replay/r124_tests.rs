use std::collections::{BTreeMap, BTreeSet};

use crate::graph::edges::{EdgeCommand, EdgeError, EdgeId, EdgeKind};
use crate::graph::publication::{
    Command, Domain, ENVELOPE_VERSION, History, LegacyMember, LegacyRole,
};
use crate::graph::query::CancelHandle;
use crate::graph::step::{StepStatus, UNBOUNDED, run_to_completion};
use crate::graph::{Creation, GraphOpId, LibraryId, OperationId};
use crate::model::{Change, Edit, NodeId, OpId, Place};

use super::*;

/// Verbatim pre-change reference copy of `EdgeState::replay_history` +
/// `replay_ready_operations`, kept test-only to prove stepper equivalence
/// against the old monolithic code (not against the wrapper).
fn replay_history_reference(history: &History) -> Result<EdgeState, EdgeError> {
    let mut pending = BTreeSet::new();
    pending.extend(
        history
            .legacy_pending
            .iter()
            .copied()
            .map(OperationId::Legacy),
    );
    pending.extend(
        history
            .graph_pending
            .iter()
            .copied()
            .map(OperationId::Graph),
    );

    let mut undone_legacy = BTreeSet::<OpId>::new();
    for (&id, edit) in history.legacy.iter().rev() {
        if history.legacy_pending.contains(&id) || undone_legacy.contains(&id) {
            continue;
        }
        if let Change::Undo { target } = edit.change {
            undone_legacy.insert(target);
        }
    }

    let mut causal = CausalGraph::default();
    let mut legacy_actions = BTreeMap::new();
    for (&id, edit) in &history.legacy {
        if history.legacy_pending.contains(&id) {
            continue;
        }
        let op_id = OperationId::Legacy(id);
        let deps = edit
            .dependencies
            .iter()
            .copied()
            .map(OperationId::Legacy)
            .collect();
        causal.insert(op_id, deps);

        if undone_legacy.contains(&id) {
            continue;
        }
        if let Some(&(_, role)) = history.members.get(&id)
            && matches!(role, LegacyRole::Mirror | LegacyRole::CompatibilityOnly)
        {
            continue;
        }
        match &edit.change {
            Change::SetLink {
                node,
                target,
                present,
            } => {
                legacy_actions.insert(
                    op_id,
                    LegacyEdgeAction::SetLink {
                        from: *node,
                        to: *target,
                        present: *present,
                    },
                );
            }
            Change::NoteCards {
                node, added_links, ..
            } if !added_links.is_empty() => {
                legacy_actions.insert(
                    op_id,
                    LegacyEdgeAction::AddLinks {
                        from: *node,
                        targets: added_links.clone(),
                    },
                );
            }
            _ => {}
        }
    }

    let mut graph_actions = BTreeMap::new();
    for (&id, command) in &history.commands {
        if history.graph_pending.contains(&id) {
            continue;
        }
        let op_id = OperationId::Graph(id);
        let mut deps = command.dependencies.clone();
        for member in &command.legacy {
            deps.insert(OperationId::Legacy(member.id));
        }
        causal.insert(op_id, deps);

        let mut edge_commands = Vec::new();
        for subchange in &command.changes {
            if subchange.domain == Domain::Edges {
                edge_commands.push(EdgeCommand::from_subchange(subchange)?);
            }
        }
        if !edge_commands.is_empty() {
            graph_actions.insert(op_id, edge_commands);
        }
    }

    replay_ready_operations_reference(causal, legacy_actions, graph_actions, pending)
}

fn replay_ready_operations_reference(
    causal: CausalGraph,
    legacy_actions: BTreeMap<OperationId, LegacyEdgeAction>,
    graph_actions: BTreeMap<OperationId, Vec<EdgeCommand>>,
    pending: BTreeSet<OperationId>,
) -> Result<EdgeState, EdgeError> {
    let undo_ops: BTreeSet<OperationId> = graph_actions
        .iter()
        .filter_map(|(&op, cmds)| {
            cmds.iter()
                .any(|cmd| matches!(cmd, EdgeCommand::Undo { .. }))
                .then_some(op)
        })
        .collect();
    let mut cancelled_undos = BTreeSet::new();
    for (&op, cmds) in graph_actions.iter().rev() {
        if cancelled_undos.contains(&op) {
            continue;
        }
        for cmd in cmds {
            if let EdgeCommand::Undo { target, edge: None } = cmd
                && undo_ops.contains(target)
                && causal.depends_on(op, *target)
            {
                cancelled_undos.insert(*target);
            }
        }
    }

    let mut all_ops = BTreeSet::new();
    all_ops.extend(legacy_actions.keys().copied());
    all_ops.extend(graph_actions.keys().copied());

    let tips = causal.tips();
    let mut state = EdgeState {
        causal,
        tips,
        pending,
        ..EdgeState::default()
    };

    for op in all_ops {
        if let Some(action) = legacy_actions.get(&op) {
            match action {
                LegacyEdgeAction::SetLink { from, to, present } => {
                    state.apply_legacy_link(op, *from, *to, *present);
                }
                LegacyEdgeAction::AddLinks { from, targets } => {
                    for &target in targets {
                        state.apply_legacy_link(op, *from, target, true);
                    }
                }
            }
        }
        if let Some(commands) = graph_actions.get(&op) {
            let is_cancelled_undo = cancelled_undos.contains(&op);
            for command in commands {
                let skip_undo = is_cancelled_undo && matches!(command, EdgeCommand::Undo { .. });
                state.apply_command_internal(op, command, skip_undo)?;
            }
        }
    }

    Ok(state)
}

fn op(clock: u64, device: u64) -> OpId {
    OpId { clock, device }
}

fn gop(clock: u64, device: u64) -> GraphOpId {
    GraphOpId { clock, device }
}

fn edit(id: OpId, deps: &[OpId], change: Change) -> Edit {
    Edit {
        id,
        dependencies: deps.iter().copied().collect(),
        change,
    }
}

fn edge_cmd(
    library: LibraryId,
    id: GraphOpId,
    deps: &[OperationId],
    cmds: &[EdgeCommand],
    legacy: Vec<LegacyMember>,
) -> Command {
    Command {
        version: ENVELOPE_VERSION,
        library,
        id,
        dependencies: deps.iter().copied().collect(),
        changes: cmds
            .iter()
            .map(|c| c.to_subchange().expect("encode edge command"))
            .collect(),
        legacy,
    }
}

/// Rich fixture covering every edge-replay path required by plan section 3:
/// - pending legacy edits and pending graph commands (missing deps + pending member)
/// - legacy SetLink, NoteCards added_links, v1 Undo, v1 Undo-of-Undo, Mirror skipped
/// - named kind create/rename/retire/restore + concurrent label conflict
/// - created edges + legacy edge with details + concurrent SetDetails/SetTo
/// - deleted target item with live edge pointing to it
/// - whole EdgeCommand::Undo, edge-filtered EdgeCommand::Undo, whole Redo
///   (cancelling an earlier Undo), and edge-filtered Redo (not cancelling whole Undo)
fn rich_edge_history() -> History {
    let lib = LibraryId(42);
    let n1 = NodeId::Note(op(1, 1));
    let n2 = NodeId::Note(op(2, 1));
    let n3 = NodeId::Note(op(3, 1));
    let n_del = NodeId::Note(op(4, 1));

    let e1 = edit(
        op(1, 1),
        &[],
        Change::Create {
            node: n1,
            place: Place {
                parent: None,
                after: None,
            },
        },
    );
    let e2 = edit(
        op(2, 1),
        &[op(1, 1)],
        Change::Create {
            node: n2,
            place: Place {
                parent: None,
                after: Some(n1),
            },
        },
    );
    let e3 = edit(
        op(3, 1),
        &[op(2, 1)],
        Change::Create {
            node: n3,
            place: Place {
                parent: None,
                after: Some(n2),
            },
        },
    );
    let e4 = edit(
        op(4, 1),
        &[op(3, 1)],
        Change::Create {
            node: n_del,
            place: Place {
                parent: None,
                after: Some(n3),
            },
        },
    );
    // Delete n_del so we have edges targeting a deleted item.
    let e5 = edit(
        op(5, 1),
        &[op(4, 1)],
        Change::Delete {
            members: BTreeSet::from([n_del]),
        },
    );
    // Legacy SetLink n1 -> n2, then undone by e7, then re-enabled by Undo-of-Undo e8.
    let e6 = edit(
        op(6, 1),
        &[op(5, 1)],
        Change::SetLink {
            node: n1,
            target: n2,
            present: true,
        },
    );
    let e7 = edit(op(7, 1), &[op(6, 1)], Change::Undo { target: op(6, 1) });
    let e8 = edit(op(8, 1), &[op(7, 1)], Change::Undo { target: op(7, 1) });
    // Legacy SetLink n2 -> n3, undone by e10 (remains undone).
    let e9 = edit(
        op(9, 1),
        &[op(8, 1)],
        Change::SetLink {
            node: n2,
            target: n3,
            present: true,
        },
    );
    let e10 = edit(op(10, 1), &[op(9, 1)], Change::Undo { target: op(9, 1) });
    // NoteCards with added_links (n3 -> n1, n3 -> n_del).
    let e11 = edit(
        op(11, 1),
        &[op(10, 1)],
        Change::NoteCards {
            node: n3,
            content: Box::new(Change::InsertText {
                node: n3,
                after: None,
                text: "body".into(),
            }),
            cards: Vec::new(),
            added_links: BTreeSet::from([n1, n_del]),
        },
    );
    // Mirror legacy SetLink paired with a graph command (must be skipped in favor of graph).
    let e12_mirror = edit(
        op(12, 1),
        &[op(11, 1)],
        Change::SetLink {
            node: n1,
            target: n3,
            present: true,
        },
    );
    // Pending legacy edits (missing dependency op(99, 9)).
    let e_pending_1 = edit(
        op(100, 1),
        &[op(99, 9)],
        Change::SetLink {
            node: n1,
            target: n_del,
            present: true,
        },
    );
    let e_pending_2 = edit(
        op(101, 1),
        &[op(100, 1)],
        Change::SetLink {
            node: n2,
            target: n_del,
            present: true,
        },
    );

    // Graph commands:
    let g1 = gop(13, 1);
    let kind_id = Creation {
        operation: g1,
        slot: 0,
    };
    let c1 = edge_cmd(
        lib,
        g1,
        &[OperationId::Legacy(op(11, 1))],
        &[
            EdgeCommand::CreateKind {
                id: kind_id,
                label: "supports".into(),
            },
            EdgeCommand::CreateEdge {
                id: EdgeId::Legacy { from: n1, to: n3 },
                from: n1,
                to: n3,
                kind: EdgeKind::Plain,
                details: Some("mirrored legacy link".into()),
            },
        ],
        vec![LegacyMember {
            id: op(12, 1),
            role: LegacyRole::Mirror,
        }],
    );

    // Concurrent renames on kind_id (conflict) and two created edges.
    let g2 = gop(14, 1);
    let edge_a = EdgeId::Created(Creation {
        operation: g2,
        slot: 0,
    });
    let edge_b = EdgeId::Created(Creation {
        operation: g2,
        slot: 1,
    });
    let c2 = edge_cmd(
        lib,
        g2,
        &[OperationId::Graph(g1)],
        &[
            EdgeCommand::RenameKind {
                id: kind_id,
                label: "backs".into(),
                resolves: BTreeSet::from([OperationId::Graph(g1)]),
            },
            EdgeCommand::CreateEdge {
                id: edge_a,
                from: n1,
                to: n_del,
                kind: EdgeKind::Named(kind_id),
                details: Some("first".into()),
            },
            EdgeCommand::CreateEdge {
                id: edge_b,
                from: n2,
                to: n3,
                kind: EdgeKind::Named(kind_id),
                details: Some("second".into()),
            },
        ],
        Vec::new(),
    );

    // Concurrent rename on device 2 creating a label alternative.
    let g3 = gop(14, 2);
    let c3 = edge_cmd(
        lib,
        g3,
        &[OperationId::Graph(g1)],
        &[EdgeCommand::RenameKind {
            id: kind_id,
            label: "cites".into(),
            resolves: BTreeSet::from([OperationId::Graph(g1)]),
        }],
        Vec::new(),
    );

    // Edit both edges in one op g4 so we can test whole Undo + edge-filtered Redo,
    // and whole Undo + whole Redo (cancelled undo).
    let g4 = gop(15, 1);
    let c4 = edge_cmd(
        lib,
        g4,
        &[OperationId::Graph(g2), OperationId::Graph(g3)],
        &[
            EdgeCommand::SetDetails {
                id: edge_a,
                details: Some("edited-a".into()),
                resolves: BTreeSet::new(),
            },
            EdgeCommand::SetDetails {
                id: edge_b,
                details: Some("edited-b".into()),
                resolves: BTreeSet::new(),
            },
        ],
        Vec::new(),
    );

    // Whole undo of g4.
    let g5 = gop(16, 1);
    let c5 = edge_cmd(
        lib,
        g5,
        &[OperationId::Graph(g4)],
        &[EdgeCommand::Undo {
            target: OperationId::Graph(g4),
            edge: None,
        }],
        Vec::new(),
    );

    // Edge-filtered Redo of g5 for edge_a only (must NOT cancel whole g5).
    let g6 = gop(17, 1);
    let c6 = edge_cmd(
        lib,
        g6,
        &[OperationId::Graph(g5)],
        &[EdgeCommand::Undo {
            target: OperationId::Graph(g5),
            edge: Some(edge_a),
        }],
        Vec::new(),
    );

    // Delete edge_b, then whole Undo of delete, then whole Redo (cancels the undo!).
    let g7 = gop(18, 1);
    let c7 = edge_cmd(
        lib,
        g7,
        &[OperationId::Graph(g6)],
        &[EdgeCommand::DeleteEdge {
            id: edge_b,
            observed: BTreeSet::new(),
        }],
        Vec::new(),
    );
    let g8 = gop(19, 1);
    let c8 = edge_cmd(
        lib,
        g8,
        &[OperationId::Graph(g7)],
        &[EdgeCommand::Undo {
            target: OperationId::Graph(g7),
            edge: None,
        }],
        Vec::new(),
    );
    let g9 = gop(20, 1);
    let c9 = edge_cmd(
        lib,
        g9,
        &[OperationId::Graph(g8)],
        &[EdgeCommand::Undo {
            target: OperationId::Graph(g8),
            edge: None,
        }],
        Vec::new(),
    );

    // Pending graph commands (missing graph dependency gop(99, 9)).
    let g_pending_1 = gop(102, 1);
    let c_pending_1 = edge_cmd(
        lib,
        g_pending_1,
        &[OperationId::Graph(gop(99, 9))],
        &[EdgeCommand::RestoreEdge {
            id: edge_b,
            observed: BTreeSet::new(),
        }],
        Vec::new(),
    );
    let g_pending_2 = gop(103, 1);
    let c_pending_2 = edge_cmd(
        lib,
        g_pending_2,
        &[OperationId::Graph(g_pending_1)],
        &[EdgeCommand::RetireKind {
            id: kind_id,
            observed: BTreeSet::new(),
        }],
        Vec::new(),
    );

    let legacy: BTreeMap<OpId, Edit> = [
        e1,
        e2,
        e3,
        e4,
        e5,
        e6,
        e7,
        e8,
        e9,
        e10,
        e11,
        e12_mirror,
        e_pending_1,
        e_pending_2,
    ]
    .into_iter()
    .map(|e| (e.id, e))
    .collect();
    let commands: BTreeMap<GraphOpId, Command> =
        [c1, c2, c3, c4, c5, c6, c7, c8, c9, c_pending_1, c_pending_2]
            .into_iter()
            .map(|c| (c.id, c))
            .collect();
    History::new(legacy, commands).expect("build rich edge history")
}

#[test]
fn edge_stepper_matches_replay_across_chunk_sizes() {
    let history = rich_edge_history();
    let expected = replay_history_reference(&history).expect("reference replay");

    for budget in [1, 2, 3, 7, 32, 128, UNBOUNDED] {
        let mut stepper = EdgeReplayStepper::new();
        let cancel = CancelHandle::default();
        let actual = run_to_completion(budget, &cancel, |b, c| stepper.step(Some(&history), b, c))
            .expect("stepper replay");
        assert_eq!(
            actual, expected,
            "EdgeReplayStepper diverged from reference at budget={budget}"
        );
    }

    assert_eq!(
        EdgeState::replay_history(&history).expect("wrapper replay"),
        expected
    );
}

#[test]
fn edge_stepper_respects_budget_and_cancels_inside_every_substage() {
    let history = rich_edge_history();
    let expected = replay_history_reference(&history).expect("reference replay");

    // Walk once at budget=1 to discover every sub-stage visited and its step count.
    let mut probe = EdgeReplayStepper::new();
    let no_cancel = CancelHandle::default();
    let mut stage_steps: Vec<(&'static str, usize)> = Vec::new();
    let mut total_steps = 0usize;
    loop {
        let stage = probe.stage_name();
        match probe
            .step(Some(&history), 1, &no_cancel)
            .expect("probe step")
        {
            StepStatus::More { units } => {
                assert!(units <= 1, "step exceeded budget=1 in stage {stage}");
                stage_steps.push((stage, total_steps));
                total_steps += 1;
            }
            StepStatus::Done { value, units } => {
                assert!(units <= 1, "final step exceeded budget=1 in stage {stage}");
                stage_steps.push((stage, total_steps));
                assert_eq!(value, expected);
                break;
            }
        }
    }

    let expected_stages = [
        "CopyLegacyPending",
        "CopyGraphPending",
        "ScanUndoneLegacy",
        "ScanLegacy",
        "ScanCommands",
        "ScanCancelledUndos",
        "ApplyOps",
    ];
    for stage_name in expected_stages {
        let indices: Vec<usize> = stage_steps
            .iter()
            .filter_map(|&(name, idx)| (name == stage_name).then_some(idx))
            .collect();
        assert!(
            indices.len() >= 2,
            "fixture must exercise at least 2 steps in {stage_name}, got {}",
            indices.len()
        );

        // Cancel at the start and midpoint of every sub-stage, verify stop within 1 unit
        // with More (never Done/Err), then resume cleanly to the exact expected state.
        let sample_points = [indices[0], indices[indices.len() / 2]];
        for cancel_at in sample_points {
            let mut stepper = EdgeReplayStepper::new();
            for _ in 0..cancel_at {
                match stepper
                    .step(Some(&history), 1, &no_cancel)
                    .expect("pre-cancel step")
                {
                    StepStatus::More { units } => assert!(units <= 1),
                    StepStatus::Done { .. } => panic!("finished before cancel point {cancel_at}"),
                }
            }
            assert_eq!(stepper.stage_name(), stage_name);

            let cancel = CancelHandle::default();
            cancel.cancel();
            match stepper
                .step(Some(&history), 7, &cancel)
                .expect("cancelled step must not return Err")
            {
                StepStatus::More { units } => {
                    assert!(units <= 1, "cancel in {stage_name} did {units} units (> 1)")
                }
                StepStatus::Done { .. } => {
                    panic!("cancelled step in {stage_name} returned Done")
                }
            }

            let resumed =
                run_to_completion(3, &no_cancel, |b, c| stepper.step(Some(&history), b, c))
                    .expect("resume after cancel");
            assert_eq!(
                resumed, expected,
                "resumed EdgeReplayStepper diverged after cancel in {stage_name} at step {cancel_at}"
            );
        }
    }
}

#[test]
fn undo_link_source_after_removal_replays() {
    let lib = LibraryId(77);
    let a = NodeId::Note(op(1, 1));
    let b = NodeId::Note(op(2, 1));
    let c = NodeId::Note(op(3, 1));

    let e_a = edit(
        op(1, 1),
        &[],
        Change::Create {
            node: a,
            place: Place {
                parent: None,
                after: None,
            },
        },
    );
    let e_b = edit(
        op(2, 1),
        &[op(1, 1)],
        Change::Create {
            node: b,
            place: Place {
                parent: None,
                after: Some(a),
            },
        },
    );
    let e_c = edit(
        op(3, 1),
        &[op(2, 1)],
        Change::Create {
            node: c,
            place: Place {
                parent: None,
                after: Some(b),
            },
        },
    );
    // Unrelated live edge: a -> c.
    let e_unrelated = edit(
        op(4, 1),
        &[op(3, 1)],
        Change::SetLink {
            node: a,
            target: c,
            present: true,
        },
    );
    // Save A with its first link to B via NoteCards.
    let e_note_cards = edit(
        op(5, 1),
        &[op(4, 1)],
        Change::NoteCards {
            node: a,
            content: Box::new(Change::InsertText {
                node: a,
                after: None,
                text: "links to b".into(),
            }),
            cards: Vec::new(),
            added_links: BTreeSet::from([b]),
        },
    );
    // Optional detail record on the legacy pair before removal.
    let g_details = gop(6, 1);
    let c_details = edge_cmd(
        lib,
        g_details,
        &[OperationId::Legacy(op(5, 1))],
        &[EdgeCommand::SetDetails {
            id: EdgeId::Legacy { from: a, to: b },
            details: Some("legacy note".into()),
            resolves: BTreeSet::new(),
        }],
        Vec::new(),
    );
    // Remove that legacy pair via DeleteEdge.
    let g_delete = gop(7, 1);
    let c_delete = edge_cmd(
        lib,
        g_delete,
        &[OperationId::Graph(g_details)],
        &[EdgeCommand::DeleteEdge {
            id: EdgeId::Legacy { from: a, to: b },
            observed: BTreeSet::new(),
        }],
        Vec::new(),
    );
    // Mirrored v1 Undo of the original NoteCards edit.
    let e_undo = edit(op(8, 1), &[op(5, 1)], Change::Undo { target: op(5, 1) });
    let g_undo_items = gop(9, 1);
    let c_undo_items = Command {
        version: ENVELOPE_VERSION,
        library: lib,
        id: g_undo_items,
        dependencies: BTreeSet::from([OperationId::Graph(g_delete)]),
        changes: vec![crate::graph::publication::Subchange {
            domain: Domain::Items,
            version: 1,
            payload: serde_json::json!({}),
        }],
        legacy: vec![LegacyMember {
            id: op(8, 1),
            role: LegacyRole::Mirror,
        }],
    };

    let base_legacy: BTreeMap<OpId, Edit> = [
        e_a.clone(),
        e_b.clone(),
        e_c.clone(),
        e_unrelated.clone(),
        e_note_cards.clone(),
        e_undo.clone(),
    ]
    .into_iter()
    .map(|e| (e.id, e))
    .collect();
    let base_commands: BTreeMap<GraphOpId, Command> =
        [c_details.clone(), c_delete.clone(), c_undo_items.clone()]
            .into_iter()
            .map(|c| (c.id, c))
            .collect();
    let history = History::new(base_legacy.clone(), base_commands.clone()).expect("build history");

    // 1. Replay fresh at budgets 1 and unbounded: absent live pair, intact unrelated edge,
    //    and retained deleted detail record.
    for budget in [1, UNBOUNDED] {
        let mut stepper = EdgeReplayStepper::new();
        let cancel = CancelHandle::default();
        let state = run_to_completion(budget, &cancel, |b, c| stepper.step(Some(&history), b, c))
            .expect("replay after mirrored undo must succeed");
        let removed = state
            .edge(EdgeId::Legacy { from: a, to: b })
            .expect("removed legacy record present");
        assert!(!removed.is_live(), "undone legacy pair must not be live");
        assert_eq!(removed.edge.details.as_deref(), Some("legacy note"));
        let unrelated = state
            .edge(EdgeId::Legacy { from: a, to: c })
            .expect("unrelated live edge present");
        assert!(unrelated.is_live(), "unrelated live edge must stay intact");
    }

    // 2. Undoing just the removal must not resurrect the undone NoteCards source.
    let g_undo_del = gop(10, 1);
    let c_undo_del = edge_cmd(
        lib,
        g_undo_del,
        &[OperationId::Graph(g_undo_items)],
        &[EdgeCommand::Undo {
            target: OperationId::Graph(g_delete),
            edge: None,
        }],
        Vec::new(),
    );
    let mut cmds_undo_del = base_commands.clone();
    cmds_undo_del.insert(c_undo_del.id, c_undo_del);
    let hist_undo_del = History::new(base_legacy.clone(), cmds_undo_del).expect("undo del hist");
    let state_undo_del = EdgeState::replay_history(&hist_undo_del).expect("replay undo del");
    let after_undo_del = state_undo_del
        .edge(EdgeId::Legacy { from: a, to: b })
        .expect("record exists");
    assert!(
        !after_undo_del.is_live(),
        "undoing just the removal must not resurrect an undone legacy source"
    );

    // 3. Redoing the legacy edit restores normal semantics (removal still wins, undo of removal revives).
    let e_redo = edit(op(11, 1), &[op(8, 1)], Change::Undo { target: op(8, 1) });
    let mut legacy_redo = base_legacy.clone();
    legacy_redo.insert(e_redo.id, e_redo);
    let hist_redo = History::new(legacy_redo, base_commands.clone()).expect("redo hist");
    let state_redo = EdgeState::replay_history(&hist_redo).expect("replay redo");
    assert!(
        !state_redo
            .edge(EdgeId::Legacy { from: a, to: b })
            .unwrap()
            .is_live()
    );

    // 4. SetLink undone + concurrent surviving add keeps link live.
    let e_setlink = edit(
        op(5, 2),
        &[op(4, 1)],
        Change::SetLink {
            node: b,
            target: c,
            present: true,
        },
    );
    let e_setlink_undo = edit(op(6, 2), &[op(5, 2)], Change::Undo { target: op(5, 2) });
    let g_del_bc = gop(7, 2);
    let c_del_bc = edge_cmd(
        lib,
        g_del_bc,
        &[OperationId::Legacy(op(5, 2))],
        &[EdgeCommand::DeleteEdge {
            id: EdgeId::Legacy { from: b, to: c },
            observed: BTreeSet::new(),
        }],
        Vec::new(),
    );
    let e_surviving_bc = edit(
        op(8, 3),
        &[op(4, 1)],
        Change::SetLink {
            node: b,
            target: c,
            present: true,
        },
    );
    let mut leg_bc = base_legacy.clone();
    leg_bc.insert(e_setlink.id, e_setlink);
    leg_bc.insert(e_setlink_undo.id, e_setlink_undo);
    leg_bc.insert(e_surviving_bc.id, e_surviving_bc);
    let mut cmd_bc = base_commands.clone();
    cmd_bc.insert(c_del_bc.id, c_del_bc);
    let hist_bc = History::new(leg_bc.clone(), cmd_bc.clone()).expect("concurrent surviving hist");
    let state_bc = EdgeState::replay_history(&hist_bc).expect("replay concurrent surviving");
    assert!(
        state_bc
            .edge(EdgeId::Legacy { from: b, to: c })
            .unwrap()
            .is_live(),
        "concurrent surviving add must keep legacy link live"
    );

    // 4b. Undoing the delete while observing both delete and surviving add keeps add live.
    let g_undo_del_bc = gop(9, 2);
    let c_undo_del_bc = edge_cmd(
        lib,
        g_undo_del_bc,
        &[OperationId::Graph(g_del_bc), OperationId::Legacy(op(8, 3))],
        &[EdgeCommand::Undo {
            target: OperationId::Graph(g_del_bc),
            edge: Some(EdgeId::Legacy { from: b, to: c }),
        }],
        Vec::new(),
    );
    let mut cmd_bc_undo = cmd_bc.clone();
    cmd_bc_undo.insert(c_undo_del_bc.id, c_undo_del_bc);
    let hist_bc_undo =
        History::new(leg_bc.clone(), cmd_bc_undo).expect("undo delete observing add hist");
    let state_bc_undo =
        EdgeState::replay_history(&hist_bc_undo).expect("replay undo delete observing add");
    assert!(
        state_bc_undo
            .edge(EdgeId::Legacy { from: b, to: c })
            .unwrap()
            .is_live(),
        "undoing delete while observing concurrent surviving add must keep legacy link live"
    );

    // 5. Fabricated unknown ID still fails with UnknownEdge.
    let g_unknown = gop(12, 1);
    let c_unknown = edge_cmd(
        lib,
        g_unknown,
        &[OperationId::Legacy(op(4, 1))],
        &[EdgeCommand::DeleteEdge {
            id: EdgeId::Legacy { from: c, to: a },
            observed: BTreeSet::new(),
        }],
        Vec::new(),
    );
    let mut cmd_unknown = base_commands;
    cmd_unknown.insert(c_unknown.id, c_unknown);
    let hist_unknown = History::new(base_legacy, cmd_unknown).expect("unknown hist");
    assert!(matches!(
        EdgeState::replay_history(&hist_unknown),
        Err(EdgeError::UnknownEdge(id)) if id == EdgeId::Legacy { from: c, to: a }
    ));
}

#[test]
fn rc36_cr255_001() {
    let history = rich_edge_history();
    let expected = replay_history_reference(&history).expect("reference replay");
    let no_cancel = CancelHandle::default();

    // Discover the first step index of every sub-stage.
    let mut probe = EdgeReplayStepper::new();
    let mut stage_first: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut step_idx = 0usize;
    loop {
        let stage = probe.stage_name();
        stage_first.entry(stage).or_insert(step_idx);
        match probe.step(Some(&history), 1, &no_cancel).expect("probe") {
            StepStatus::More { .. } => step_idx += 1,
            StepStatus::Done { .. } => break,
        }
    }

    for (stage_name, start_at) in stage_first {
        let mut stepper = EdgeReplayStepper::new();
        for _ in 0..start_at {
            match stepper
                .step(Some(&history), 1, &no_cancel)
                .expect("advance to stage")
            {
                StepStatus::More { .. } => {}
                StepStatus::Done { .. } => panic!("finished before {stage_name}"),
            }
        }
        assert_eq!(stepper.stage_name(), stage_name);

        // Start uncancelled with a multi-unit budget and cancel immediately after
        // the first charged work unit so the in-loop cancellation check must stop it.
        let cancel = CancelHandle::default();
        let status = stepper
            .step_with_unit_hook(Some(&history), 7, &cancel, |charged| {
                if charged == 1 {
                    cancel.cancel();
                }
            })
            .expect("mid-step cancel must not return Err");
        match status {
            StepStatus::More { units } => {
                assert_eq!(
                    units, 1,
                    "in-loop cancel in {stage_name} must stop after 1 charged unit, got {units}"
                );
            }
            StepStatus::Done { .. } => {
                panic!("in-loop cancel in {stage_name} returned Done instead of stopping");
            }
        }

        // Calling again while still cancelled makes zero further progress.
        let after = stepper
            .step(Some(&history), 7, &cancel)
            .expect("cancelled follow-up");
        assert!(matches!(after, StepStatus::More { units: 0 }));

        // Resuming cleanly produces the exact expected state.
        let resumed = run_to_completion(3, &no_cancel, |b, c| stepper.step(Some(&history), b, c))
            .expect("resume after mid-step cancel");
        assert_eq!(
            resumed, expected,
            "resumed state diverged after mid-step cancel in {stage_name}"
        );
    }
}

#[test]
fn cr265_4972635416_unit_hook_fires_on_skipped_first_record() {
    let n1 = NodeId::Note(op(1, 1));
    let n2 = NodeId::Note(op(2, 1));
    // op(1, 1) depends on missing op(99, 1) so History marks it legacy_pending
    // and ScanLegacy skips it via `continue` on the very first charged unit.
    let pending_edit = edit(
        op(1, 1),
        &[op(99, 1)],
        Change::SetLink {
            node: n1,
            target: n2,
            present: true,
        },
    );
    let live_edit = edit(
        op(2, 1),
        &[],
        Change::SetLink {
            node: n1,
            target: n2,
            present: true,
        },
    );
    let legacy = BTreeMap::from([(pending_edit.id, pending_edit), (live_edit.id, live_edit)]);
    let history = History::new(legacy, BTreeMap::new()).expect("history");
    assert!(history.legacy_pending.contains(&op(1, 1)));

    let mut stepper = EdgeReplayStepper::new();
    let no_cancel = CancelHandle::default();
    while stepper.stage_name() != "ScanLegacy" {
        let status = stepper
            .step(Some(&history), 1, &no_cancel)
            .expect("advance to ScanLegacy");
        assert!(matches!(status, StepStatus::More { .. }));
    }

    let cancel = CancelHandle::default();
    let status = stepper
        .step_with_unit_hook(Some(&history), 4, &cancel, |charged| {
            if charged == 1 {
                cancel.cancel();
            }
        })
        .expect("mid-step cancel must not return Err");
    assert!(
        matches!(status, StepStatus::More { units: 1 }),
        "expected hook to cancel at unit 1 on skipped pending record, got {status:?}"
    );
}

#[test]
fn cr265_4973522811_compute_tips_respects_budget_and_cancel() {
    let n1 = NodeId::Note(op(1, 1));
    let n2 = NodeId::Note(op(2, 1));
    let mut legacy = BTreeMap::new();
    let mut prev: Vec<OpId> = Vec::new();
    for clock in 1..=20u64 {
        let id = op(clock, 1);
        let e = edit(
            id,
            &prev,
            Change::SetLink {
                node: n1,
                target: n2,
                present: clock % 2 == 1,
            },
        );
        legacy.insert(id, e);
        prev = vec![id];
    }
    let history = History::new(legacy, BTreeMap::new()).expect("history");
    let no_cancel = CancelHandle::default();
    let mut stepper = EdgeReplayStepper::new();
    while stepper.stage_name() != "ComputeTips" {
        let status = stepper
            .step(Some(&history), 1, &no_cancel)
            .expect("advance to ComputeTips");
        assert!(matches!(status, StepStatus::More { .. }));
    }

    // Budget 1 must charge 1 unit and stay in ComputeTips on a 20-op graph.
    let one = stepper
        .step(Some(&history), 1, &no_cancel)
        .expect("step budget 1");
    assert!(matches!(one, StepStatus::More { units: 1 }));
    assert_eq!(stepper.stage_name(), "ComputeTips");

    // Cancelling after 1 charged unit inside a larger budget must stop at 1.
    let cancel = CancelHandle::default();
    let stopped = stepper
        .step_with_unit_hook(Some(&history), 10, &cancel, |charged| {
            if charged == 1 {
                cancel.cancel();
            }
        })
        .expect("mid-step cancel");
    assert!(matches!(stopped, StepStatus::More { units: 1 }));
    assert_eq!(stepper.stage_name(), "ComputeTips");

    // Resuming completes with the exact single tip op(20, 1).
    let state = run_to_completion(3, &no_cancel, |b, c| stepper.step(Some(&history), b, c))
        .expect("complete replay");
    assert_eq!(state.tips, BTreeSet::from([OperationId::Legacy(op(20, 1))]));
}

#[test]
fn cr265_4973522811_high_fan_in_resumes_between_dependencies() {
    let n1 = NodeId::Note(op(1, 1));
    let n2 = NodeId::Note(op(2, 1));
    let mut legacy = BTreeMap::new();
    let mut all_deps = Vec::new();
    for clock in 1..=200u64 {
        let id = op(clock, 1);
        legacy.insert(
            id,
            edit(
                id,
                &[],
                Change::SetLink {
                    node: n1,
                    target: n2,
                    present: true,
                },
            ),
        );
        all_deps.push(id);
    }
    let fan_in_id = op(201, 1);
    legacy.insert(
        fan_in_id,
        edit(
            fan_in_id,
            &all_deps,
            Change::SetLink {
                node: n1,
                target: n2,
                present: false,
            },
        ),
    );

    let history = History::new(legacy, BTreeMap::new()).expect("history");
    let expected = replay_history_reference(&history).expect("reference replay");
    let no_cancel = CancelHandle::default();
    let mut stepper = EdgeReplayStepper::new();
    while stepper.stage_name() != "ComputeTips" {
        let status = stepper
            .step(Some(&history), 1, &no_cancel)
            .expect("advance to ComputeTips");
        assert!(matches!(status, StepStatus::More { .. }));
    }

    // Advance into the fan-in operation's dependency set with budget 1.
    // 200 root ops + 1 step to enter op(201, 1) + 1 step on its first dep = 202 steps.
    let mut compute_steps = 0usize;
    for _ in 0..202 {
        let status = stepper
            .step(Some(&history), 1, &no_cancel)
            .expect("single-unit step");
        assert!(matches!(status, StepStatus::More { units: 1 }));
        assert_eq!(stepper.stage_name(), "ComputeTips");
        compute_steps += 1;
    }
    assert_eq!(compute_steps, 202);

    // Mid-step cancel inside the 200-dependency set stops at 1 charged unit.
    let cancel = CancelHandle::default();
    let stopped = stepper
        .step_with_unit_hook(Some(&history), 50, &cancel, |charged| {
            if charged == 1 {
                cancel.cancel();
            }
        })
        .expect("mid-step cancel");
    assert!(matches!(stopped, StepStatus::More { units: 1 }));
    assert_eq!(stepper.stage_name(), "ComputeTips");

    let state = run_to_completion(7, &no_cancel, |b, c| stepper.step(Some(&history), b, c))
        .expect("resume to completion");
    assert_eq!(state.tips, expected.tips);
    assert_eq!(state.tips, BTreeSet::from([OperationId::Legacy(fan_in_id)]));
}
