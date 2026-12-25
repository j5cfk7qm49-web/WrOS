#![cfg(test)]
//! Source relations count against the scratch budget before the join keeps
//! them (finding 4906663258 on Brain PR #250).

use std::collections::BTreeSet;

use grimoire_brain::graph::items::ItemStatus;
use grimoire_brain::graph::projection::{IndexStatus, ReadStamp, Revision};
use grimoire_brain::graph::query::runner::{
    IncompleteReason, RequestId, RunOutcome, RunRequest, RunnerConfig, run_reference_query,
};
use grimoire_brain::graph::query::sql::ReferenceItem;
use grimoire_brain::graph::query::{
    CancelHandle, CheckedQuery, Limit, Limits, NameCatalog, QUERY_VERSION, QueryCompiler,
    QueryDefinition, ReferenceStore, SavedDefinition, StandardQueryCompiler, parse_and_bind,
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

fn check(text: &str) -> (SavedDefinition, CheckedQuery) {
    let limits = Limits::default();
    let query = parse_and_bind(text, &NameCatalog::new(), limits).expect("parse query");
    let saved = SavedDefinition {
        version: QUERY_VERSION,
        definition: QueryDefinition::Advanced(query),
    };
    let checked = StandardQueryCompiler
        .check(&saved, limits)
        .expect("check query");
    (saved, checked)
}

fn store_with(count: u64, body: impl Fn(u64) -> String) -> ReferenceStore {
    ReferenceStore {
        items: (1..=count)
            .map(|clock| ReferenceItem {
                id: node(clock),
                body: body(clock),
                status: ItemStatus::Live,
            })
            .collect(),
        ..ReferenceStore::default()
    }
}

fn run(store: &ReferenceStore, text: &str, scratch_budget_bytes: usize) -> RunOutcome {
    let (saved, checked) = check(text);
    run_reference_query(
        store,
        &stamp(200),
        RunRequest {
            saved: &saved,
            checked: &checked,
            cursor: None,
            config: RunnerConfig {
                scratch_budget_bytes,
                ..RunnerConfig::default()
            },
            request_id: RequestId(1),
            cancel: &CancelHandle::default(),
        },
    )
    .expect("reference run")
}

/// Every live note has text, so this query keeps no binding from the
/// anti-join. The text relation it scans still copies every note body.
const ANTI_JOIN_ON_TEXT: &str = "return (?i) where item(?i), not text(?i, _).";

/// 4906663258: 64 notes of 16 KiB each make a 1 MiB text relation. Copying
/// it must count against a 64 KiB scratch budget, even though the join ends
/// up keeping no binding.
#[test]
fn large_text_relation_hits_scratch_limit_before_the_join_keeps_it() {
    let long_body = "y".repeat(16 * 1024);
    let store = store_with(64, |clock| format!("{clock}:{long_body}"));
    match run(&store, ANTI_JOIN_ON_TEXT, 64 * 1024) {
        RunOutcome::Incomplete(run) => assert_eq!(
            run.reason,
            IncompleteReason::LimitReached(Limit::ScratchSpace)
        ),
        RunOutcome::Complete(_) => {
            panic!("a 1 MiB text relation was copied inside a 64 KiB scratch budget")
        }
    }
}

/// The same query over short notes fits the same budget and finishes with
/// no rows.
#[test]
fn small_text_relation_still_completes() {
    let store = store_with(64, |clock| format!("Note {clock}"));
    let rows = run(&store, ANTI_JOIN_ON_TEXT, 64 * 1024)
        .authoritative_complete()
        .expect("short notes fit the budget")
        .rows()
        .to_vec();
    assert!(rows.is_empty());
}
