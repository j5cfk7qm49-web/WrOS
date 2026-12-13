#![cfg(test)]
//! Round 113: CodeRabbit Major findings on cache rebuild and activation
//! (PR #250).

use std::collections::BTreeSet;
use std::io;
use std::path::Path;
use std::sync::Arc;

use grimoire_brain::graph::LibraryId;
use grimoire_brain::graph::items::ItemStatus;
use grimoire_brain::graph::projection::ReadRevision;
use grimoire_brain::graph::projection::rebuild::{
    BoundedRebuilder, CacheHealth, GenerationManager, RebuildConfig, RebuildError, RebuildPhase,
    ReferenceBackend, SpaceChecker, StepOutcome, StoredIndexStatus,
};
use grimoire_brain::graph::query::CancelHandle;
use grimoire_brain::loro_store::PagedLoroStore;
use grimoire_brain::model::{Change, Edit, NodeId, OpId, Place};
use grimoire_brain::storage::Journal;

type Store = Journal<PagedLoroStore>;

const DEVICE: u64 = 42;
const LIBRARY: LibraryId = LibraryId(707);

struct AmpleSpace;

impl SpaceChecker for AmpleSpace {
    fn available_bytes(&self, _path: &Path) -> io::Result<u64> {
        Ok(512 * 1024 * 1024)
    }
}

fn op(clock: u64) -> OpId {
    OpId {
        clock,
        device: DEVICE,
    }
}

fn node(clock: u64) -> NodeId {
    NodeId::Note(op(clock))
}

fn note(clock: u64) -> Edit {
    Edit {
        id: op(clock),
        dependencies: if clock > 1 {
            [op(clock - 1)].into()
        } else {
            BTreeSet::new()
        },
        change: Change::CreateWithText {
            place: Place::default(),
            text: format!("Note {clock}"),
            tag: None,
        },
    }
}

fn seed(dir: &Path, count: u64) -> Store {
    let mut store = Store::open(dir, DEVICE).unwrap();
    for clock in 1..=count {
        store.append(note(clock)).unwrap();
    }
    store
}

fn config(batch_size: usize) -> RebuildConfig {
    RebuildConfig {
        batch_size,
        default_library: LIBRARY,
        ..RebuildConfig::default()
    }
}

fn step_until(rebuilder: &mut BoundedRebuilder<'_, ReferenceBackend>, phase: RebuildPhase) {
    let cancel = CancelHandle::default();
    while rebuilder.phase() != phase {
        match rebuilder.step(&cancel).unwrap() {
            StepOutcome::Progressed(_) => {}
            StepOutcome::Completed(_) => panic!("finished before {phase:?}"),
        }
    }
}

/// 4906663229: when `ACTIVE` is renamed into place but syncing its directory
/// fails, the generation `ACTIVE` names must stay, and a reopened manager must
/// still open the cache.
#[test]
fn a_failed_directory_sync_after_the_active_rename_keeps_the_named_generation() {
    let journal_dir = tempfile::tempdir().unwrap();
    let cache_dir = tempfile::tempdir().unwrap();
    let mut store = seed(journal_dir.path(), 3);
    let space: Arc<dyn SpaceChecker> = Arc::new(AmpleSpace);
    // The reference backend keeps generations in memory; a clone shares them.
    let backend = ReferenceBackend::new();
    let manager = GenerationManager::open(cache_dir.path(), backend.clone()).unwrap();
    let g1 = BoundedRebuilder::new(journal_dir.path(), &manager, config(4), space.clone())
        .run_to_completion(&CancelHandle::default())
        .unwrap();

    store.append(note(4)).unwrap();
    drop(store);

    let mut failing = config(4);
    failing.fail_activation_manifest_sync = true;
    let err = BoundedRebuilder::new(journal_dir.path(), &manager, failing, space)
        .run_to_completion(&CancelHandle::default())
        .unwrap_err();
    assert!(matches!(err, RebuildError::Io(_)), "{err:?}");

    // `ACTIVE` names the new generation, and its file is still there.
    let CacheHealth::Healthy(active) = manager.health(Some(LIBRARY)) else {
        panic!("cache unhealthy: {:?}", manager.health(Some(LIBRARY)));
    };
    assert!(active.generation > g1.record.generation);
    assert!(manager.generation_path(&active.filename).is_file());
    // The running manager agrees with `ACTIVE`.
    assert_eq!(
        manager.active_record().unwrap().generation,
        active.generation
    );
    let read = manager.open_read().unwrap();
    assert_eq!(read.item(node(4)).unwrap().status, ItemStatus::Live);
    drop(read);
    drop(manager);

    // A reopened manager follows `ACTIVE` and opens the cache.
    let reopened = GenerationManager::open(cache_dir.path(), backend).unwrap();
    let read = reopened.open_read().unwrap();
    assert_eq!(read.generation(), active.generation);
    assert_eq!(read.item(node(4)).unwrap().status, ItemStatus::Live);
}

/// 4906675950: a note saved during the rebuild and then folded into a
/// checkpoint (its update file pruned) must still reach a cache marked
/// `Current`.
#[test]
fn checkpointed_saves_during_a_rebuild_are_caught_up() {
    let journal_dir = tempfile::tempdir().unwrap();
    let cache_dir = tempfile::tempdir().unwrap();
    let mut writer = seed(journal_dir.path(), 5);
    let space: Arc<dyn SpaceChecker> = Arc::new(AmpleSpace);
    let manager = GenerationManager::open(cache_dir.path(), ReferenceBackend::new()).unwrap();

    let mut rebuilder = BoundedRebuilder::new(journal_dir.path(), &manager, config(4), space);
    step_until(&mut rebuilder, RebuildPhase::ScanningLegacyPages);

    // A save, then two checkpoints: the second prunes the save's update file.
    writer.append(note(6)).unwrap();
    writer.checkpoint().unwrap();
    writer.checkpoint().unwrap();

    let report = rebuilder
        .run_to_completion(&CancelHandle::default())
        .unwrap();
    let read = manager.open_read().unwrap();
    let saved = read.item(node(6)).unwrap().status == ItemStatus::Live;
    assert!(
        saved || report.record.status == StoredIndexStatus::Updating,
        "the cache omits note 6 but is marked {:?}",
        report.record.status
    );
    assert!(saved, "note 6 should be caught up");
    assert_eq!(report.record.status, StoredIndexStatus::Current);
}

/// 4906675955: a save that lands after the catch-up check and before
/// activation must not leave a cache that omits it marked `Current`.
#[test]
fn a_save_between_the_catch_up_check_and_activation_is_not_reported_current() {
    let journal_dir = tempfile::tempdir().unwrap();
    let cache_dir = tempfile::tempdir().unwrap();
    let mut writer = seed(journal_dir.path(), 5);
    let space: Arc<dyn SpaceChecker> = Arc::new(AmpleSpace);
    let manager = GenerationManager::open(cache_dir.path(), ReferenceBackend::new()).unwrap();

    let mut rebuilder =
        BoundedRebuilder::new(journal_dir.path(), &manager, config(4), space.clone());
    step_until(&mut rebuilder, RebuildPhase::Activating);
    writer.append(note(6)).unwrap();
    let report = rebuilder
        .run_to_completion(&CancelHandle::default())
        .unwrap();
    let read = manager.open_read().unwrap();
    assert_eq!(read.item(node(6)).unwrap().status, ItemStatus::Live);
    assert_eq!(report.record.status, StoredIndexStatus::Current);
    drop(read);

    // With no catch-up rounds left, the cache is published as `Updating`.
    let mut no_rounds = config(4);
    no_rounds.catch_up_rounds = 0;
    let mut rebuilder = BoundedRebuilder::new(journal_dir.path(), &manager, no_rounds, space);
    step_until(&mut rebuilder, RebuildPhase::Activating);
    writer.append(note(7)).unwrap();
    let report = rebuilder
        .run_to_completion(&CancelHandle::default())
        .unwrap();
    let read = manager.open_read().unwrap();
    assert_eq!(read.item(node(7)).unwrap().status, ItemStatus::Missing);
    assert_eq!(report.record.status, StoredIndexStatus::Updating);
}
