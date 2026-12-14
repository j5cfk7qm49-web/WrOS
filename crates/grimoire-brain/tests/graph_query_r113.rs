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
        .wait_for_active(&current.revision, Duration::from_secs(5))
        .expect("B completes");
    assert_ne!(result, Err(ProjectionError::StaleRevision));
    let outcome = result.expect("B succeeds");
    assert_eq!(outcome.request_id(), b);
    assert_eq!(coordinator.discarded_count(), 1);
}

#[cfg(feature = "runtime")]
mod sqlite_r113 {
    use super::*;
    use grimoire_brain::graph::edges::{EdgeId, EdgeKind};
    use grimoire_brain::graph::query::runner::{
        PinnedSqliteQueryDb, RequestId, RunRequest, run_reference_query, run_sqlite_query,
    };
    use grimoire_brain::graph::query::sql::ReferenceEdge;
    use grimoire_brain::graph::query::{CancelHandle, Cell};
    use grimoire_brain::graph::Creation;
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
        let pinned = db.open_pinned_readonly().expect("pinned");
        let sqlite = run_sqlite_query(
            pinned.connection(),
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
            operation: GraphOpId { clock: 900, device: 1 },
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
                    operation: GraphOpId { clock: 901, device: 1 },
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
}
