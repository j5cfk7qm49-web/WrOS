#![cfg(test)]
//! Round 113: CodeRabbit Major findings on queries (PR #250).

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use grimoire_brain::graph::items::ItemStatus;
use grimoire_brain::graph::projection::{
    Cursor, IndexStatus, ProjectionError, ReadScope, ReadStamp, Revision,
};
use grimoire_brain::graph::query::runner::{QueryCoordinator, RunnerConfig};
use grimoire_brain::graph::query::sql::ReferenceItem;
use grimoire_brain::graph::query::{
    CheckedQuery, Limits, NameCatalog, QUERY_VERSION, QueryCompiler, QueryDefinition,
    ReferenceStore, SavedDefinition, StandardQueryCompiler, parse_and_bind,
};
use grimoire_brain::graph::{GraphOpId, LibraryId, OperationId};
use grimoire_brain::model::{NodeId, OpId};

fn node(clock: u64) -> NodeId {
    NodeId::Note(OpId { clock, device: 1 })
}

fn stamp(clock: u64) -> ReadStamp {
    ReadStamp {
        revision: Revision {
            library: LibraryId(7),
            frontier: BTreeSet::from([OperationId::Graph(GraphOpId { clock, device: 1 })]),
            schema: 1,
        },
        status: IndexStatus::Current,
    }
}

fn check(text: &str, catalog: &NameCatalog, limits: Limits) -> (SavedDefinition, CheckedQuery) {
    let query = parse_and_bind(text, catalog, limits).expect("parse query");
    let saved = SavedDefinition {
        version: QUERY_VERSION,
        definition: QueryDefinition::Advanced(query),
    };
    let checked = StandardQueryCompiler
        .check(&saved, limits)
        .expect("check query");
    (saved, checked)
}

fn live_items(clocks: impl IntoIterator<Item = u64>) -> Vec<ReferenceItem> {
    clocks
        .into_iter()
        .map(|clock| ReferenceItem {
            id: node(clock),
            body: format!("Note {clock}"),
            status: ItemStatus::Live,
        })
        .collect()
}

/// 4906663292: request A fails on a stale cursor, then request B replaces it
/// before anyone polls. B's caller must get B's result, not A's error.
#[test]
fn a_superseded_requests_error_is_not_returned_for_the_active_request() {
    let mut catalog = NameCatalog::new();
    catalog.insert_item(node(1), "Start");
    let store = Arc::new(ReferenceStore {
        items: live_items(1..=3),
        ..ReferenceStore::default()
    });
    let current = stamp(10);
    let (saved, checked) = check(
        "return (?i) where item(?i), ?i = @Start.",
        &catalog,
        Limits::default(),
    );
    let stale_cursor = Cursor {
        revision: stamp(9).revision,
        scope: ReadScope::Query(saved.clone()),
        position: Vec::new(),
    };

    let mut coordinator = QueryCoordinator::new();
    let _a = coordinator.submit_reference(
        Arc::clone(&store),
        current.clone(),
        saved.clone(),
        checked.clone(),
        Some(stale_cursor),
        RunnerConfig::default(),
    );
    // Let A's worker fail and send its error before B is submitted.
    std::thread::sleep(Duration::from_millis(100));
    let b = coordinator.submit_reference(
        store,
        current.clone(),
        saved,
        checked,
        None,
        RunnerConfig::default(),
    );
    let result = coordinator
        .wait_for_active(&current.revision, Duration::from_secs(60))
        .expect("B completes");
    assert_ne!(result, Err(ProjectionError::StaleRevision));
    let outcome = result.expect("B succeeds");
    assert_eq!(outcome.request_id(), b);
    // On a busy machine A's error can still be on its way when B is done.
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    while coordinator.discarded_count() == 0 && std::time::Instant::now() < deadline {
        assert_eq!(coordinator.poll(&current.revision), None);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(coordinator.discarded_count(), 1);
}

/// 4906663301 fixture: notes 1-3, note 1 placed at root, 2 under 1, 3 under 2.
fn placed_store() -> ReferenceStore {
    use grimoire_brain::graph::Creation;
    use grimoire_brain::graph::items::{Parent, PlacementId};
    use grimoire_brain::graph::query::sql::ReferencePlacement;
    let placement = |slot, parent, child| ReferencePlacement {
        id: PlacementId::Created(Creation {
            operation: GraphOpId {
                clock: 600,
                device: 1,
            },
            slot,
        }),
        parent,
        child: node(child),
    };
    ReferenceStore {
        items: live_items(1..=3),
        placements: vec![
            placement(0, Parent::Root, 1),
            placement(1, Parent::Item(node(1)), 2),
            placement(2, Parent::Item(node(2)), 3),
        ],
        ..ReferenceStore::default()
    }
}

/// A rule with a `placed` parent alternative and an `item` alternative has an
/// Item signature, so its rows are items: note parents become items and the
/// root is left out.
const PARENT_OR_ITEM: &str = "rule spot(?x) :- placed(_, ?x, _).\n\
     rule spot(?x) :- item(?x), not placed(_, _, ?x).\n\
     return (?x) where spot(?x).";

fn expected_spots() -> Vec<Vec<grimoire_brain::graph::query::Cell>> {
    use grimoire_brain::graph::query::Cell;
    // Parents 1 and 2; no unplaced items.
    vec![vec![Cell::Item(node(1))], vec![Cell::Item(node(2))]]
}

#[test]
fn simple_reference_rules_coerce_parent_values_to_items() {
    use grimoire_brain::graph::query::CancelHandle;
    use grimoire_brain::graph::query::runner::{RequestId, RunRequest, run_reference_query};
    let store = placed_store();
    let (saved, checked) = check(PARENT_OR_ITEM, &NameCatalog::new(), Limits::default());
    let out = run_reference_query(
        &store,
        &stamp(50),
        RunRequest {
            saved: &saved,
            checked: &checked,
            cursor: None,
            config: RunnerConfig::default(),
            request_id: RequestId(1),
            cancel: &CancelHandle::default(),
        },
    )
    .expect("reference run");
    let mut rows = out
        .authoritative_complete()
        .expect("complete")
        .rows()
        .to_vec();
    rows.sort();
    assert_eq!(rows, expected_spots());
}

fn reference_rows(
    store: &ReferenceStore,
    text: &str,
    catalog: &NameCatalog,
) -> Vec<Vec<grimoire_brain::graph::query::Cell>> {
    use grimoire_brain::graph::query::CancelHandle;
    use grimoire_brain::graph::query::runner::{RequestId, RunRequest, run_reference_query};
    let (saved, checked) = check(text, catalog, Limits::default());
    let out = run_reference_query(
        store,
        &stamp(50),
        RunRequest {
            saved: &saved,
            checked: &checked,
            cursor: None,
            config: RunnerConfig::default(),
            request_id: RequestId(1),
            cancel: &CancelHandle::default(),
        },
    )
    .expect("reference run");
    out.authoritative_complete()
        .expect("complete")
        .rows()
        .to_vec()
}

/// 4906663306 fixture: note 1 links to note 9, note 2 links to the built-in
/// Book. SQLite compares and sorts links by their external ID (`b-book` before
/// `n-…`); the reference engine compared them by `NodeId` order instead.
fn link_store() -> (ReferenceStore, NameCatalog) {
    use grimoire_brain::graph::fields::Value;
    use grimoire_brain::model::{Builtin, FieldId};
    let field = FieldId::Custom(OpId {
        clock: 700,
        device: 1,
    });
    let mut catalog = NameCatalog::new();
    catalog.insert_field(field, "Ref");
    let store = ReferenceStore {
        items: live_items([1, 2, 9]),
        values: vec![
            (node(1), field, Value::Link(node(9))),
            (node(2), field, Value::Link(NodeId::Builtin(Builtin::Book))),
        ],
        ..ReferenceStore::default()
    };
    (store, catalog)
}

const LINK_LESS_SIMPLE: &str =
    "return (?a, ?b) where value(?a, @Ref, ?x), value(?b, @Ref, ?y), ?x < ?y.";
const LINK_LESS_RECURSIVE: &str = "rule r(?x, ?y) :- value(?x, @Ref, ?y).\n\
     rule r(?x, ?y) :- r(?x, ?y), item(?x).\n\
     return (?a, ?b) where r(?a, ?x), r(?b, ?y), ?x < ?y.";

#[test]
fn link_comparisons_use_the_same_order_as_sorting_in_the_reference_engine() {
    use grimoire_brain::graph::query::Cell;
    let (store, catalog) = link_store();
    // The Book link sorts first, so only (2, 1) has ?x < ?y.
    let expected = vec![vec![Cell::Item(node(2)), Cell::Item(node(1))]];
    assert_eq!(reference_rows(&store, LINK_LESS_SIMPLE, &catalog), expected);
    assert_eq!(
        reference_rows(&store, LINK_LESS_RECURSIVE, &catalog),
        expected
    );
}

#[cfg(feature = "runtime")]
mod sqlite_r113 {
    use super::*;
    use grimoire_brain::graph::Creation;
    use grimoire_brain::graph::edges::{EdgeId, EdgeKind};
    use grimoire_brain::graph::query::runner::{
        PinnedSqliteQueryDb, RequestId, RunRequest, run_reference_query, run_sqlite_query,
    };
    use grimoire_brain::graph::query::sql::ReferenceEdge;
    use grimoire_brain::graph::query::{CancelHandle, Cell};
    use tempfile::TempDir;

    fn rows(
        store: &ReferenceStore,
        text: &str,
        catalog: &NameCatalog,
        candidates: usize,
    ) -> (Vec<Vec<Cell>>, Vec<Vec<Cell>>) {
        let limits = Limits {
            candidates,
            ..Limits::default()
        };
        let (saved, checked) = check(text, catalog, Limits::default());
        let stamp = stamp(50);
        let config = RunnerConfig {
            limits,
            ..RunnerConfig::default()
        };
        let reference = run_reference_query(
            store,
            &stamp,
            RunRequest {
                saved: &saved,
                checked: &checked,
                cursor: None,
                config,
                request_id: RequestId(1),
                cancel: &CancelHandle::default(),
            },
        )
        .expect("reference run");
        let dir = TempDir::new().expect("tempdir");
        let db = PinnedSqliteQueryDb::create_from_reference(
            &dir.path().join("q.sqlite"),
            store,
            stamp.clone(),
        )
        .expect("sqlite db");
        let mut pinned = db.open_pinned_readonly().expect("pinned");
        let sqlite = run_sqlite_query(
            pinned.connection_mut(),
            &stamp,
            RunRequest {
                saved: &saved,
                checked: &checked,
                cursor: None,
                config,
                request_id: RequestId(2),
                cancel: &CancelHandle::default(),
            },
        )
        .expect("sqlite run");
        let take = |out: grimoire_brain::graph::query::runner::RunOutcome| {
            let mut rows = out
                .authoritative_complete()
                .expect("complete under the candidate limit")
                .rows()
                .to_vec();
            rows.sort();
            rows
        };
        (take(reference), take(sqlite))
    }

    /// 4906663252: duplicate rule rows must not use up the step's LIMIT, or a
    /// distinct row is dropped while the run still reports Complete.
    #[test]
    fn duplicate_rule_rows_do_not_hide_distinct_rows_under_the_candidate_limit() {
        let supports = EdgeKind::Named(Creation {
            operation: GraphOpId {
                clock: 900,
                device: 1,
            },
            slot: 0,
        });
        let mut catalog = NameCatalog::new();
        catalog.insert_edge_kind(supports, "supports");
        // Node 1 has ten parallel edges to node 2; nodes 2 and 3 have one each.
        let mut edges = Vec::new();
        let mut slot = 0;
        let mut edge = |from: u64, to: u64| {
            edges.push(ReferenceEdge {
                id: EdgeId::Created(Creation {
                    operation: GraphOpId {
                        clock: 901,
                        device: 1,
                    },
                    slot,
                }),
                from: node(from),
                kind: supports,
                to: node(to),
            });
            slot += 1;
        };
        for _ in 0..10 {
            edge(1, 2);
        }
        edge(2, 3);
        edge(3, 4);
        let store = ReferenceStore {
            items: live_items(1..=4),
            edges,
            ..ReferenceStore::default()
        };

        // Non-recursive stratum in a staged plan: three distinct sources behind
        // ten duplicate rows.
        let (reference, sqlite) = rows(
            &store,
            "rule src(?x) :- edge(_, ?x, @supports, _).\n\
             rule reach(?x, ?y) :- edge(_, ?x, @supports, ?y).\n\
             rule reach(?x, ?z) :- reach(?x, ?y), edge(_, ?y, @supports, ?z).\n\
             return (?x) where src(?x), reach(?x, _).",
            &catalog,
            9,
        );
        assert_eq!(reference.len(), 3);
        assert_eq!(sqlite, reference, "non-recursive step dropped a row");

        // Fixed-point seed: the ten parallel edges give one distinct pair.
        let (reference, sqlite) = rows(
            &store,
            "rule path(?x, ?y) :- edge(_, ?x, @supports, ?y).\n\
             rule path(?x, ?z) :- path(?x, ?y), path(?y, ?z).\n\
             return (?x, ?y) where path(?x, ?y).",
            &catalog,
            8,
        );
        assert_eq!(reference.len(), 6);
        assert_eq!(sqlite, reference, "fixed-point seed dropped a row");
    }

    #[test]
    fn simple_sqlite_rules_coerce_parent_values_to_items() {
        let store = placed_store();
        let (saved, checked) = check(PARENT_OR_ITEM, &NameCatalog::new(), Limits::default());
        let stamp = stamp(50);
        let dir = TempDir::new().expect("tempdir");
        let db = PinnedSqliteQueryDb::create_from_reference(
            &dir.path().join("q.sqlite"),
            &store,
            stamp.clone(),
        )
        .expect("sqlite db");
        let mut pinned = db.open_pinned_readonly().expect("pinned");
        let out = run_sqlite_query(
            pinned.connection_mut(),
            &stamp,
            RunRequest {
                saved: &saved,
                checked: &checked,
                cursor: None,
                config: RunnerConfig::default(),
                request_id: RequestId(3),
                cancel: &CancelHandle::default(),
            },
        )
        .expect("sqlite run");
        let mut rows = out
            .authoritative_complete()
            .expect("complete")
            .rows()
            .to_vec();
        rows.sort();
        assert_eq!(rows, expected_spots());
    }

    #[test]
    fn link_comparisons_agree_between_sqlite_and_reference() {
        let (store, catalog) = link_store();
        for text in [LINK_LESS_SIMPLE, LINK_LESS_RECURSIVE] {
            let (reference, sqlite) = rows(&store, text, &catalog, Limits::default().candidates);
            assert_eq!(sqlite, reference, "engines disagree on {text}");
            assert_eq!(reference.len(), 1);
        }
    }
}

/// 4906663267: the recursive reference evaluator checked the deadline only
/// before the final anti-join scan. A scan that outlives the deadline must
/// end the run as timed out, not report Complete.
#[test]
fn a_final_anti_join_that_outlives_the_deadline_is_not_complete() {
    use grimoire_brain::graph::Creation;
    use grimoire_brain::graph::edges::{EdgeId, EdgeKind};
    use grimoire_brain::graph::query::runner::{
        IncompleteReason, RequestId, RunOutcome, RunRequest, run_reference_query,
    };
    use grimoire_brain::graph::query::sql::ReferenceEdge;
    use grimoire_brain::graph::query::{CancelHandle, Limit};
    use std::time::Instant;

    let supports = EdgeKind::Named(Creation {
        operation: GraphOpId {
            clock: 900,
            device: 1,
        },
        slot: 0,
    });
    let mut catalog = NameCatalog::new();
    catalog.insert_edge_kind(supports, "supports");
    let count = 100u64;
    let mut edges = Vec::new();
    for i in 0..count {
        for step in 1..=4 {
            edges.push(ReferenceEdge {
                id: EdgeId::Created(Creation {
                    operation: GraphOpId {
                        clock: 901,
                        device: 1,
                    },
                    slot: (i * 4 + step) as u32,
                }),
                from: node(1 + i),
                kind: supports,
                to: node(1 + (i + step) % count),
            });
        }
    }
    let store = ReferenceStore {
        items: live_items(1..=count),
        edges,
        ..ReferenceStore::default()
    };
    // A small recursive rule keeps the run on the recursive evaluator; the
    // final body's anti-join scans every edge for each of the 10,000 pairs.
    let (saved, checked) = check(
        "rule reach(?x, ?y) :- edge(_, ?x, @supports, ?y), item(?x), not item(?y).\n\
         rule reach(?x, ?z) :- reach(?x, ?y), edge(_, ?y, @supports, ?z).\n\
         return (?x, ?y) where item(?x), item(?y), not reach(?x, ?y), not edge(_, ?x, @supports, ?y).",
        &catalog,
        Limits::default(),
    );
    let wall_time = Duration::from_millis(300);
    let config = RunnerConfig {
        limits: Limits {
            wall_time,
            ..Limits::default()
        },
        ..RunnerConfig::default()
    };
    let started = Instant::now();
    let outcome = run_reference_query(
        &store,
        &stamp(50),
        RunRequest {
            saved: &saved,
            checked: &checked,
            cursor: None,
            config,
            request_id: RequestId(1),
            cancel: &CancelHandle::default(),
        },
    )
    .expect("reference run");
    let elapsed = started.elapsed();
    match outcome {
        RunOutcome::Incomplete(run) => {
            assert_eq!(run.reason, IncompleteReason::LimitReached(Limit::WallTime));
        }
        other => panic!(
            "run took {elapsed:?} against a {wall_time:?} limit but returned {:?}",
            other.authoritative_complete().map(|page| page.rows().len())
        ),
    }
}

/// 4906663258 (recursive path): two independent `item` calls build a cross
/// join. The intermediate bindings must count against the scratch budget even
/// though the query returns one column.
#[test]
fn recursive_reference_joins_charge_intermediate_bindings_to_scratch() {
    use grimoire_brain::graph::query::CancelHandle;
    use grimoire_brain::graph::query::Limit;
    use grimoire_brain::graph::query::runner::{
        IncompleteReason, RequestId, RunOutcome, RunRequest, run_reference_query,
    };
    let store = ReferenceStore {
        items: live_items(1..=400),
        ..ReferenceStore::default()
    };
    let (saved, checked) = check(
        "rule r(?x) :- item(?x), not item(?x).\n\
         rule r(?x) :- r(?x), item(?x).\n\
         return (?a) where item(?a), item(?b), not r(?b).",
        &NameCatalog::new(),
        Limits::default(),
    );
    let outcome = run_reference_query(
        &store,
        &stamp(50),
        RunRequest {
            saved: &saved,
            checked: &checked,
            cursor: None,
            config: RunnerConfig {
                scratch_budget_bytes: 256 * 1024,
                ..RunnerConfig::default()
            },
            request_id: RequestId(1),
            cancel: &CancelHandle::default(),
        },
    )
    .expect("reference run");
    match outcome {
        RunOutcome::Incomplete(run) => assert_eq!(
            run.reason,
            IncompleteReason::LimitReached(Limit::ScratchSpace)
        ),
        RunOutcome::Complete(_) => {
            panic!("160,000 intermediate bindings fit a 256 KiB scratch budget")
        }
    }
}

/// 4906663258 (simple path): two independent `item` calls in a simple
/// (non-recursive) query build a cross join. Its intermediate bindings count
/// against the scratch budget too, even though only one column is returned.
#[test]
fn simple_reference_joins_charge_intermediate_bindings_to_scratch() {
    use grimoire_brain::graph::query::runner::{
        IncompleteReason, RequestId, RunOutcome, RunRequest, run_reference_query,
    };
    use grimoire_brain::graph::query::{CancelHandle, Limit};
    let store = ReferenceStore {
        items: live_items(1..=400),
        ..ReferenceStore::default()
    };
    let (saved, checked) = check(
        "return (?a) where item(?a), item(?b).",
        &NameCatalog::new(),
        Limits::default(),
    );
    let outcome = run_reference_query(
        &store,
        &stamp(51),
        RunRequest {
            saved: &saved,
            checked: &checked,
            cursor: None,
            config: RunnerConfig {
                scratch_budget_bytes: 256 * 1024,
                ..RunnerConfig::default()
            },
            request_id: RequestId(1),
            cancel: &CancelHandle::default(),
        },
    )
    .expect("reference run");
    match outcome {
        RunOutcome::Incomplete(run) => assert_eq!(
            run.reason,
            IncompleteReason::LimitReached(Limit::ScratchSpace)
        ),
        RunOutcome::Complete(_) => {
            panic!("160,000 simple intermediate bindings fit a 256 KiB scratch budget")
        }
    }
}
