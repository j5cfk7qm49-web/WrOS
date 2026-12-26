//! Integration tests for Brain graph projection (Session 6): reference and
//! SQLite conformance, distinct graph cache location, and SQLite transaction
//! rollback on injected failure.

use grimoire_brain::graph::conformance::{
    assert_conformance, assert_dangling_edges_conformance, assert_errors_and_ordering_conformance,
    assert_schema_and_values_conformance, empty_revision,
};
use grimoire_brain::graph::projection::{
    GRAPH_CACHE_DB, GRAPH_CACHE_SUBDIR, ReferenceProjection, graph_cache_path,
};

#[test]
fn reference_passes_supplied_conformance() {
    let mut projection = ReferenceProjection::new(empty_revision());
    assert_conformance(&mut projection).unwrap();
}

#[test]
fn reference_passes_schema_and_values_conformance() {
    let mut projection = ReferenceProjection::new(empty_revision());
    assert_schema_and_values_conformance(&mut projection).unwrap();
}

#[test]
fn reference_passes_dangling_edges_conformance() {
    let mut projection = ReferenceProjection::new(empty_revision());
    assert_dangling_edges_conformance(&mut projection).unwrap();
}

#[test]
fn reference_passes_errors_and_ordering_conformance() {
    let mut projection = ReferenceProjection::new(empty_revision());
    assert_errors_and_ordering_conformance(&mut projection).unwrap();
}

#[test]
fn graph_cache_location_is_distinct_from_legacy_live_db() {
    let root = std::path::Path::new("/tmp/wros-cache-check");
    let path = graph_cache_path(root);
    assert_eq!(path, root.join(GRAPH_CACHE_SUBDIR).join(GRAPH_CACHE_DB));
    assert_ne!(path, root.join("live.sqlite"));
}

#[cfg(feature = "runtime")]
mod sqlite_tests {
    use std::fs;

    use grimoire_brain::graph::conformance::{
        assert_conformance, assert_dangling_edges_conformance,
        assert_errors_and_ordering_conformance, assert_schema_and_values_conformance,
        empty_revision,
    };
    use grimoire_brain::graph::edges::{
        Direction, Edge, EdgeAlternatives, EdgeId, EdgeKind, EdgeRecord,
    };
    use grimoire_brain::graph::items::{
        Item, ItemStatus, OrderKey, Parent, Placement, PlacementId, Position,
    };
    use grimoire_brain::graph::projection::{
        Delta, FactChange, IndexStatus, ItemRead, Projection, ProjectionError, ReadRevision,
        Revision, SqliteProjection, graph_cache_path,
    };
    use grimoire_brain::graph::{LibraryId, Lifecycle, OperationId};
    use grimoire_brain::model::{NodeId, OpId};
    use rusqlite::Connection;
    use tempfile::tempdir;

    #[test]
    fn sqlite_passes_supplied_conformance() {
        let dir = tempdir().unwrap();
        let mut projection = SqliteProjection::open_in_cache(dir.path(), empty_revision()).unwrap();
        assert_conformance(&mut projection).unwrap();
    }

    #[test]
    fn sqlite_passes_schema_and_values_conformance() {
        let dir = tempdir().unwrap();
        let mut projection = SqliteProjection::open_in_cache(dir.path(), empty_revision()).unwrap();
        assert_schema_and_values_conformance(&mut projection).unwrap();
    }

    #[test]
    fn sqlite_passes_dangling_edges_conformance() {
        let dir = tempdir().unwrap();
        let mut projection = SqliteProjection::open_in_cache(dir.path(), empty_revision()).unwrap();
        assert_dangling_edges_conformance(&mut projection).unwrap();
    }

    #[test]
    fn sqlite_passes_errors_and_ordering_conformance() {
        let dir = tempdir().unwrap();
        let mut projection = SqliteProjection::open_in_cache(dir.path(), empty_revision()).unwrap();
        assert_errors_and_ordering_conformance(&mut projection).unwrap();
    }

    #[test]
    fn sqlite_uses_distinct_graph_cache_without_touching_legacy_live_db() {
        let dir = tempdir().unwrap();
        let legacy_path = dir.path().join("live.sqlite");
        fs::write(&legacy_path, b"legacy-v1-sentinel").unwrap();

        let mut projection = SqliteProjection::open_in_cache(dir.path(), empty_revision()).unwrap();
        assert_eq!(projection.db_path(), graph_cache_path(dir.path()));
        assert!(projection.db_path().exists());

        let rev1 = Revision {
            frontier: [OperationId::Legacy(OpId {
                clock: 1,
                device: 9,
            })]
            .into(),
            ..empty_revision()
        };
        let n1 = NodeId::Note(OpId {
            clock: 1,
            device: 9,
        });
        projection
            .apply_delta(&Delta {
                from: empty_revision(),
                to: rev1.clone(),
                changes: vec![FactChange::Item(
                    n1,
                    Some(ItemRead {
                        status: ItemStatus::Unfiled,
                        item: Some(Item {
                            id: n1,
                            lifecycle: Lifecycle::Live,
                            body: "graph note".into(),
                            tokens: Vec::new(),
                        }),
                    }),
                )],
            })
            .unwrap();

        // Legacy cache file is completely untouched.
        assert_eq!(fs::read(&legacy_path).unwrap(), b"legacy-v1-sentinel");

        // Reopening preserves the committed revision and facts.
        drop(projection);
        let reopened = SqliteProjection::open_in_cache(dir.path(), empty_revision()).unwrap();
        let read = reopened.open_read().unwrap();
        assert_eq!(read.stamp().revision, rev1);
        assert_eq!(read.stamp().status, IndexStatus::Current);
        assert_eq!(read.item(n1).unwrap().status, ItemStatus::Unfiled);

        // Opening with a mismatched library or schema signals reconstruction (StaleRevision).
        let wrong_library = Revision {
            library: LibraryId(77),
            ..empty_revision()
        };
        assert!(matches!(
            SqliteProjection::open_in_cache(dir.path(), wrong_library),
            Err(ProjectionError::StaleRevision)
        ));
        let wrong_schema = Revision {
            schema: 2,
            ..empty_revision()
        };
        assert!(matches!(
            SqliteProjection::open_in_cache(dir.path(), wrong_schema),
            Err(ProjectionError::StaleRevision)
        ));
    }

    #[test]
    fn sqlite_rolls_back_facts_and_stamp_on_injected_failure() {
        let dir = tempdir().unwrap();
        let mut projection = SqliteProjection::open_in_cache(dir.path(), empty_revision()).unwrap();

        let n1 = NodeId::Note(OpId {
            clock: 1,
            device: 3,
        });
        let n2 = NodeId::Note(OpId {
            clock: 2,
            device: 3,
        });
        let rev1 = Revision {
            frontier: [OperationId::Legacy(OpId {
                clock: 1,
                device: 3,
            })]
            .into(),
            ..empty_revision()
        };
        projection
            .apply_delta(&Delta {
                from: empty_revision(),
                to: rev1.clone(),
                changes: vec![
                    FactChange::Item(
                        n1,
                        Some(ItemRead {
                            status: ItemStatus::Live,
                            item: Some(Item {
                                id: n1,
                                lifecycle: Lifecycle::Live,
                                body: "before failure".into(),
                                tokens: Vec::new(),
                            }),
                        }),
                    ),
                    FactChange::Placement(
                        PlacementId::Legacy(n1),
                        Some(Placement {
                            id: PlacementId::Legacy(n1),
                            child: n1,
                            position: Position {
                                parent: Parent::Root,
                                after: None,
                                order: OrderKey(vec![1]),
                            },
                            lifecycle: Lifecycle::Live,
                        }),
                    ),
                ],
            })
            .unwrap();

        let pinned_before = projection.open_read().unwrap();

        // Inject a genuine SQLite failure mid-transaction on graph_edges insert.
        {
            let fault = Connection::open(projection.db_path()).unwrap();
            fault
                .execute_batch(
                    "CREATE TRIGGER inject_edge_failure
                     BEFORE INSERT ON graph_edges
                     BEGIN
                         SELECT RAISE(ABORT, 'injected sqlite failure');
                     END;",
                )
                .unwrap();
        }

        let rev2 = Revision {
            frontier: [OperationId::Legacy(OpId {
                clock: 2,
                device: 3,
            })]
            .into(),
            ..rev1.clone()
        };
        let failing_delta = Delta {
            from: rev1.clone(),
            to: rev2.clone(),
            changes: vec![
                // These first two writes succeed inside the transaction before the edge triggers ABORT.
                FactChange::Item(
                    n1,
                    Some(ItemRead {
                        status: ItemStatus::Live,
                        item: Some(Item {
                            id: n1,
                            lifecycle: Lifecycle::Live,
                            body: "mutated inside aborted tx".into(),
                            tokens: Vec::new(),
                        }),
                    }),
                ),
                FactChange::Placement(
                    PlacementId::Legacy(n2),
                    Some(Placement {
                        id: PlacementId::Legacy(n2),
                        child: n2,
                        position: Position {
                            parent: Parent::Root,
                            after: Some(PlacementId::Legacy(n1)),
                            order: OrderKey(vec![2]),
                        },
                        lifecycle: Lifecycle::Live,
                    }),
                ),
                FactChange::Edge(
                    EdgeId::Legacy { from: n1, to: n2 },
                    Some(EdgeRecord {
                        edge: Edge {
                            id: EdgeId::Legacy { from: n1, to: n2 },
                            from: n1,
                            to: n2,
                            kind: EdgeKind::Plain,
                            details: None,
                            lifecycle: Lifecycle::Live,
                        },
                        alternatives: EdgeAlternatives::default(),
                    }),
                ),
            ],
        };

        let err = projection.apply_delta(&failing_delta).unwrap_err();
        assert!(
            matches!(err, ProjectionError::Index(ref msg) if msg.contains("injected sqlite failure")),
            "expected injected SQLite failure, got {err:?}"
        );

        // Both a freshly opened reader and the previously pinned reader see rev1 intact.
        let after_rollback = projection.open_read().unwrap();
        assert_eq!(after_rollback.stamp().revision, rev1);
        assert_eq!(
            after_rollback.item(n1).unwrap().item.unwrap().body,
            "before failure"
        );
        assert_eq!(
            after_rollback
                .children(Parent::Root, None, 10)
                .unwrap()
                .rows
                .len(),
            1
        );
        assert!(
            after_rollback
                .connections(n1, Direction::Outgoing, None, 10)
                .unwrap()
                .rows
                .is_empty()
        );
        assert_eq!(pinned_before.stamp().revision, rev1);

        // Removing the injected fault allows the exact same delta to commit atomically.
        {
            let fault = Connection::open(projection.db_path()).unwrap();
            fault
                .execute_batch("DROP TRIGGER inject_edge_failure;")
                .unwrap();
        }
        projection.apply_delta(&failing_delta).unwrap();

        let committed = projection.open_read().unwrap();
        assert_eq!(committed.stamp().revision, rev2);
        assert_eq!(
            committed.item(n1).unwrap().item.unwrap().body,
            "mutated inside aborted tx"
        );
        assert_eq!(
            committed
                .children(Parent::Root, None, 10)
                .unwrap()
                .rows
                .len(),
            2
        );
        assert_eq!(
            committed
                .connections(n1, Direction::Outgoing, None, 10)
                .unwrap()
                .rows
                .len(),
            1
        );
        // The reader pinned before the commit still sees rev1.
        assert_eq!(pinned_before.stamp().revision, rev1);
        assert_eq!(
            pinned_before
                .children(Parent::Root, None, 10)
                .unwrap()
                .rows
                .len(),
            1
        );
    }

    /// 4906658555: both delete-before-insert paths for agreed values must seek by
    /// (field, item), not scan every value of the field.
    #[test]
    fn agreed_value_deletes_seek_by_field_and_item() {
        let dir = tempdir().unwrap();
        let projection = SqliteProjection::open_in_cache(dir.path(), empty_revision()).unwrap();
        let conn = Connection::open(projection.db_path()).unwrap();
        let plan: Vec<String> = conn
            .prepare(
                "EXPLAIN QUERY PLAN DELETE FROM graph_agreed_values WHERE item_key = ?1 AND field_key = ?2",
            )
            .unwrap()
            .query_map([b"i".to_vec(), b"f".to_vec()], |row| row.get::<_, String>(3))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        let plan = plan.join("\n");
        assert!(
            plan.contains("item_key=?") && plan.contains("field_key=?"),
            "delete does not seek by field and item: {plan}"
        );
    }
}
