#![cfg(test)]
//! Round 113: CodeRabbit Major findings on edges (PR #250).

use std::collections::BTreeSet;

use grimoire_brain::graph::edges::{EdgeCommand, EdgeGraph, EdgeId, EdgeKind};
use grimoire_brain::graph::{Creation, GraphOpId, Lifecycle, OperationId};
use grimoire_brain::model::{NodeId, OpId};

const DEV_A: u64 = 17;
const DEV_B: u64 = 29;
const DEV_C: u64 = 41;

fn gop(device: u64, clock: u64) -> GraphOpId {
    GraphOpId { clock, device }
}

fn op(device: u64, clock: u64) -> OperationId {
    OperationId::Graph(gop(device, clock))
}

fn node(clock: u64) -> NodeId {
    NodeId::Note(OpId {
        clock,
        device: DEV_A,
    })
}

/// 4906653549: one operation creates parallel edges A and B, an unfiltered
/// Undo removes both, and a Redo filtered to A must restore only A.
#[test]
fn a_redo_filtered_to_one_edge_restores_only_that_edge() {
    let mut graph = EdgeGraph::default();
    let create = op(DEV_A, 1);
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
        from: node(1),
        to: node(2),
        kind: EdgeKind::Plain,
        details: None,
    };
    graph
        .insert(create, BTreeSet::new(), vec![make(edge_a), make(edge_b)])
        .unwrap();
    let undo = op(DEV_A, 2);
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
    let redo_a = op(DEV_A, 3);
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
    let redo_all = op(DEV_A, 4);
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
    let create = op(DEV_A, 1);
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
                from: node(1),
                to: node(2),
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
    let set_a = op(DEV_A, 2);
    let set_b = op(DEV_B, 2);
    graph
        .insert(set_a, [create].into(), vec![set("A", BTreeSet::new())])
        .unwrap();
    graph
        .insert(set_b, [create].into(), vec![set("B", BTreeSet::new())])
        .unwrap();
    let resolve = op(DEV_C, 3);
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

    let undo = op(DEV_C, 4);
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
