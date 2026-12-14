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
