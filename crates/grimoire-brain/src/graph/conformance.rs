//! The shared projection suite. Session 6 runs this against the reference
//! and SQLite implementations. Session 7 adds restart and rebuild fixtures.

use crate::graph::edges::{Direction, Edge, EdgeAlternatives, EdgeId, EdgeKind, EdgeRecord};
use crate::graph::items::{Item, ItemStatus, OrderKey, Parent, Placement, PlacementId, Position};
use crate::graph::projection::{
    Delta, FactChange, IndexStatus, ItemRead, Projection, ProjectionError, ReadRevision, Revision,
};
use crate::graph::query::{CancelHandle, Limits, SavedDefinition};
use crate::graph::{LibraryId, Lifecycle, OperationId};
use crate::model::{NodeId, OpId};
use crate::schema::SavedQuery;

pub fn empty_revision() -> Revision {
    Revision {
        library: LibraryId(1),
        frontier: Default::default(),
        schema: 1,
    }
}

/// Seed an empty projection opened at `empty_revision()`, and exercise
/// independent facts, order ties, pinning, failures and cancellation.
pub fn assert_conformance(index: &mut impl Projection) -> Result<(), ProjectionError> {
    let first = node(1);
    let second = node(2);
    let deleted = node(3);
    let pending = node(4);
    let missing = node(5);
    let revision = Revision {
        frontier: [OperationId::Legacy(OpId {
            clock: 4,
            device: 2,
        })]
        .into(),
        ..empty_revision()
    };
    let edge = EdgeRecord {
        edge: Edge {
            id: EdgeId::Legacy {
                from: first,
                to: second,
            },
            from: first,
            to: second,
            kind: EdgeKind::Plain,
            details: None,
            lifecycle: Lifecycle::Live,
        },
        alternatives: EdgeAlternatives::default(),
    };

    index.apply_delta(&Delta {
        from: empty_revision(),
        to: revision.clone(),
        changes: vec![
            item(second, ItemStatus::Live),
            item(first, ItemStatus::Live),
            item(deleted, ItemStatus::Deleted),
            FactChange::Item(
                pending,
                Some(ItemRead {
                    status: ItemStatus::Pending,
                    item: None,
                }),
            ),
            placement(second),
            placement(first),
            FactChange::Edge(edge.edge.id, Some(edge.clone())),
        ],
    })?;

    let read = index.open_read()?;
    assert_eq!(read.stamp().revision, revision);
    assert_eq!(read.stamp().status, IndexStatus::Current);
    assert_eq!(read.item(deleted)?.status, ItemStatus::Deleted);
    assert_eq!(read.item(pending)?.status, ItemStatus::Pending);
    assert_eq!(read.item(missing)?.status, ItemStatus::Missing);
    let page = read.children(Parent::Root, None, 1)?;
    assert_eq!(
        page.rows.iter().map(|row| row.child).collect::<Vec<_>>(),
        [first]
    );
    let cursor = page.next.ok_or(ProjectionError::WrongCursor)?;
    let page = read.children(Parent::Root, Some(&cursor), 1)?;
    assert_eq!(
        page.rows.iter().map(|row| row.child).collect::<Vec<_>>(),
        [second]
    );
    assert!(page.next.is_none());
    assert_eq!(
        read.children(Parent::Item(first), Some(&cursor), 1).err(),
        Some(ProjectionError::WrongCursor)
    );
    assert_eq!(
        read.connections(second, Direction::Incoming, None, 10)?
            .rows,
        [edge]
    );
    assert!(
        read.connections(second, Direction::Outgoing, None, 10)?
            .rows
            .is_empty()
    );

    let cancel = CancelHandle::default();
    cancel.clone().cancel();
    let query = SavedDefinition::from(SavedQuery::Text("fixture".into()));
    assert_eq!(
        read.run_query(&query, None, Limits::default(), &cancel)
            .err(),
        Some(ProjectionError::Cancelled)
    );
    let next = Revision {
        frontier: [OperationId::Legacy(OpId {
            clock: 5,
            device: 2,
        })]
        .into(),
        ..revision.clone()
    };
    let mut invalid = placement(first);
    if let FactChange::Placement(id, _) = &mut invalid {
        *id = PlacementId::Legacy(missing);
    }
    assert_eq!(
        index.apply_delta(&Delta {
            from: revision.clone(),
            to: next.clone(),
            changes: vec![
                FactChange::Placement(PlacementId::Legacy(first), None),
                invalid
            ],
        }),
        Err(ProjectionError::InvalidDelta)
    );
    let after_failure = index.open_read()?;
    assert_eq!(after_failure.stamp().revision, revision);
    assert_eq!(
        after_failure.children(Parent::Root, None, 10)?.rows.len(),
        2
    );

    index.apply_delta(&Delta {
        from: revision,
        to: next.clone(),
        changes: vec![
            item(first, ItemStatus::Unfiled),
            FactChange::Placement(PlacementId::Legacy(first), None),
        ],
    })?;
    let latest = index.open_read()?;
    assert_eq!(latest.stamp().revision, next);
    assert_eq!(latest.item(first)?.status, ItemStatus::Unfiled);
    assert_eq!(
        latest.children(Parent::Root, Some(&cursor), 1).err(),
        Some(ProjectionError::StaleRevision)
    );
    assert_eq!(read.children(Parent::Root, None, 10)?.rows.len(), 2);
    Ok(())
}

fn node(clock: u64) -> NodeId {
    NodeId::Note(OpId { clock, device: 2 })
}

fn item(id: NodeId, status: ItemStatus) -> FactChange {
    FactChange::Item(
        id,
        Some(ItemRead {
            status,
            item: Some(Item {
                id,
                lifecycle: if status == ItemStatus::Deleted {
                    Lifecycle::Removed
                } else {
                    Lifecycle::Live
                },
                body: "fixture".into(),
                tokens: Vec::new(),
            }),
        }),
    )
}

fn placement(child: NodeId) -> FactChange {
    let id = PlacementId::Legacy(child);
    FactChange::Placement(
        id,
        Some(Placement {
            id,
            child,
            position: Position {
                parent: Parent::Root,
                after: None,
                order: OrderKey(vec![1]),
            },
            lifecycle: Lifecycle::Live,
        }),
    )
}
