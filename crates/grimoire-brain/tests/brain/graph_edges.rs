#![cfg(test)]

use std::collections::BTreeSet;

use grimoire_brain::graph::edges::{
    Direction, EDGE_PAYLOAD_VERSION, EdgeCommand, EdgeError, EdgeGraph, EdgeId, EdgeKind,
    EdgeReplay, EdgeState, EndpointDirectory, EndpointInfo, EndpointState, PromotedEdgeId,
    RecoveryPath, UnavailableEndpoint,
};
use grimoire_brain::graph::items::ItemStatus;
use grimoire_brain::graph::publication::{
    Command, Domain, ENVELOPE_VERSION, GraphError, History, LegacyMember, LegacyRole, Subchange,
};
use grimoire_brain::graph::{Creation, GraphOpId, LibraryId, Lifecycle, OperationId};
use grimoire_brain::model::{Change, Edit, Model, NodeId, OpId, Place};
use grimoire_brain::review::cards_for_text;

use crate::common::{Store, note_by, op_by};

const DEV_A: u64 = 17;

const DEV_B: u64 = 29;

const DEV_C: u64 = 41;

const DEV_D: u64 = 53;

const LIBRARY: LibraryId = LibraryId(9303);

fn gop(device: u64, clock: u64) -> GraphOpId {
    GraphOpId { clock, device }
}

fn creation(operation: GraphOpId, slot: u32) -> Creation {
    Creation { operation, slot }
}

fn linear_edit(device: u64, clock: u64, prev: Option<OpId>, change: Change) -> Edit {
    Edit {
        id: op_by(device, clock),
        dependencies: prev.into_iter().collect(),
        change,
    }
}

fn create_note(device: u64, clock: u64, prev: Option<OpId>, text: &str) -> Edit {
    linear_edit(
        device,
        clock,
        prev,
        Change::CreateWithText {
            place: Place::default(),
            text: text.into(),
            tag: None,
        },
    )
}

fn make_graph_command(
    history: &History,
    device: u64,
    legacy: Vec<LegacyMember>,
    edge_commands: Vec<EdgeCommand>,
) -> Command {
    let (mut id, dependencies) = history.next_graph(device).unwrap();
    if let Some(last) = legacy.last() {
        id.clock = id.clock.max(last.id.clock + 1);
    }
    Command {
        version: ENVELOPE_VERSION,
        library: LIBRARY,
        id,
        dependencies,
        changes: edge_commands
            .iter()
            .map(|cmd| cmd.to_subchange().unwrap())
            .collect(),
        legacy,
    }
}

fn operation_by(device: u64, clock: u64) -> OperationId {
    OperationId::Graph(gop(device, clock))
}

#[test]
fn parallel_edges_survive_rename_move_delete_and_restore() {
    let folder = tempfile::tempdir().unwrap();
    let mut disk = Store::open(folder.path(), DEV_A).unwrap();

    // Create three items: Source (1), Target (2), Container (3).
    disk.append(create_note(DEV_A, 1, None, "Interview transcript"))
        .unwrap();
    disk.append(create_note(
        DEV_A,
        2,
        Some(op_by(DEV_A, 1)),
        "Estuary claim",
    ))
    .unwrap();
    disk.append(create_note(
        DEV_A,
        3,
        Some(op_by(DEV_A, 2)),
        "Archive folder",
    ))
    .unwrap();
    let source = note_by(DEV_A, 1);
    let target = note_by(DEV_A, 2);
    let container = note_by(DEV_A, 3);

    // 1. Legacy plain link source -> target.
    disk.append(linear_edit(
        DEV_A,
        4,
        Some(op_by(DEV_A, 3)),
        Change::SetLink {
            node: source,
            target,
            present: true,
        },
    ))
    .unwrap();
    let plain_id = EdgeId::Legacy {
        from: source,
        to: target,
    };

    // 2. Define a named kind "supports" and create two parallel named edges of
    //    the SAME kind between source -> target, plus a cyclic reverse edge target -> source.
    let history = disk.graph_history().unwrap();
    let (kind_op, _) = history.next_graph(DEV_A).unwrap();
    let supports_id = creation(kind_op, 0);
    let e1_id = EdgeId::Created(creation(kind_op, 1));
    let e2_id = EdgeId::Created(creation(kind_op, 2));
    let reverse_id = EdgeId::Created(creation(kind_op, 3));
    let cmd = make_graph_command(
        &history,
        DEV_A,
        Vec::new(),
        vec![
            EdgeCommand::CreateKind {
                id: supports_id,
                label: "supports".into(),
            },
            EdgeCommand::CreateEdge {
                id: e1_id,
                from: source,
                to: target,
                kind: EdgeKind::Named(supports_id),
                details: Some("Primary tide measurement".into()),
            },
            EdgeCommand::CreateEdge {
                id: e2_id,
                from: source,
                to: target,
                kind: EdgeKind::Named(supports_id),
                details: Some("Second witness confirmation".into()),
            },
            EdgeCommand::CreateEdge {
                id: reverse_id,
                from: target,
                to: source,
                kind: EdgeKind::Named(supports_id),
                details: Some("Cyclic reference back to source".into()),
            },
        ],
    );
    disk.append_graph(&cmd, &[]).unwrap();

    // 3. Rename both items (v1 EditText) and rename the named kind label.
    let history = disk.graph_history().unwrap();
    let (next_v1, deps) = history.next_legacy(DEV_A).unwrap();
    disk.append(Edit {
        id: next_v1,
        dependencies: deps,
        change: Change::EditText {
            token: op_by(DEV_A, 1),
            text: "Renamed interview".into(),
        },
    })
    .unwrap();
    let history = disk.graph_history().unwrap();
    let (next_v1, deps) = history.next_legacy(DEV_A).unwrap();
    disk.append(Edit {
        id: next_v1,
        dependencies: deps,
        change: Change::EditText {
            token: op_by(DEV_A, 2),
            text: "Renamed estuary claim".into(),
        },
    })
    .unwrap();
    let rename_kind_cmd = make_graph_command(
        &disk.graph_history().unwrap(),
        DEV_A,
        Vec::new(),
        vec![EdgeCommand::RenameKind {
            id: supports_id,
            label: "corroborates".into(),
            resolves: BTreeSet::new(),
        }],
    );
    disk.append_graph(&rename_kind_cmd, &[]).unwrap();

    // 4. Move both source and target under container.
    for item in [source, target] {
        let history = disk.graph_history().unwrap();
        let (next_v1, deps) = history.next_legacy(DEV_A).unwrap();
        disk.append(Edit {
            id: next_v1,
            dependencies: deps,
            change: Change::Move {
                node: item,
                place: Place {
                    parent: Some(container),
                    after: None,
                },
            },
        })
        .unwrap();
    }

    // Verify all parallel edges survived item rename, kind rename, and moves.
    let history = disk.graph_history().unwrap();
    let snapshot = history.v1_snapshot().unwrap();
    let directory = EndpointDirectory::from_legacy_snapshot(&snapshot);
    let state = EdgeState::replay_history(&history).unwrap();
    let outgoing = state.outgoing(source, &directory);
    assert_eq!(outgoing.len(), 3);
    assert_eq!(
        outgoing
            .iter()
            .map(|e| e.record.edge.id)
            .collect::<Vec<_>>(),
        vec![plain_id, e1_id, e2_id]
    );
    assert_eq!(outgoing[0].kind_label, None);
    assert_eq!(outgoing[1].kind_label.as_deref(), Some("corroborates"));
    assert_eq!(outgoing[2].kind_label.as_deref(), Some("corroborates"));
    assert_eq!(
        outgoing[1].from.last_known_title(),
        Some("Renamed interview")
    );
    assert_eq!(
        outgoing[1].to.last_known_title(),
        Some("Renamed estuary claim")
    );
    // Cycle: target also has outgoing edge to source, and source has backlink from target.
    assert_eq!(state.outgoing(target, &directory).len(), 1);
    assert_eq!(
        state.outgoing(target, &directory)[0].record.edge.id,
        reverse_id
    );
    assert_eq!(state.backlinks(source, &directory).len(), 1);
    assert_eq!(state.backlinks(target, &directory).len(), 3);
    assert_eq!(
        state.directed(target, Direction::Incoming, &directory),
        state.backlinks(target, &directory)
    );

    // 5. Independently delete e1; e2 and plain_id stay live.
    let del_e1 = make_graph_command(
        &disk.graph_history().unwrap(),
        DEV_A,
        Vec::new(),
        vec![EdgeCommand::DeleteEdge {
            id: e1_id,
            observed: BTreeSet::new(),
        }],
    );
    disk.append_graph(&del_e1, &[]).unwrap();
    let state = EdgeState::replay_history(&disk.graph_history().unwrap()).unwrap();
    assert_eq!(
        state.edge(e1_id).unwrap().edge.lifecycle,
        Lifecycle::Removed
    );
    assert_eq!(state.edge(e2_id).unwrap().edge.lifecycle, Lifecycle::Live);
    assert_eq!(
        state
            .outgoing(source, &directory)
            .iter()
            .map(|e| e.record.edge.id)
            .collect::<Vec<_>>(),
        vec![plain_id, e2_id]
    );

    // 6. Restore e1; all 3 parallel edges are live again with original details.
    let restore_e1 = make_graph_command(
        &disk.graph_history().unwrap(),
        DEV_A,
        Vec::new(),
        vec![EdgeCommand::RestoreEdge {
            id: e1_id,
            observed: BTreeSet::new(),
        }],
    );
    disk.append_graph(&restore_e1, &[]).unwrap();
    let state = EdgeState::replay_history(&disk.graph_history().unwrap()).unwrap();
    assert_eq!(state.edge(e1_id).unwrap().edge.lifecycle, Lifecycle::Live);
    assert_eq!(
        state.edge(e1_id).unwrap().edge.details.as_deref(),
        Some("Primary tide measurement")
    );
    assert_eq!(state.outgoing(source, &directory).len(), 3);

    // 7. Delete target item and verify edges retain target's ID and offer recovery,
    //    then restore target item and verify edges resolve cleanly again.
    let history = disk.graph_history().unwrap();
    let (del_item_op, deps) = history.next_legacy(DEV_A).unwrap();
    disk.append(Edit {
        id: del_item_op,
        dependencies: deps,
        change: Change::Delete {
            members: [target].into(),
        },
    })
    .unwrap();
    let history = disk.graph_history().unwrap();
    let deleted_dir = EndpointDirectory::from_legacy_snapshot(&history.v1_snapshot().unwrap());
    let state = EdgeState::replay_history(&history).unwrap();
    let outgoing = state.outgoing(source, &deleted_dir);
    assert_eq!(outgoing.len(), 3);
    for edge in &outgoing {
        assert_eq!(edge.record.edge.to, target);
        assert_eq!(edge.to.original, target);
        assert_eq!(edge.to.unavailable(), Some(UnavailableEndpoint::Deleted));
        assert_eq!(edge.to.last_known_title(), Some("Renamed estuary claim"));
        assert_eq!(
            edge.to.recovery_path(),
            Some(&RecoveryPath::RestoreItem { item: target })
        );
    }

    let (restore_item_op, deps) = history.next_legacy(DEV_A).unwrap();
    disk.append(Edit {
        id: restore_item_op,
        dependencies: deps,
        change: Change::Restore {
            deletion: del_item_op,
        },
    })
    .unwrap();
    let history = disk.graph_history().unwrap();
    let restored_dir = EndpointDirectory::from_legacy_snapshot(&history.v1_snapshot().unwrap());
    let state = EdgeState::replay_history(&history).unwrap();
    let outgoing = state.outgoing(source, &restored_dir);
    assert_eq!(outgoing.len(), 3);
    assert!(outgoing.iter().all(|e| e.to.is_available()));
}

#[test]
fn targeted_undo_affects_one_edge_id_and_preserves_concurrent_edits() {
    let a = note_by(DEV_A, 1);
    let b = note_by(DEV_A, 2);

    let mut graph = EdgeGraph::default();
    let op_kind = OperationId::Graph(gop(DEV_A, 1));
    let kind_id = creation(gop(DEV_A, 1), 0);
    graph
        .insert(
            op_kind,
            BTreeSet::new(),
            vec![EdgeCommand::CreateKind {
                id: kind_id,
                label: "cites".into(),
            }],
        )
        .unwrap();

    // Two parallel edges created in separate ops.
    let op_e1 = OperationId::Graph(gop(DEV_A, 2));
    let e1 = EdgeId::Created(creation(gop(DEV_A, 2), 0));
    graph
        .insert(
            op_e1,
            [op_kind].into(),
            vec![EdgeCommand::CreateEdge {
                id: e1,
                from: a,
                to: b,
                kind: EdgeKind::Named(kind_id),
                details: Some("First citation".into()),
            }],
        )
        .unwrap();

    let op_e2 = OperationId::Graph(gop(DEV_A, 3));
    let e2 = EdgeId::Created(creation(gop(DEV_A, 3), 0));
    graph
        .insert(
            op_e2,
            [op_e1].into(),
            vec![EdgeCommand::CreateEdge {
                id: e2,
                from: a,
                to: b,
                kind: EdgeKind::Named(kind_id),
                details: Some("Second citation".into()),
            }],
        )
        .unwrap();

    // Undo op_e1: ONLY e1 is removed, e2 stays live!
    let op_undo_e1 = OperationId::Graph(gop(DEV_A, 4));
    graph
        .insert(
            op_undo_e1,
            [op_e2].into(),
            vec![EdgeCommand::Undo {
                target: op_e1,
                edge: None,
            }],
        )
        .unwrap();

    let state = graph.replay().unwrap();
    assert_eq!(state.edge(e1).unwrap().edge.lifecycle, Lifecycle::Removed);
    assert_eq!(state.edge(e2).unwrap().edge.lifecycle, Lifecycle::Live);

    // Redo (Undo of op_undo_e1) restores e1!
    let op_redo_e1 = OperationId::Graph(gop(DEV_A, 5));
    graph
        .insert(
            op_redo_e1,
            [op_undo_e1].into(),
            vec![EdgeCommand::Undo {
                target: op_undo_e1,
                edge: None,
            }],
        )
        .unwrap();
    let state = graph.replay().unwrap();
    assert_eq!(state.edge(e1).unwrap().edge.lifecycle, Lifecycle::Live);
    assert_eq!(state.edge(e2).unwrap().edge.lifecycle, Lifecycle::Live);

    // Multi-edge command: create e3 and e4 together, then Undo ONLY e3 by EdgeId.
    let op_pair = OperationId::Graph(gop(DEV_A, 6));
    let e3 = EdgeId::Created(creation(gop(DEV_A, 6), 0));
    let e4 = EdgeId::Created(creation(gop(DEV_A, 6), 1));
    graph
        .insert(
            op_pair,
            [op_redo_e1].into(),
            vec![
                EdgeCommand::CreateEdge {
                    id: e3,
                    from: a,
                    to: b,
                    kind: EdgeKind::Plain,
                    details: None,
                },
                EdgeCommand::CreateEdge {
                    id: e4,
                    from: a,
                    to: b,
                    kind: EdgeKind::Plain,
                    details: None,
                },
            ],
        )
        .unwrap();
    let op_undo_e3_only = OperationId::Graph(gop(DEV_A, 7));
    graph
        .insert(
            op_undo_e3_only,
            [op_pair].into(),
            vec![EdgeCommand::Undo {
                target: op_pair,
                edge: Some(e3),
            }],
        )
        .unwrap();
    let state = graph.replay().unwrap();
    assert_eq!(state.edge(e3).unwrap().edge.lifecycle, Lifecycle::Removed);
    assert_eq!(state.edge(e4).unwrap().edge.lifecycle, Lifecycle::Live);

    // Concurrent edit vs Undo on e1 details:
    // Alice edits details to "Draft 2" (op_edit_a).
    // Bob sees op_edit_a and edits details to "Bob refinement" (op_edit_b).
    // Alice (without seeing Bob) undoes op_edit_a -> both "First citation" and "Bob refinement" remain!
    let op_edit_a = OperationId::Graph(gop(DEV_A, 8));
    graph
        .insert(
            op_edit_a,
            [op_undo_e3_only].into(),
            vec![EdgeCommand::SetDetails {
                id: e1,
                details: Some("Draft 2".into()),
                resolves: BTreeSet::new(),
            }],
        )
        .unwrap();
    let op_edit_b = OperationId::Graph(gop(DEV_B, 9));
    graph
        .insert(
            op_edit_b,
            [op_edit_a].into(),
            vec![EdgeCommand::SetDetails {
                id: e1,
                details: Some("Bob refinement".into()),
                resolves: BTreeSet::new(),
            }],
        )
        .unwrap();
    let op_undo_edit_a = OperationId::Graph(gop(DEV_A, 9));
    graph
        .insert(
            op_undo_edit_a,
            [op_edit_a].into(),
            vec![EdgeCommand::Undo {
                target: op_edit_a,
                edge: Some(e1),
            }],
        )
        .unwrap();

    let state = graph.replay().unwrap();
    let record = state.edge(e1).unwrap();
    assert!(record.has_details_conflict());
    let detail_values: Vec<Option<&str>> = record
        .alternatives
        .details
        .iter()
        .map(|v| v.value.as_deref())
        .collect();
    assert_eq!(
        detail_values,
        vec![Some("First citation"), Some("Bob refinement")]
    );
    // e2's details were untouched by all of this.
    assert_eq!(
        state.edge(e2).unwrap().edge.details.as_deref(),
        Some("Second citation")
    );

    // Newer observed edit prevents an exact undo from clobbering it.
    let op_edit_e2_1 = OperationId::Graph(gop(DEV_A, 10));
    graph
        .insert(
            op_edit_e2_1,
            [op_edit_b, op_undo_edit_a].into(),
            vec![EdgeCommand::SetDetails {
                id: e2,
                details: Some("v2".into()),
                resolves: BTreeSet::new(),
            }],
        )
        .unwrap();
    let op_edit_e2_2 = OperationId::Graph(gop(DEV_B, 11));
    graph
        .insert(
            op_edit_e2_2,
            [op_edit_e2_1].into(),
            vec![EdgeCommand::SetDetails {
                id: e2,
                details: Some("v3 newer".into()),
                resolves: BTreeSet::new(),
            }],
        )
        .unwrap();
    let op_late_undo = OperationId::Graph(gop(DEV_A, 12));
    graph
        .insert(
            op_late_undo,
            [op_edit_e2_2].into(),
            vec![EdgeCommand::Undo {
                target: op_edit_e2_1,
                edge: Some(e2),
            }],
        )
        .unwrap();
    let state = graph.replay().unwrap();
    assert_eq!(
        state.edge(e2).unwrap().edge.details.as_deref(),
        Some("v3 newer")
    );
}

#[test]
fn concurrent_details_and_properties_converge_and_preserve_unseen_alternatives() {
    let a = note_by(DEV_A, 1);
    let b = note_by(DEV_A, 2);
    let c = note_by(DEV_A, 3);

    let op1 = OperationId::Graph(gop(DEV_A, 1));
    let k1 = creation(gop(DEV_A, 1), 0);
    let k2 = creation(gop(DEV_A, 1), 1);
    let edge_id = EdgeId::Created(creation(gop(DEV_A, 1), 2));

    let op_a_details = OperationId::Graph(gop(DEV_A, 2));
    let op_b_details = OperationId::Graph(gop(DEV_B, 2));
    let op_c_resolve = OperationId::Graph(gop(DEV_C, 3));
    let op_d_unseen = OperationId::Graph(gop(DEV_D, 3));
    let op_a_rename_kind = OperationId::Graph(gop(DEV_A, 4));
    let op_b_rename_kind = OperationId::Graph(gop(DEV_B, 4));
    let op_a_retarget = OperationId::Graph(gop(DEV_A, 5));
    let op_b_rekind = OperationId::Graph(gop(DEV_B, 5));
    let op_a_delete = OperationId::Graph(gop(DEV_A, 6));
    let op_b_restore = OperationId::Graph(gop(DEV_B, 6));

    let ops = vec![
        (
            op1,
            BTreeSet::new(),
            vec![
                EdgeCommand::CreateKind {
                    id: k1,
                    label: "supports".into(),
                },
                EdgeCommand::CreateKind {
                    id: k2,
                    label: "contradicts".into(),
                },
                EdgeCommand::CreateEdge {
                    id: edge_id,
                    from: a,
                    to: b,
                    kind: EdgeKind::Named(k1),
                    details: Some("initial".into()),
                },
            ],
        ),
        (
            op_a_details,
            [op1].into(),
            vec![EdgeCommand::SetDetails {
                id: edge_id,
                details: Some("Device A note".into()),
                resolves: BTreeSet::new(),
            }],
        ),
        (
            op_b_details,
            [op1].into(),
            vec![EdgeCommand::SetDetails {
                id: edge_id,
                details: Some("Device B note".into()),
                resolves: BTreeSet::new(),
            }],
        ),
        // Device C saw A and B and resolves them explicitly; Device D concurrently
        // writes an unseen alternative.
        (
            op_c_resolve,
            [op_a_details, op_b_details].into(),
            vec![EdgeCommand::SetDetails {
                id: edge_id,
                details: Some("Merged A+B".into()),
                resolves: [op_a_details, op_b_details].into(),
            }],
        ),
        (
            op_d_unseen,
            [op1].into(),
            vec![EdgeCommand::SetDetails {
                id: edge_id,
                details: Some("Unseen D note".into()),
                resolves: BTreeSet::new(),
            }],
        ),
        (
            op_a_rename_kind,
            [op1].into(),
            vec![EdgeCommand::RenameKind {
                id: k1,
                label: "backs".into(),
                resolves: BTreeSet::new(),
            }],
        ),
        (
            op_b_rename_kind,
            [op1].into(),
            vec![EdgeCommand::RenameKind {
                id: k1,
                label: "confirms".into(),
                resolves: BTreeSet::new(),
            }],
        ),
        (
            op_a_retarget,
            [op1].into(),
            vec![EdgeCommand::SetTo {
                id: edge_id,
                to: c,
                resolves: BTreeSet::new(),
            }],
        ),
        (
            op_b_rekind,
            [op1].into(),
            vec![EdgeCommand::SetKind {
                id: edge_id,
                kind: EdgeKind::Named(k2),
                resolves: BTreeSet::new(),
            }],
        ),
        (
            op_a_delete,
            [op1].into(),
            vec![EdgeCommand::DeleteEdge {
                id: edge_id,
                observed: BTreeSet::new(),
            }],
        ),
        (
            op_b_restore,
            [op1].into(),
            vec![EdgeCommand::RestoreEdge {
                id: edge_id,
                observed: BTreeSet::new(),
            }],
        ),
    ];

    // Replay in forward order, reverse order, and interleaved order with duplicates.
    let mut forward = EdgeGraph::default();
    for (id, deps, cmds) in &ops {
        forward.insert(*id, deps.clone(), cmds.clone()).unwrap();
    }
    let mut reversed = EdgeGraph::default();
    for (id, deps, cmds) in ops.iter().rev() {
        reversed.insert(*id, deps.clone(), cmds.clone()).unwrap();
        // Duplicate delivery is idempotent.
        reversed.insert(*id, deps.clone(), cmds.clone()).unwrap();
    }

    let state_fwd = forward.replay().unwrap();
    let state_rev = reversed.replay().unwrap();
    assert_eq!(state_fwd, state_rev);

    let record = state_fwd.edge(edge_id).unwrap();
    // A and B were resolved by C, while unseen D stayed open alongside C!
    assert!(record.has_details_conflict());
    assert_eq!(
        record
            .alternatives
            .details
            .iter()
            .map(|v| (v.origin, v.value.as_deref()))
            .collect::<Vec<_>>(),
        vec![
            (op_c_resolve, Some("Merged A+B")),
            (op_d_unseen, Some("Unseen D note")),
        ]
    );
    // Deterministic provisional display winner (highest OperationId).
    assert_eq!(record.edge.details.as_deref(), Some("Unseen D note"));

    // Kind label conflict preserved.
    let kind = state_fwd.named_kind(k1).unwrap();
    assert!(kind.has_label_conflict());
    assert_eq!(
        kind.labels
            .iter()
            .map(|v| v.value.as_str())
            .collect::<Vec<_>>(),
        vec!["backs", "confirms"]
    );

    // Concurrent delete + restore exposes presence conflict while keeping edge live.
    assert!(record.has_presence_conflict());
    assert_eq!(record.edge.lifecycle, Lifecycle::Live);
    assert_eq!(record.edge.to, c);
    assert_eq!(record.edge.kind, EdgeKind::Named(k2));

    // Directed view marks provisional = true when alternatives exist.
    let mut dir = EndpointDirectory::default();
    for id in [a, b, c] {
        dir.insert_item(EndpointInfo {
            id,
            status: ItemStatus::Live,
            last_known_title: None,
        });
    }
    let outgoing = state_fwd.outgoing(a, &dir);
    assert_eq!(outgoing.len(), 1);
    assert!(outgoing[0].provisional);
    assert_eq!(state_fwd.conflicted_edges().len(), 1);
}

#[test]
fn unresolved_endpoints_keep_their_ids_across_missing_pending_and_deleted() {
    let source = note_by(DEV_A, 1);
    let missing = note_by(DEV_B, 99);
    let pending = note_by(DEV_C, 42);
    let deleted = note_by(DEV_A, 2);

    let mut graph = EdgeGraph::default();
    let op1 = OperationId::Graph(gop(DEV_A, 1));
    let e_missing = EdgeId::Created(creation(gop(DEV_A, 1), 0));
    let e_pending = EdgeId::Created(creation(gop(DEV_A, 1), 1));
    let e_deleted = EdgeId::Created(creation(gop(DEV_A, 1), 2));
    graph
        .insert(
            op1,
            BTreeSet::new(),
            vec![
                EdgeCommand::CreateEdge {
                    id: e_missing,
                    from: source,
                    to: missing,
                    kind: EdgeKind::Plain,
                    details: Some("Points to never-created item".into()),
                },
                EdgeCommand::CreateEdge {
                    id: e_pending,
                    from: source,
                    to: pending,
                    kind: EdgeKind::Plain,
                    details: Some("Points to pending item".into()),
                },
                EdgeCommand::CreateEdge {
                    id: e_deleted,
                    from: source,
                    to: deleted,
                    kind: EdgeKind::Plain,
                    details: Some("Points to deleted item".into()),
                },
            ],
        )
        .unwrap();

    let mut dir = EndpointDirectory::default();
    dir.insert_item(EndpointInfo {
        id: source,
        status: ItemStatus::Live,
        last_known_title: Some("Source note".into()),
    });
    dir.insert_item(EndpointInfo {
        id: pending,
        status: ItemStatus::Pending,
        last_known_title: None,
    });
    dir.insert_item(EndpointInfo {
        id: deleted,
        status: ItemStatus::Deleted,
        last_known_title: Some("Archived draft".into()),
    });

    let state = graph.replay().unwrap();
    let unresolved = state.unresolved_edges(&dir);
    assert_eq!(unresolved.len(), 3);

    let by_id = |id: EdgeId| {
        unresolved
            .iter()
            .find(|edge| edge.record.edge.id == id)
            .unwrap()
    };

    let view_missing = by_id(e_missing);
    assert_eq!(view_missing.record.edge.to, missing);
    assert_eq!(view_missing.to.original, missing);
    assert_eq!(view_missing.to.resolved, missing);
    assert_eq!(
        view_missing.to.original.external_id(),
        missing.external_id()
    );
    assert_eq!(
        view_missing.to.state,
        EndpointState::Unavailable {
            reason: UnavailableEndpoint::Missing,
            last_known_title: None,
            recovery: RecoveryPath::InspectMissing { item: missing },
        }
    );

    let view_pending = by_id(e_pending);
    assert_eq!(view_pending.record.edge.to, pending);
    assert_eq!(
        view_pending.to.state,
        EndpointState::Unavailable {
            reason: UnavailableEndpoint::Pending,
            last_known_title: None,
            recovery: RecoveryPath::AwaitDependencies { item: pending },
        }
    );

    let view_deleted = by_id(e_deleted);
    assert_eq!(view_deleted.record.edge.to, deleted);
    assert_eq!(
        view_deleted.to.state,
        EndpointState::Unavailable {
            reason: UnavailableEndpoint::Deleted,
            last_known_title: Some("Archived draft".into()),
            recovery: RecoveryPath::RestoreItem { item: deleted },
        }
    );
}

#[test]
fn original_endpoint_ids_stay_intact_and_aliases_resolve_separately() {
    let folder = tempfile::tempdir().unwrap();
    let mut disk = Store::open(folder.path(), DEV_A).unwrap();

    // Create source (1), left (2), right (3).
    disk.append(create_note(DEV_A, 1, None, "Source")).unwrap();
    disk.append(create_note(DEV_A, 2, Some(op_by(DEV_A, 1)), "Left"))
        .unwrap();
    disk.append(create_note(DEV_A, 3, Some(op_by(DEV_A, 2)), " right"))
        .unwrap();
    let source = note_by(DEV_A, 1);
    let left = note_by(DEV_A, 2);
    let right = note_by(DEV_A, 3);

    // Legacy plain link source -> right, and direct legacy link source -> left.
    disk.append(linear_edit(
        DEV_A,
        4,
        Some(op_by(DEV_A, 3)),
        Change::SetLink {
            node: source,
            target: right,
            present: true,
        },
    ))
    .unwrap();
    disk.append(linear_edit(
        DEV_A,
        5,
        Some(op_by(DEV_A, 4)),
        Change::SetLink {
            node: source,
            target: left,
            present: true,
        },
    ))
    .unwrap();

    // Named edge also pointing to original endpoint `right`.
    let history = disk.graph_history().unwrap();
    let (g_op, _) = history.next_graph(DEV_A).unwrap();
    let kind_id = creation(g_op, 0);
    let named_to_right = EdgeId::Created(creation(g_op, 1));
    let cmd = make_graph_command(
        &history,
        DEV_A,
        Vec::new(),
        vec![
            EdgeCommand::CreateKind {
                id: kind_id,
                label: "references".into(),
            },
            EdgeCommand::CreateEdge {
                id: named_to_right,
                from: source,
                to: right,
                kind: EdgeKind::Named(kind_id),
                details: Some("Linked before join".into()),
            },
        ],
    );
    disk.append_graph(&cmd, &[]).unwrap();

    // Join `right` into `left` (creating alias right -> left).
    let history = disk.graph_history().unwrap();
    let (join_op, deps) = history.next_legacy(DEV_A).unwrap();
    disk.append(Edit {
        id: join_op,
        dependencies: deps,
        change: Change::Join { left, right },
    })
    .unwrap();

    let history = disk.graph_history().unwrap();
    let snapshot = history.v1_snapshot().unwrap();
    let directory = EndpointDirectory::from_legacy_snapshot(&snapshot);
    let state = EdgeState::replay_history(&history).unwrap();

    let legacy_to_right = EdgeId::Legacy {
        from: source,
        to: right,
    };
    let legacy_to_left = EdgeId::Legacy {
        from: source,
        to: left,
    };

    // Stored edges MUST keep original endpoint ID `right`, never rewritten!
    assert_eq!(state.edge(legacy_to_right).unwrap().edge.to, right);
    assert_eq!(state.edge(named_to_right).unwrap().edge.to, right);
    assert_eq!(state.edge(legacy_to_left).unwrap().edge.to, left);

    // Directed reads resolve aliases separately so backlinks to `left` (or `right`)
    // surface all three edges!
    let backlinks_left = state.backlinks(left, &directory);
    let backlinks_right = state.backlinks(right, &directory);
    assert_eq!(backlinks_left, backlinks_right);
    assert_eq!(backlinks_left.len(), 3);

    let aliased_legacy = backlinks_left
        .iter()
        .find(|e| e.record.edge.id == legacy_to_right)
        .unwrap();
    assert_eq!(aliased_legacy.to.original, right);
    assert_eq!(aliased_legacy.to.resolved, left);
    assert!(aliased_legacy.to.is_aliased());
    assert!(aliased_legacy.to.is_available());
    assert_eq!(aliased_legacy.to.last_known_title(), Some("Left right"));

    let aliased_named = backlinks_left
        .iter()
        .find(|e| e.record.edge.id == named_to_right)
        .unwrap();
    assert_eq!(aliased_named.to.original, right);
    assert_eq!(aliased_named.to.resolved, left);
    assert!(aliased_named.to.is_aliased());
}

#[test]
fn legacy_replay_matches_lift_deduplicates_mirrors_and_surfaces_goback_overlaps() {
    let folder = tempfile::tempdir().unwrap();
    let mut disk = Store::open(folder.path(), DEV_A).unwrap();

    disk.append(create_note(DEV_A, 1, None, "Origin")).unwrap();
    let origin = note_by(DEV_A, 1);

    // NoteCards with added_links plus SetLink remove & re-add, plus an undone SetLink.
    let card_text = "Q? :: A";
    let cards = cards_for_text(card_text, &[], op_by(DEV_A, 2));
    disk.append(linear_edit(
        DEV_A,
        2,
        Some(op_by(DEV_A, 1)),
        Change::NoteCards {
            node: note_by(DEV_A, 2),
            content: Box::new(Change::CreateWithText {
                place: Place::default(),
                text: card_text.into(),
                tag: None,
            }),
            cards,
            added_links: [origin].into(),
        },
    ))
    .unwrap();
    let note2 = note_by(DEV_A, 2);

    disk.append(linear_edit(
        DEV_A,
        3,
        Some(op_by(DEV_A, 2)),
        Change::SetLink {
            node: origin,
            target: note2,
            present: true,
        },
    ))
    .unwrap();
    disk.append(linear_edit(
        DEV_A,
        4,
        Some(op_by(DEV_A, 3)),
        Change::SetLink {
            node: origin,
            target: note2,
            present: false,
        },
    ))
    .unwrap();
    disk.append(linear_edit(
        DEV_A,
        5,
        Some(op_by(DEV_A, 4)),
        Change::Undo {
            target: op_by(DEV_A, 4),
        },
    ))
    .unwrap();

    // On pure-v1 history, EdgeState::replay_history must match Snapshot::lift_legacy().edges exactly.
    let history = disk.graph_history().unwrap();
    let lift = history.v1_snapshot().unwrap().lift_legacy();
    let state = EdgeState::replay_history(&history).unwrap();
    assert_eq!(state.edges(), &lift.edges);

    // Publish a graph command that deletes the legacy plain edge AND mirrors it in v1.
    let (mirror_op, mirror_deps) = history.next_legacy(DEV_A).unwrap();
    let mirror_edit = Edit {
        id: mirror_op,
        dependencies: mirror_deps,
        change: Change::SetLink {
            node: origin,
            target: note2,
            present: false,
        },
    };
    let legacy_pair = EdgeId::Legacy {
        from: origin,
        to: note2,
    };
    let cmd = make_graph_command(
        &history,
        DEV_A,
        vec![LegacyMember {
            id: mirror_op,
            role: LegacyRole::Mirror,
        }],
        vec![EdgeCommand::DeleteEdge {
            id: legacy_pair,
            observed: BTreeSet::new(),
        }],
    );
    disk.append_graph(&cmd, std::slice::from_ref(&mirror_edit))
        .unwrap();

    // Mirror was NOT double-applied: only the graph op appears in presence!
    let state = EdgeState::replay_history(&disk.graph_history().unwrap()).unwrap();
    let record = state.edge(legacy_pair).unwrap();
    assert_eq!(record.edge.lifecycle, Lifecycle::Removed);
    assert_eq!(record.alternatives.presence.len(), 1);
    assert_eq!(
        record.alternatives.presence[0].origin,
        OperationId::Graph(cmd.id)
    );

    // Simulate an unmapped v1 Go-back write re-adding the link (only observes v1 deps).
    let history = disk.graph_history().unwrap();
    let (goback_op, goback_deps) = history.next_legacy(DEV_A).unwrap();
    disk.append(Edit {
        id: goback_op,
        dependencies: goback_deps,
        change: Change::SetLink {
            node: origin,
            target: note2,
            present: true,
        },
    })
    .unwrap();

    // Checkpoint and reopen to verify full persistence.
    disk.checkpoint().unwrap();
    drop(disk);
    let reopened = Store::open(folder.path(), DEV_B).unwrap();
    let state = EdgeState::replay_history(&reopened.graph_history().unwrap()).unwrap();
    let record = state.edge(legacy_pair).unwrap();
    // Because the Go-back v1 edit cannot observe the graph command, BOTH versions remain!
    assert!(record.has_presence_conflict());
    assert_eq!(record.alternatives.presence.len(), 2);
    assert_eq!(record.edge.lifecycle, Lifecycle::Live);
}

#[test]
fn edge_validation_promotion_reservation_and_payload_versioning() {
    let a = note_by(DEV_A, 1);
    let b = note_by(DEV_A, 2);

    // Promotion identity reservation is deterministic and distinct per EdgeId.
    let legacy_id = EdgeId::Legacy { from: a, to: b };
    let created_id = EdgeId::Created(creation(gop(DEV_A, 1), 0));
    assert_eq!(legacy_id.reserved_item_id(), PromotedEdgeId(legacy_id));
    assert_ne!(legacy_id.reserved_item_id(), created_id.reserved_item_id());

    // Payload round-trip and unsupported version check.
    let cmd = EdgeCommand::CreateEdge {
        id: created_id,
        from: a,
        to: b,
        kind: EdgeKind::Plain,
        details: Some("note".into()),
    };
    let subchange = cmd.to_subchange().unwrap();
    assert_eq!(subchange.version, EDGE_PAYLOAD_VERSION);
    assert_eq!(EdgeCommand::from_subchange(&subchange).unwrap(), cmd);

    let future = Subchange {
        domain: Domain::Edges,
        version: 99,
        payload: serde_json::json!({"future": true}),
    };
    assert!(matches!(
        EdgeCommand::from_subchange(&future),
        Err(GraphError::UnsupportedPayload(Domain::Edges, 99))
    ));

    // Direct EdgeReplay trait usage and validation errors.
    let mut state = EdgeState::default();
    let op1 = OperationId::Graph(gop(DEV_A, 1));
    assert!(matches!(
        state.apply_edge(
            op1,
            &EdgeCommand::CreateKind {
                id: creation(gop(DEV_A, 1), 0),
                label: "   ".into(),
            },
        ),
        Err(EdgeError::EmptyKindLabel)
    ));
    assert!(matches!(
        state.apply_edge(
            op1,
            &EdgeCommand::CreateEdge {
                id: EdgeId::Created(creation(gop(DEV_B, 1), 0)),
                from: a,
                to: b,
                kind: EdgeKind::Plain,
                details: None,
            },
        ),
        Err(EdgeError::InvalidCreationId(_, _))
    ));
    assert!(matches!(
        state.apply_edge(
            op1,
            &EdgeCommand::CreateEdge {
                id: legacy_id,
                from: b,
                to: a,
                kind: EdgeKind::Plain,
                details: None,
            },
        ),
        Err(EdgeError::InvalidLegacyEdge(_))
    ));

    // Create a valid legacy edge, then verify immutable endpoint/kind rejection while details work.
    state
        .apply_edge(
            op1,
            &EdgeCommand::CreateEdge {
                id: legacy_id,
                from: a,
                to: b,
                kind: EdgeKind::Plain,
                details: None,
            },
        )
        .unwrap();
    let op2 = OperationId::Graph(gop(DEV_A, 2));
    assert!(matches!(
        state.apply_edge(
            op2,
            &EdgeCommand::SetTo {
                id: legacy_id,
                to: a,
                resolves: BTreeSet::new(),
            },
        ),
        Err(EdgeError::ImmutableLegacyProperty(_))
    ));
    state
        .apply_edge(
            op2,
            &EdgeCommand::SetDetails {
                id: legacy_id,
                details: Some("Annotated plain link".into()),
                resolves: BTreeSet::new(),
            },
        )
        .unwrap();
    assert_eq!(
        state.edge(legacy_id).unwrap().edge.details.as_deref(),
        Some("Annotated plain link")
    );

    // Unobserved Undo is rejected.
    let mut isolated = EdgeGraph::default();
    isolated
        .insert(
            OperationId::Graph(gop(DEV_A, 2)),
            BTreeSet::new(),
            vec![EdgeCommand::Undo {
                target: OperationId::Graph(gop(DEV_A, 1)),
                edge: None,
            }],
        )
        .unwrap();
    assert!(matches!(
        isolated.replay(),
        Err(EdgeError::UnobservedUndo(_, _))
    ));
}

#[test]
fn delete_edge_concurrent_with_details_preserves_details_for_restore() {
    let a = note_by(DEV_A, 1);
    let b = note_by(DEV_A, 2);

    let mut graph = EdgeGraph::default();
    let op1 = OperationId::Graph(gop(DEV_A, 1));
    let e1 = EdgeId::Created(creation(gop(DEV_A, 1), 0));
    graph
        .insert(
            op1,
            BTreeSet::new(),
            vec![EdgeCommand::CreateEdge {
                id: e1,
                from: a,
                to: b,
                kind: EdgeKind::Plain,
                details: Some("initial".into()),
            }],
        )
        .unwrap();

    let op_del = OperationId::Graph(gop(DEV_A, 2));
    let op_det = OperationId::Graph(gop(DEV_B, 2));
    graph
        .insert(
            op_del,
            [op1].into(),
            vec![EdgeCommand::DeleteEdge {
                id: e1,
                observed: BTreeSet::new(),
            }],
        )
        .unwrap();
    graph
        .insert(
            op_det,
            [op1].into(),
            vec![EdgeCommand::SetDetails {
                id: e1,
                details: Some("kept through delete".into()),
                resolves: BTreeSet::new(),
            }],
        )
        .unwrap();

    let mut dir = EndpointDirectory::default();
    for id in [a, b] {
        dir.insert_item(EndpointInfo {
            id,
            status: ItemStatus::Live,
            last_known_title: None,
        });
    }

    let state = graph.replay().unwrap();
    let record = state.edge(e1).unwrap();
    assert_eq!(record.edge.lifecycle, Lifecycle::Removed);
    assert_eq!(record.edge.details.as_deref(), Some("kept through delete"));
    assert!(state.outgoing(a, &dir).is_empty());
    let with_removed = state.directed_including_removed(a, Direction::Outgoing, &dir);
    assert_eq!(with_removed.len(), 1);
    assert_eq!(
        with_removed[0].record.edge.details.as_deref(),
        Some("kept through delete")
    );

    // Restoring e1 brings back the preserved details edit.
    let op_restore = OperationId::Graph(gop(DEV_A, 3));
    graph
        .insert(
            op_restore,
            [op_del, op_det].into(),
            vec![EdgeCommand::RestoreEdge {
                id: e1,
                observed: BTreeSet::new(),
            }],
        )
        .unwrap();
    let restored = graph.replay().unwrap();
    assert_eq!(restored.edge(e1).unwrap().edge.lifecycle, Lifecycle::Live);
    assert_eq!(
        restored.edge(e1).unwrap().edge.details.as_deref(),
        Some("kept through delete")
    );
}

#[test]
fn retire_and_restore_named_kind_keeps_existing_edges_readable() {
    let a = note_by(DEV_A, 1);
    let b = note_by(DEV_A, 2);

    let mut graph = EdgeGraph::default();
    let op1 = OperationId::Graph(gop(DEV_A, 1));
    let kind_id = creation(gop(DEV_A, 1), 0);
    let e1 = EdgeId::Created(creation(gop(DEV_A, 1), 1));
    graph
        .insert(
            op1,
            BTreeSet::new(),
            vec![
                EdgeCommand::CreateKind {
                    id: kind_id,
                    label: "elaborates".into(),
                },
                EdgeCommand::CreateEdge {
                    id: e1,
                    from: a,
                    to: b,
                    kind: EdgeKind::Named(kind_id),
                    details: None,
                },
            ],
        )
        .unwrap();

    let op_retire = OperationId::Graph(gop(DEV_A, 2));
    graph
        .insert(
            op_retire,
            [op1].into(),
            vec![EdgeCommand::RetireKind {
                id: kind_id,
                observed: BTreeSet::new(),
            }],
        )
        .unwrap();

    let dir = EndpointDirectory::default();
    let state = graph.replay().unwrap();
    assert_eq!(
        state.named_kind(kind_id).unwrap().lifecycle,
        Lifecycle::Removed
    );
    assert_eq!(state.edge(e1).unwrap().edge.lifecycle, Lifecycle::Live);
    assert_eq!(
        state.kind_label(EdgeKind::Named(kind_id)),
        Some("elaborates")
    );
    assert_eq!(
        state.outgoing(a, &dir)[0].kind_label.as_deref(),
        Some("elaborates")
    );

    let op_restore = OperationId::Graph(gop(DEV_A, 3));
    graph
        .insert(
            op_restore,
            [op_retire].into(),
            vec![EdgeCommand::RestoreKind {
                id: kind_id,
                observed: BTreeSet::new(),
            }],
        )
        .unwrap();
    let restored = graph.replay().unwrap();
    assert_eq!(
        restored.named_kind(kind_id).unwrap().lifecycle,
        Lifecycle::Live
    );
}

#[test]
fn pending_legacy_endpoint_in_snapshot_reports_pending_status() {
    let local = note_by(DEV_A, 1);
    let pending_op = op_by(DEV_C, 2);
    let pending_node = NodeId::Note(pending_op);

    let mut model = Model::default();
    model
        .insert(create_note(DEV_A, 1, None, "Local note"))
        .unwrap();
    // Insert an edit whose causal dependency (DEV_B, 1) has not arrived yet.
    model
        .insert(Edit {
            id: pending_op,
            dependencies: [op_by(DEV_B, 1)].into(),
            change: Change::CreateWithText {
                place: Place::default(),
                text: "Not yet ready".into(),
                tag: None,
            },
        })
        .unwrap();
    let snapshot = model.snapshot();
    assert!(snapshot.pending().contains(&pending_op));

    let mut graph = EdgeGraph::default();
    let op1 = OperationId::Graph(gop(DEV_A, 1));
    let edge_id = EdgeId::Created(creation(gop(DEV_A, 1), 0));
    graph
        .insert(
            op1,
            BTreeSet::new(),
            vec![EdgeCommand::CreateEdge {
                id: edge_id,
                from: local,
                to: pending_node,
                kind: EdgeKind::Plain,
                details: None,
            }],
        )
        .unwrap();

    let directory = EndpointDirectory::from_legacy_snapshot(&snapshot);
    let state = graph.replay().unwrap();
    let outgoing = state.outgoing(local, &directory);
    assert_eq!(outgoing.len(), 1);
    assert_eq!(outgoing[0].record.edge.to, pending_node);
    assert_eq!(
        outgoing[0].to.unavailable(),
        Some(UnavailableEndpoint::Pending)
    );
    assert_eq!(
        outgoing[0].to.recovery_path(),
        Some(&RecoveryPath::AwaitDependencies { item: pending_node })
    );
}

/// 4906653549: one operation creates parallel edges A and B, an unfiltered
/// Undo removes both, and a Redo filtered to A must restore only A.
#[test]
fn a_redo_filtered_to_one_edge_restores_only_that_edge() {
    let mut graph = EdgeGraph::default();
    let create = operation_by(DEV_A, 1);
    let edge_a = EdgeId::Created(Creation {
        operation: gop(DEV_A, 1),
        slot: 0,
    });
    let edge_b = EdgeId::Created(Creation {
        operation: gop(DEV_A, 1),
        slot: 1,
    });
    let make = |id| EdgeCommand::CreateEdge {
        id,
        from: note_by(DEV_A, 1),
        to: note_by(DEV_A, 2),
        kind: EdgeKind::Plain,
        details: None,
    };
    graph
        .insert(create, BTreeSet::new(), vec![make(edge_a), make(edge_b)])
        .unwrap();
    let undo = operation_by(DEV_A, 2);
    graph
        .insert(
            undo,
            [create].into(),
            vec![EdgeCommand::Undo {
                target: create,
                edge: None,
            }],
        )
        .unwrap();
    let redo_a = operation_by(DEV_A, 3);
    graph
        .insert(
            redo_a,
            [undo].into(),
            vec![EdgeCommand::Undo {
                target: undo,
                edge: Some(edge_a),
            }],
        )
        .unwrap();

    let state = graph.replay().unwrap();
    assert_eq!(state.edge(edge_a).unwrap().edge.lifecycle, Lifecycle::Live);
    assert_eq!(
        state.edge(edge_b).unwrap().edge.lifecycle,
        Lifecycle::Removed,
        "the filtered redo restored the other edge too"
    );

    // An unfiltered Redo still restores the whole operation.
    let redo_all = operation_by(DEV_A, 4);
    graph
        .insert(
            redo_all,
            [redo_a].into(),
            vec![EdgeCommand::Undo {
                target: undo,
                edge: None,
            }],
        )
        .unwrap();
    let state = graph.replay().unwrap();
    assert_eq!(state.edge(edge_a).unwrap().edge.lifecycle, Lifecycle::Live);
    assert_eq!(state.edge(edge_b).unwrap().edge.lifecycle, Lifecycle::Live);
}

/// 4906653556: details have concurrent alternatives A and B; a resolution
/// that saw both replaces only A. Undoing it must bring back A and keep B.
#[test]
fn undoing_a_partial_resolution_keeps_the_untouched_alternative() {
    let mut graph = EdgeGraph::default();
    let create = operation_by(DEV_A, 1);
    let edge = EdgeId::Created(Creation {
        operation: gop(DEV_A, 1),
        slot: 0,
    });
    graph
        .insert(
            create,
            BTreeSet::new(),
            vec![EdgeCommand::CreateEdge {
                id: edge,
                from: note_by(DEV_A, 1),
                to: note_by(DEV_A, 2),
                kind: EdgeKind::Plain,
                details: None,
            }],
        )
        .unwrap();
    let set = |details: &str, resolves: BTreeSet<OperationId>| EdgeCommand::SetDetails {
        id: edge,
        details: Some(details.into()),
        resolves,
    };
    let set_a = operation_by(DEV_A, 2);
    let set_b = operation_by(DEV_B, 2);
    graph
        .insert(set_a, [create].into(), vec![set("A", BTreeSet::new())])
        .unwrap();
    graph
        .insert(set_b, [create].into(), vec![set("B", BTreeSet::new())])
        .unwrap();
    let resolve = operation_by(DEV_C, 3);
    graph
        .insert(
            resolve,
            [set_a, set_b].into(),
            vec![set("A revised", [set_a].into())],
        )
        .unwrap();
    let before_undo: Vec<Option<String>> = graph
        .replay()
        .unwrap()
        .edge(edge)
        .unwrap()
        .alternatives
        .details
        .iter()
        .map(|v| v.value.clone())
        .collect();
    assert_eq!(
        before_undo,
        vec![Some("B".to_string()), Some("A revised".to_string())]
    );

    let undo = operation_by(DEV_C, 4);
    graph
        .insert(
            undo,
            [resolve].into(),
            vec![EdgeCommand::Undo {
                target: resolve,
                edge: Some(edge),
            }],
        )
        .unwrap();
    let state = graph.replay().unwrap();
    let record = state.edge(edge).unwrap();
    let values: Vec<Option<&str>> = record
        .alternatives
        .details
        .iter()
        .map(|v| v.value.as_deref())
        .collect();
    assert_eq!(
        values,
        vec![Some("B"), Some("A")],
        "the conflict with B was hidden"
    );
    assert!(record.has_details_conflict());
}
