#![cfg(test)]
//! Round 127: scratch budget accounting for binding payloads and closure sets
//! (finding 4906663258 on Brain PR #250).

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use grimoire_brain::graph::items::ItemStatus;
use grimoire_brain::graph::projection::{IndexStatus, ReadStamp, Revision};
use grimoire_brain::graph::query::rules::{
    ReferenceAbort, ReferenceEvalOutcome, eval_reference_rules,
};
use grimoire_brain::graph::query::runner::{
    IncompleteReason, RequestId, RunOutcome, RunRequest, RunnerConfig, run_reference_query,
};
use grimoire_brain::graph::query::sql::ReferenceItem;
use grimoire_brain::graph::query::{
    CancelHandle, Cell, CheckedQuery, Limit, Limits, NameCatalog, QUERY_VERSION, QueryCompiler,
    QueryDefinition, ReferenceStore, SavedDefinition, StandardQueryCompiler, parse_and_bind,
};
use grimoire_brain::graph::taxonomy::TypeId;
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

fn notes(count: u64, body: impl Fn(u64) -> String) -> Vec<ReferenceItem> {
    (1..=count)
        .map(|clock| ReferenceItem {
            id: node(clock),
            body: body(clock),
            status: ItemStatus::Live,
        })
        .collect()
}

fn run(
    store: &ReferenceStore,
    clock: u64,
    saved: &SavedDefinition,
    checked: &CheckedQuery,
    scratch_budget_bytes: usize,
) -> RunOutcome {
    run_reference_query(
        store,
        &stamp(clock),
        RunRequest {
            saved,
            checked,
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

fn assert_scratch_limit(outcome: RunOutcome, message: &str) {
    match outcome {
        RunOutcome::Incomplete(run) => assert_eq!(
            run.reason,
            IncompleteReason::LimitReached(Limit::ScratchSpace)
        ),
        RunOutcome::Complete(_) => panic!("{message}"),
    }
}

const TEXT_JOIN_QUERY: &str = "return (?a) where item(?a), text(?a, ?ta), item(?b), text(?b, ?tb).";

/// 4906663258: 16 notes produce 256 intermediate join bindings. Under the old
/// fixed 64 + 4*48 = 256 B/binding charge, 256 bindings cost 64 KiB and fit
/// inside a 128 KiB scratch budget even though each binding clones two 4 KiB
/// note bodies (~2 MiB total). Charging real text payload size must trip the
/// scratch limit.
#[test]
fn long_text_join_hits_scratch_limit() {
    let long_body = "x".repeat(4096);
    let store = ReferenceStore {
        items: notes(16, |clock| format!("{clock}:{long_body}")),
        ..ReferenceStore::default()
    };
    let (saved, checked) = check(TEXT_JOIN_QUERY, &NameCatalog::new(), Limits::default());
    assert_scratch_limit(
        run(&store, 100, &saved, &checked, 128 * 1024),
        "256 bindings holding ~2 MiB of cloned note bodies fit a 128 KiB scratch budget",
    );
}

/// Companion to `long_text_join_hits_scratch_limit`: the same join query and
/// scratch budget over short notes still completes with all 16 items.
#[test]
fn short_text_join_completes_with_expected_rows() {
    let store = ReferenceStore {
        items: notes(16, |clock| format!("Note {clock}")),
        ..ReferenceStore::default()
    };
    let (saved, checked) = check(TEXT_JOIN_QUERY, &NameCatalog::new(), Limits::default());
    let rows = run(&store, 101, &saved, &checked, 128 * 1024)
        .authoritative_complete()
        .expect("short-note join completes")
        .rows()
        .to_vec();
    let mut expected: Vec<Vec<Cell>> = (1..=16)
        .map(|clock| vec![Cell::Item(node(clock))])
        .collect();
    expected.sort_by_key(|row| match row[0] {
        Cell::Item(id) => id.external_id(),
        _ => unreachable!(),
    });
    assert_eq!(rows, expected);
}

/// 4906663258: a 100-tag chain yields 5,050 transitive `tag_under` pairs
/// (~315 KiB at 64 B/pair). Building the closure against a 64 KiB scratch
/// budget must stop with `Limit::ScratchSpace` rather than completing.
#[test]
fn tag_closure_exceeding_scratch_budget_stops_with_scratch_limit() {
    let store = ReferenceStore {
        items: vec![ReferenceItem {
            id: node(1000),
            body: "Note".to_string(),
            status: ItemStatus::Live,
        }],
        tag_parents: (1..100).map(|i| (node(i), node(i + 1))).collect(),
        ..ReferenceStore::default()
    };
    let (saved, checked) = check(
        "return (?i) where item(?i).",
        &NameCatalog::new(),
        Limits::default(),
    );
    assert_scratch_limit(
        run(&store, 102, &saved, &checked, 64 * 1024),
        "5,050-pair tag closure fit a 64 KiB scratch budget",
    );
}

/// 4906663258: an effective-type closure larger than the scratch budget must
/// also stop with `Limit::ScratchSpace`.
#[test]
fn type_closure_exceeding_scratch_budget_stops_with_scratch_limit() {
    // 40 live items each directly typed at the leaf of a 40-deep type chain:
    // 1,600 effective (item, type) pairs (~115 KiB at 72 B/pair).
    let store = ReferenceStore {
        items: notes(40, |clock| format!("Note {clock}")),
        type_extends: (101..140)
            .map(|i| (TypeId::Item(node(i)), TypeId::Item(node(i + 1))))
            .collect(),
        direct_types: (1..=40)
            .map(|clock| (node(clock), TypeId::Item(node(101))))
            .collect(),
        ..ReferenceStore::default()
    };
    let (saved, checked) = check(
        "return (?i) where item(?i).",
        &NameCatalog::new(),
        Limits::default(),
    );
    assert_scratch_limit(
        run(&store, 103, &saved, &checked, 64 * 1024),
        "1,600-pair type closure fit a 64 KiB scratch budget",
    );
}

/// 4906663258: closure bytes are taken from the budget the rest of the run
/// gets. A 40-tag chain (~820 pairs, ~52 KiB) fits a 64 KiB budget on its
/// own, and a 16x16 item cross join (~256 bindings, ~41 KiB) fits 64 KiB on
/// its own, but together they pass 64 KiB and must stop with ScratchSpace.
#[test]
fn closure_charge_counts_against_remaining_run_budget() {
    let items = notes(16, |clock| format!("Note {clock}"));
    let store_with_tags = ReferenceStore {
        items: items.clone(),
        tag_parents: (1001..1040).map(|i| (node(i), node(i + 1))).collect(),
        ..ReferenceStore::default()
    };
    let store_without_tags = ReferenceStore {
        items,
        ..ReferenceStore::default()
    };
    let (saved, checked) = check(
        "return (?a) where item(?a), item(?b).",
        &NameCatalog::new(),
        Limits::default(),
    );

    // Without the tag closure, the join fits in 64 KiB.
    assert!(
        run(&store_without_tags, 104, &saved, &checked, 64 * 1024)
            .authoritative_complete()
            .is_some(),
        "16x16 item join should fit 64 KiB without tag closure"
    );

    // With the 40-tag chain, closure + join pass 64 KiB.
    assert_scratch_limit(
        run(&store_with_tags, 105, &saved, &checked, 64 * 1024),
        "tag closure (~52 KiB) + 16x16 join (~41 KiB) fit a 64 KiB scratch budget",
    );
}

/// 4906663258: a run cancelled while building a large tag closure must stop
/// promptly during closure construction rather than computing the entire
/// quadratic closure before checking the cancel handle.
#[test]
fn cancelled_run_stops_during_closure_building() {
    // A 2,000-tag chain has ~2,001,000 transitive pairs; computing it to
    // completion in debug builds takes well over a second.
    let store = ReferenceStore {
        items: vec![ReferenceItem {
            id: node(10_000),
            body: "Note".to_string(),
            status: ItemStatus::Live,
        }],
        tag_parents: (1..2_000).map(|i| (node(i), node(i + 1))).collect(),
        ..ReferenceStore::default()
    };
    let (_, checked) = check(
        "return (?i) where item(?i).",
        &NameCatalog::new(),
        Limits::default(),
    );
    let cancel = CancelHandle::default();
    let cancel_trigger = cancel.clone();
    let handle = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(20));
        cancel_trigger.cancel();
    });

    let started = Instant::now();
    let outcome = eval_reference_rules(
        &store,
        &checked,
        Limits::default(),
        usize::MAX,
        0,
        &cancel,
        Instant::now() + Duration::from_secs(30),
    )
    .expect("eval");
    let elapsed = started.elapsed();
    handle.join().expect("cancel thread");

    match outcome {
        ReferenceEvalOutcome::Incomplete {
            reason,
            scratch_bytes,
            ..
        } => {
            assert_eq!(reason, ReferenceAbort::Cancelled);
            assert!(
                elapsed < Duration::from_millis(500),
                "cancelled run took {elapsed:?} instead of stopping during closure building"
            );
            assert!(
                scratch_bytes < 2_001_000 * 64,
                "closure finished before cancellation took effect"
            );
        }
        ReferenceEvalOutcome::Complete { .. } => {
            panic!("cancelled run completed after {elapsed:?}")
        }
    }
}

#[cfg(feature = "runtime")]
mod sqlite_parity_r127 {
    use super::*;
    use grimoire_brain::graph::query::runner::{PinnedSqliteQueryDb, run_sqlite_query};
    use tempfile::TempDir;

    #[test]
    fn short_text_join_matches_sqlite_engine() {
        let store = ReferenceStore {
            items: notes(16, |clock| format!("Note {clock}")),
            ..ReferenceStore::default()
        };
        let (saved, checked) = check(TEXT_JOIN_QUERY, &NameCatalog::new(), Limits::default());
        let st = stamp(106);
        let config = RunnerConfig {
            scratch_budget_bytes: 128 * 1024,
            ..RunnerConfig::default()
        };
        let reference = run(&store, 106, &saved, &checked, 128 * 1024)
            .authoritative_complete()
            .expect("reference complete")
            .rows()
            .to_vec();

        let dir = TempDir::new().expect("tempdir");
        let db = PinnedSqliteQueryDb::create_from_reference(
            &dir.path().join("r127.sqlite"),
            &store,
            st.clone(),
        )
        .expect("sqlite db");
        let mut pinned = db.open_pinned_readonly().expect("pinned");
        let sqlite = run_sqlite_query(
            pinned.connection_mut(),
            &st,
            RunRequest {
                saved: &saved,
                checked: &checked,
                cursor: None,
                config,
                request_id: RequestId(2),
                cancel: &CancelHandle::default(),
            },
        )
        .expect("sqlite run")
        .authoritative_complete()
        .expect("sqlite complete")
        .rows()
        .to_vec();

        assert_eq!(reference, sqlite);
    }
}
