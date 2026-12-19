#![cfg(test)]
//! A note body larger than the scratch budget is refused before it is copied
//! (follow-up on finding 4906663258 on Brain PR #250).
//!
//! This binary holds one test, so the counting allocator below sees only the
//! allocations of that test's query run.

use std::alloc::{GlobalAlloc, Layout, System};
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use grimoire_brain::graph::items::ItemStatus;
use grimoire_brain::graph::projection::{IndexStatus, ReadStamp, Revision};
use grimoire_brain::graph::query::runner::{
    IncompleteReason, RequestId, RunOutcome, RunRequest, RunnerConfig, run_reference_query,
};
use grimoire_brain::graph::query::sql::ReferenceItem;
use grimoire_brain::graph::query::{
    CancelHandle, Limit, Limits, NameCatalog, QUERY_VERSION, QueryCompiler, QueryDefinition,
    ReferenceStore, SavedDefinition, StandardQueryCompiler, parse_and_bind,
};
use grimoire_brain::graph::{GraphOpId, LibraryId, OperationId};
use grimoire_brain::model::{NodeId, OpId};

/// Records the largest single allocation made while `TRACKING` is set.
struct LargestAllocation;

static TRACKING: AtomicBool = AtomicBool::new(false);
static LARGEST: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for LargestAllocation {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if TRACKING.load(Ordering::Relaxed) {
            LARGEST.fetch_max(layout.size(), Ordering::Relaxed);
        }
        // SAFETY: forwards the caller's layout to the system allocator.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: `ptr` came from `alloc` above with this layout.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if TRACKING.load(Ordering::Relaxed) {
            LARGEST.fetch_max(new_size, Ordering::Relaxed);
        }
        // SAFETY: forwards a block that `alloc` returned with this layout.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static ALLOCATOR: LargestAllocation = LargestAllocation;

const BODY_BYTES: usize = 8 * 1024 * 1024;
const SCRATCH_BYTES: usize = 64 * 1024;

/// One 8 MiB note against a 64 KiB scratch budget: the run stops with
/// ScratchSpace, and nothing near the size of the body is allocated while it
/// runs, so the body was never copied into the text relation.
#[test]
fn a_note_larger_than_the_budget_is_refused_before_it_is_copied() {
    let store = ReferenceStore {
        items: vec![ReferenceItem {
            id: NodeId::Note(OpId {
                clock: 1,
                device: 1,
            }),
            body: "z".repeat(BODY_BYTES),
            status: ItemStatus::Live,
        }],
        ..ReferenceStore::default()
    };
    let limits = Limits::default();
    let query = parse_and_bind(
        "return (?i) where item(?i), not text(?i, _).",
        &NameCatalog::new(),
        limits,
    )
    .expect("parse query");
    let saved = SavedDefinition {
        version: QUERY_VERSION,
        definition: QueryDefinition::Advanced(query),
    };
    let checked = StandardQueryCompiler
        .check(&saved, limits)
        .expect("check query");
    let stamp = ReadStamp {
        revision: Revision {
            library: LibraryId(7),
            frontier: BTreeSet::from([OperationId::Graph(GraphOpId {
                clock: 200,
                device: 1,
            })]),
            schema: 1,
        },
        status: IndexStatus::Current,
    };
    let cancel = CancelHandle::default();

    TRACKING.store(true, Ordering::SeqCst);
    let outcome = run_reference_query(
        &store,
        &stamp,
        RunRequest {
            saved: &saved,
            checked: &checked,
            cursor: None,
            config: RunnerConfig {
                scratch_budget_bytes: SCRATCH_BYTES,
                ..RunnerConfig::default()
            },
            request_id: RequestId(1),
            cancel: &cancel,
        },
    );
    TRACKING.store(false, Ordering::SeqCst);

    match outcome.expect("reference run") {
        RunOutcome::Incomplete(run) => assert_eq!(
            run.reason,
            IncompleteReason::LimitReached(Limit::ScratchSpace)
        ),
        RunOutcome::Complete(_) => panic!("an 8 MiB note fit a 64 KiB scratch budget"),
    }
    let largest = LARGEST.load(Ordering::SeqCst);
    assert!(
        largest < BODY_BYTES / 2,
        "the run allocated {largest} bytes at once, so it copied the 8 MiB body"
    );
}
