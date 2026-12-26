//! Rebuild tests for journals without a checkpoint manifest (CR250-032) and
//! for update files pruned by checkpoints after the rebuild pinned them
//! (CR250-033).

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

use super::super::{
    BoundedRebuilder, GenerationManager, OsSpaceChecker, RebuildConfig, RebuildError, RebuildPhase,
    ReferenceBackend, SpaceChecker, StepOutcome,
};
use crate::graph::LibraryId;
use crate::graph::items::ItemStatus;
use crate::graph::projection::ReadRevision;
use crate::graph::query::CancelHandle;
use crate::loro_store::{LoroStore, PagedLoroStore};
use crate::model::{Change, Edit, NodeId, OpId, Place};
use crate::replica::Replica;
use crate::storage::Journal;

const DEVICE: u64 = 91;
const LIBRARY: LibraryId = LibraryId(9191);

fn op(clock: u64) -> OpId {
    OpId {
        clock,
        device: DEVICE,
    }
}

fn note(clock: u64) -> NodeId {
    NodeId::Note(op(clock))
}

fn append<S: Replica>(journal: &mut Journal<S>, clock: u64) {
    let dependencies: BTreeSet<OpId> = (clock > 1).then(|| op(clock - 1)).into_iter().collect();
    journal
        .append(Edit {
            id: op(clock),
            dependencies,
            change: Change::CreateWithText {
                place: Place::default(),
                text: format!("Invented line {clock}"),
                tag: None,
            },
        })
        .unwrap();
}

fn config(batch_size: usize) -> RebuildConfig {
    RebuildConfig {
        batch_size,
        default_library: LIBRARY,
        ..RebuildConfig::default()
    }
}

fn space() -> Arc<dyn SpaceChecker> {
    Arc::new(OsSpaceChecker)
}

fn rebuild_and_check(journal_dir: &Path, notes: std::ops::RangeInclusive<u64>) {
    let cache = tempfile::tempdir().unwrap();
    let manager = GenerationManager::open(cache.path(), ReferenceBackend::new()).unwrap();
    BoundedRebuilder::new(journal_dir, &manager, config(3), space())
        .run_to_completion(&CancelHandle::default())
        .unwrap();
    let read = manager.open_read().unwrap();
    for clock in notes {
        let found = read.item(note(clock)).unwrap();
        assert_eq!(found.status, ItemStatus::Live, "note {clock}");
        assert_eq!(
            found.item.unwrap().body,
            format!("Invented line {clock}"),
            "note {clock}"
        );
    }
}

#[test]
fn an_unpaged_journal_before_its_first_checkpoint_is_rebuilt() {
    let journal_dir = tempfile::tempdir().unwrap();
    let mut journal = Journal::<LoroStore>::open(journal_dir.path(), DEVICE).unwrap();
    for clock in 1..=4 {
        append(&mut journal, clock);
    }
    drop(journal);
    assert!(!journal_dir.path().join(super::CURRENT).exists());
    rebuild_and_check(journal_dir.path(), 1..=4);
}

#[test]
fn a_paged_journal_before_its_first_checkpoint_is_still_rebuilt() {
    let journal_dir = tempfile::tempdir().unwrap();
    let mut journal = Journal::<PagedLoroStore>::open(journal_dir.path(), DEVICE).unwrap();
    for clock in 1..=4 {
        append(&mut journal, clock);
    }
    drop(journal);
    assert!(!journal_dir.path().join(super::CURRENT).exists());
    rebuild_and_check(journal_dir.path(), 1..=4);
}

#[test]
fn an_unpaged_journal_with_a_checkpoint_is_still_rebuilt() {
    let journal_dir = tempfile::tempdir().unwrap();
    let mut journal = Journal::<LoroStore>::open(journal_dir.path(), DEVICE).unwrap();
    for clock in 1..=3 {
        append(&mut journal, clock);
    }
    journal.checkpoint().unwrap();
    append(&mut journal, 4);
    drop(journal);
    rebuild_and_check(journal_dir.path(), 1..=4);
}

/// Open descriptors in this process on `.update` files under `journal_dir`,
/// including ones whose file was deleted after it was opened.
#[cfg(target_os = "linux")]
fn held_update_files(journal_dir: &Path) -> usize {
    let prefix = journal_dir.to_string_lossy().into_owned();
    std::fs::read_dir("/proc/self/fd")
        .unwrap()
        .filter_map(|entry| std::fs::read_link(entry.ok()?.path()).ok())
        .filter(|target| {
            let target = target.to_string_lossy();
            target.starts_with(&prefix) && target.contains(".update")
        })
        .count()
}

/// Step until at least one pinned update was replayed and more remain.
fn pin_and_read_one(rebuilder: &mut BoundedRebuilder<'_, ReferenceBackend>, cancel: &CancelHandle) {
    while rebuilder.phase() != RebuildPhase::LoadingUpdates {
        assert!(matches!(
            rebuilder.step(cancel).unwrap(),
            StepOutcome::Progressed(_)
        ));
    }
    assert!(matches!(
        rebuilder.step(cancel).unwrap(),
        StepOutcome::Progressed(_)
    ));
    assert_eq!(rebuilder.phase(), RebuildPhase::LoadingUpdates);
}

#[test]
fn updates_pruned_by_two_checkpoints_after_pinning_are_still_replayed() {
    let journal_dir = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let mut journal = Journal::<PagedLoroStore>::open(journal_dir.path(), DEVICE).unwrap();
    for clock in 1..=6 {
        append(&mut journal, clock);
    }

    let manager = GenerationManager::open(cache.path(), ReferenceBackend::new()).unwrap();
    let cancel = CancelHandle::default();
    let mut rebuilder = BoundedRebuilder::new(journal_dir.path(), &manager, config(1), space());
    pin_and_read_one(&mut rebuilder, &cancel);

    // Two checkpoints: the second prunes every update the rebuild pinned.
    append(&mut journal, 7);
    journal.checkpoint().unwrap();
    append(&mut journal, 8);
    journal.checkpoint().unwrap();
    let left = std::fs::read_dir(journal_dir.path().join(super::JOURNAL_DIR))
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().ends_with(".update"))
        .count();
    assert!(
        left <= 1,
        "the checkpoints must have pruned the pinned updates"
    );

    let report = rebuilder.run_to_completion(&cancel).unwrap();
    assert!(report.record.journal_tail >= 8);
    let read = manager.open_read().unwrap();
    for clock in 1..=8 {
        assert_eq!(
            read.item(note(clock)).unwrap().status,
            ItemStatus::Live,
            "note {clock}"
        );
    }
    drop(read);
    #[cfg(target_os = "linux")]
    assert_eq!(held_update_files(journal_dir.path()), 0);
}

/// An update file is open only while it is being read, never between steps,
/// so the number of updates a rebuild can take has nothing to do with how many
/// files a program may have open.
#[cfg(target_os = "linux")]
#[test]
fn a_rebuild_holds_no_update_files_between_steps() {
    let journal_dir = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let mut journal = Journal::<PagedLoroStore>::open(journal_dir.path(), DEVICE).unwrap();
    for clock in 1..=6 {
        append(&mut journal, clock);
    }

    let manager = GenerationManager::open(cache.path(), ReferenceBackend::new()).unwrap();
    let cancel = CancelHandle::default();
    let mut rebuilder = BoundedRebuilder::new(journal_dir.path(), &manager, config(1), space());
    pin_and_read_one(&mut rebuilder, &cancel);
    assert_eq!(held_update_files(journal_dir.path()), 0);

    // Saves that arrive meanwhile come in through the catch-up scan.
    for clock in 7..=9 {
        append(&mut journal, clock);
    }
    let report = loop {
        let outcome = rebuilder.step(&cancel).unwrap();
        assert_eq!(
            held_update_files(journal_dir.path()),
            0,
            "in {:?}",
            rebuilder.phase()
        );
        if let StepOutcome::Completed(report) = outcome {
            break report;
        }
    };
    assert_eq!(report.catch_up_rounds, 1);
    assert_eq!(report.record.journal_tail, 9);
}

#[test]
fn a_rebuild_whose_updates_keep_being_pruned_gives_up() {
    let journal_dir = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let mut journal = Journal::<PagedLoroStore>::open(journal_dir.path(), DEVICE).unwrap();
    let mut clock = 0;
    let mut save = |journal: &mut Journal<PagedLoroStore>, count: u64| {
        for _ in 0..count {
            clock += 1;
            append(journal, clock);
        }
    };
    save(&mut journal, 3);

    let manager = GenerationManager::open(cache.path(), ReferenceBackend::new()).unwrap();
    let cancel = CancelHandle::default();
    let mut limited = config(1);
    limited.catch_up_rounds = 2;
    let mut rebuilder = BoundedRebuilder::new(journal_dir.path(), &manager, limited, space());
    let mut pins = 0;
    let err = loop {
        if rebuilder.phase() == RebuildPhase::PinJournal {
            pins += 1;
            assert!(pins <= 3, "two rounds are two new tries");
            rebuilder.step(&cancel).unwrap();
            assert_eq!(rebuilder.phase(), RebuildPhase::LoadingUpdates);
            // The second checkpoint prunes everything that was just pinned.
            journal.checkpoint().unwrap();
            save(&mut journal, 1);
            journal.checkpoint().unwrap();
            save(&mut journal, 2);
        }
        if let Err(err) = rebuilder.step(&cancel) {
            break err;
        }
    };
    assert_eq!(pins, 3);
    assert!(
        matches!(&err, RebuildError::Journal(message) if message.contains("was removed")),
        "got {err:?}"
    );
    assert_eq!(manager.active_record(), None);

    // Left in peace, the next rebuild has everything.
    drop(rebuilder);
    drop(journal);
    rebuild_and_check(journal_dir.path(), 1..=12);
}

#[test]
fn a_library_with_more_updates_than_open_files_is_rebuilt() {
    let journal_dir = tempfile::tempdir().unwrap();
    let mut journal = Journal::<PagedLoroStore>::open(journal_dir.path(), DEVICE).unwrap();
    for clock in 1..=1100 {
        append(&mut journal, clock);
    }
    drop(journal);
    rebuild_and_check(journal_dir.path(), 1..=1100);
}
