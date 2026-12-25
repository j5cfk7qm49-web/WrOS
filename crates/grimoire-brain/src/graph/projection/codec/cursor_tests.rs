//! CR250-022: a cursor from before a change to the published facts must not
//! be accepted, even when the change keeps the revision (`from == to`).

use std::collections::BTreeSet;

use crate::graph::edges::{Direction, Edge, EdgeAlternatives, EdgeId, EdgeKind, EdgeRecord};
use crate::graph::items::{Item, ItemStatus, OrderKey, Parent, Placement, PlacementId, Position};
use crate::graph::projection::{
    Delta, FactChange, GRAPH_PROJECTION_SCHEMA, ItemRead, Projection, ProjectionError,
    ReadRevision, ReferenceProjection, Revision,
};
use crate::graph::{Creation, GraphOpId, LibraryId, Lifecycle};
use crate::model::{NodeId, OpId};

fn rev() -> Revision {
    Revision {
        library: LibraryId(22),
        frontier: BTreeSet::new(),
        schema: GRAPH_PROJECTION_SCHEMA,
    }
}

fn note(clock: u64) -> NodeId {
    NodeId::Note(OpId { clock, device: 22 })
}

fn item(clock: u64) -> FactChange {
    FactChange::Item(
        note(clock),
        Some(ItemRead {
            status: ItemStatus::Live,
            item: Some(Item {
                id: note(clock),
                lifecycle: Lifecycle::Live,
                body: format!("Invented line {clock}"),
                tokens: Vec::new(),
            }),
        }),
    )
}

fn child(clock: u64, order: u64) -> FactChange {
    let id = PlacementId::Legacy(note(clock));
    FactChange::Placement(
        id,
        Some(Placement {
            id,
            child: note(clock),
            position: Position {
                parent: Parent::Root,
                after: None,
                order: OrderKey(vec![order]),
            },
            lifecycle: Lifecycle::Live,
        }),
    )
}

fn edge(slot: u32, to: u64) -> FactChange {
    let id = EdgeId::Created(Creation {
        operation: GraphOpId {
            clock: 50,
            device: 22,
        },
        slot,
    });
    FactChange::Edge(
        id,
        Some(EdgeRecord {
            edge: Edge {
                id,
                from: note(1),
                to: note(to),
                kind: EdgeKind::Plain,
                details: None,
                lifecycle: Lifecycle::Live,
            },
            alternatives: EdgeAlternatives::default(),
        }),
    )
}

fn same_revision(changes: Vec<FactChange>) -> Delta {
    Delta {
        from: rev(),
        to: rev(),
        changes,
    }
}

/// [A, C] as children and connections, then B is added before A with a
/// delta that keeps the revision. The old cursor must be refused.
fn old_cursors_are_refused<P: Projection>(projection: &mut P) {
    projection
        .apply_delta(&same_revision(vec![
            item(1),
            item(2),
            item(3),
            item(4),
            child(2, 10), // A
            child(4, 30), // C
            edge(10, 2),
            edge(30, 4),
        ]))
        .unwrap();
    let before = projection.open_read().unwrap();
    let children = before.children(Parent::Root, None, 1).unwrap();
    let child_cursor = children.next.unwrap();
    let edges = before
        .connections(note(1), Direction::Outgoing, None, 1)
        .unwrap();
    let edge_cursor = edges.next.unwrap();
    // The same read keeps accepting its own cursors.
    assert!(
        before
            .children(Parent::Root, Some(&child_cursor), 1)
            .is_ok()
    );
    drop(before);

    projection
        .apply_delta(&same_revision(vec![child(3, 5), edge(5, 3)])) // B
        .unwrap();
    let after = projection.open_read().unwrap();
    assert_eq!(after.stamp().revision, rev(), "the revision didn't change");
    assert_eq!(
        after.children(Parent::Root, Some(&child_cursor), 1).err(),
        Some(ProjectionError::StaleRevision)
    );
    assert_eq!(
        after
            .connections(note(1), Direction::Outgoing, Some(&edge_cursor), 1)
            .err(),
        Some(ProjectionError::StaleRevision)
    );
}

#[test]
fn reference_refuses_cursors_from_before_a_same_revision_change() {
    old_cursors_are_refused(&mut ReferenceProjection::new(rev()));
}

#[test]
fn staging_batches_keep_working_with_one_revision() {
    let mut projection = ReferenceProjection::new(rev());
    for clock in 1..=5 {
        projection
            .apply_staging_delta(&same_revision(vec![item(clock), child(clock, clock)]))
            .unwrap();
    }
    let read = projection.open_read().unwrap();
    let mut seen = Vec::new();
    let mut cursor = None;
    loop {
        let page = read.children(Parent::Root, cursor.as_ref(), 2).unwrap();
        seen.extend(page.rows.iter().map(|row| row.child));
        match page.next {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    assert_eq!(seen, (1..=5).map(note).collect::<Vec<_>>());
}

#[cfg(feature = "runtime")]
#[test]
fn sqlite_refuses_cursors_from_before_a_same_revision_change() {
    let dir = tempfile::tempdir().unwrap();
    let mut projection =
        crate::graph::projection::SqliteProjection::open(&dir.path().join("p.sqlite"), rev())
            .unwrap();
    old_cursors_are_refused(&mut projection);
}
