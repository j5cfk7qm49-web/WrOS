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

/// Two devices make type A extend B and B extend A at the same time. The cycle
/// check withholds one link, so the rebuilt index has to leave it out of
/// inheritance: an item typed A must not also count as B.
fn concurrent_type_cycle_journal(dir: &Path) -> grimoire_brain::graph::taxonomy::RelationId {
    use grimoire_brain::graph::publication::{Command, Domain, ENVELOPE_VERSION, Subchange};
    use grimoire_brain::graph::taxonomy::{
        Relation, RelationId, TAXONOMY_PAYLOAD_VERSION, TaxonomyCommand, TypeId,
    };
    use grimoire_brain::graph::{Creation, GraphOpId};

    let mut store = Store::open(dir, DEVICE).unwrap();
    let mut shared = Vec::new();
    for clock in 1..=3 {
        shared.push(store.append(note(clock)).unwrap());
    }
    let ty_a = TypeId::Item(node(1));
    let ty_b = TypeId::Item(node(2));
    let command = |id: GraphOpId, deps: BTreeSet<_>, relation: Relation| Command {
        version: ENVELOPE_VERSION,
        library: LIBRARY,
        id,
        dependencies: deps,
        changes: vec![
            Subchange::encode(
                Domain::Taxonomy,
                TAXONOMY_PAYLOAD_VERSION,
                &TaxonomyCommand::AddAssignment {
                    id: RelationId::Created(Creation {
                        operation: id,
                        slot: 0,
                    }),
                    relation,
                    observed: BTreeSet::new(),
                },
            )
            .unwrap(),
        ],
        legacy: Vec::new(),
    };
    let (typed, deps) = store.graph_history().unwrap().next_graph(DEVICE).unwrap();
    shared.push(
        store
            .append_graph(
                &command(
                    typed,
                    deps,
                    Relation::TypeMembership {
                        item: node(3),
                        member_of: ty_a,
                    },
                ),
                &[],
            )
            .unwrap(),
    );
    // A second device with the same history: both extensions are concurrent.
    let other_dir = tempfile::tempdir().unwrap();
    let mut other = Store::open(other_dir.path(), DEVICE + 1).unwrap();
    for bytes in &shared {
        other.import(bytes).unwrap();
    }
    let (ours, deps) = store.graph_history().unwrap().next_graph(DEVICE).unwrap();
    store
        .append_graph(
            &command(
                ours,
                deps,
                Relation::TypeExtension {
                    child: ty_a,
                    parent: ty_b,
                },
            ),
            &[],
        )
        .unwrap();
    let (theirs, deps) = other
        .graph_history()
        .unwrap()
        .next_graph(DEVICE + 1)
        .unwrap();
    assert_eq!(theirs.clock, ours.clock);
    let bytes = other
        .append_graph(
            &command(
                theirs,
                deps,
                Relation::TypeExtension {
                    child: ty_b,
                    parent: ty_a,
                },
            ),
            &[],
        )
        .unwrap();
    store.import(&bytes).unwrap();
    RelationId::Created(Creation {
        operation: ours,
        slot: 0,
    })
}

#[test]
fn a_withheld_type_extension_is_not_inherited_after_a_rebuild() {
    use grimoire_brain::graph::taxonomy::TypeId;

    let journal_dir = tempfile::tempdir().unwrap();
    let cache_dir = tempfile::tempdir().unwrap();
    concurrent_type_cycle_journal(journal_dir.path());
    let space: Arc<dyn SpaceChecker> = Arc::new(AmpleSpace);
    let manager = GenerationManager::open(cache_dir.path(), ReferenceBackend::new()).unwrap();
    BoundedRebuilder::new(journal_dir.path(), &manager, config(4), space)
        .run_to_completion(&CancelHandle::default())
        .unwrap();
    let read = manager.open_read().unwrap();
    // The later device's B -> A wins; A -> B is withheld, so A has no parent.
    assert_eq!(
        read.effective_types(node(3)).unwrap(),
        vec![TypeId::Item(node(1))]
    );
}

#[cfg(feature = "runtime")]
#[test]
fn a_withheld_type_extension_is_not_inherited_in_the_sqlite_index() {
    use grimoire_brain::graph::projection::rebuild::SqliteBackend;
    use grimoire_brain::graph::taxonomy::TypeId;

    let journal_dir = tempfile::tempdir().unwrap();
    let cache_dir = tempfile::tempdir().unwrap();
    concurrent_type_cycle_journal(journal_dir.path());
    let space: Arc<dyn SpaceChecker> = Arc::new(AmpleSpace);
    let manager = GenerationManager::open(cache_dir.path(), SqliteBackend).unwrap();
    BoundedRebuilder::new(journal_dir.path(), &manager, config(4), space)
        .run_to_completion(&CancelHandle::default())
        .unwrap();
    let read = manager.open_read().unwrap();
    assert_eq!(
        read.effective_types(node(3)).unwrap(),
        vec![TypeId::Item(node(1))]
    );
}

/// 4906658511: domain replay runs one domain per step, and a cancel between
/// those steps stops the rebuild before the next domain, with nothing
/// activated.
#[test]
fn domain_replay_takes_several_steps_and_stops_between_them_when_cancelled() {
    let journal_dir = tempfile::tempdir().unwrap();
    drop(seed(journal_dir.path(), 3));
    let space: Arc<dyn SpaceChecker> = Arc::new(AmpleSpace);

    let cache_dir = tempfile::tempdir().unwrap();
    let manager = GenerationManager::open(cache_dir.path(), ReferenceBackend::new()).unwrap();
    let mut rebuilder =
        BoundedRebuilder::new(journal_dir.path(), &manager, config(4), space.clone());
    step_until(&mut rebuilder, RebuildPhase::ReplayingDomains);
    let cancel = CancelHandle::default();
    let mut replay_steps = 0;
    while rebuilder.phase() == RebuildPhase::ReplayingDomains {
        match rebuilder.step(&cancel).unwrap() {
            StepOutcome::Progressed(progress) => {
                assert_eq!(progress.phase, RebuildPhase::ReplayingDomains);
                assert!(progress.units_processed <= 4);
            }
            StepOutcome::Completed(_) => panic!("finished during domain replay"),
        }
        replay_steps += 1;
    }
    // History and library check, snapshot, lift, items, edges, taxonomy, fields.
    assert!(
        replay_steps >= 6,
        "expected >= 6 replay steps, got {replay_steps}"
    );
    assert_eq!(rebuilder.phase(), RebuildPhase::StagingFacts);

    // At batch size 1, domain replay steps must grow with library size.
    let small_steps = {
        let cache_dir = tempfile::tempdir().unwrap();
        let manager = GenerationManager::open(cache_dir.path(), ReferenceBackend::new()).unwrap();
        let mut rebuilder =
            BoundedRebuilder::new(journal_dir.path(), &manager, config(1), space.clone());
        step_until(&mut rebuilder, RebuildPhase::ReplayingDomains);
        let mut steps = 0usize;
        while rebuilder.phase() == RebuildPhase::ReplayingDomains {
            match rebuilder.step(&cancel).unwrap() {
                StepOutcome::Progressed(p) => assert!(p.units_processed <= 1),
                StepOutcome::Completed(_) => panic!("finished during domain replay"),
            }
            steps += 1;
        }
        steps
    };
    let large_dir = tempfile::tempdir().unwrap();
    drop(seed(large_dir.path(), 15));
    let large_steps = {
        let cache_dir = tempfile::tempdir().unwrap();
        let manager = GenerationManager::open(cache_dir.path(), ReferenceBackend::new()).unwrap();
        let mut rebuilder =
            BoundedRebuilder::new(large_dir.path(), &manager, config(1), space.clone());
        step_until(&mut rebuilder, RebuildPhase::ReplayingDomains);
        let mut steps = 0usize;
        while rebuilder.phase() == RebuildPhase::ReplayingDomains {
            match rebuilder.step(&cancel).unwrap() {
                StepOutcome::Progressed(p) => assert!(p.units_processed <= 1),
                StepOutcome::Completed(_) => panic!("finished during domain replay"),
            }
            if steps == 0 {
                assert_eq!(
                    rebuilder.phase(),
                    RebuildPhase::ReplayingDomains,
                    "first batch-1 replay step must leave remaining replay work"
                );
            }
            steps += 1;
        }
        steps
    };
    assert!(
        large_steps >= small_steps + 12,
        "expected replay steps at batch 1 to grow by at least the 12 added items: small={small_steps}, large={large_steps}"
    );

    let cache_dir = tempfile::tempdir().unwrap();
    let manager = GenerationManager::open(cache_dir.path(), ReferenceBackend::new()).unwrap();
    let mut rebuilder = BoundedRebuilder::new(journal_dir.path(), &manager, config(4), space);
    step_until(&mut rebuilder, RebuildPhase::ReplayingDomains);
    for _ in 0..3 {
        rebuilder.step(&CancelHandle::default()).unwrap();
        assert_eq!(rebuilder.phase(), RebuildPhase::ReplayingDomains);
    }
    let cancel = CancelHandle::default();
    cancel.cancel();
    let err = rebuilder.step(&cancel).unwrap_err();
    assert!(matches!(err, RebuildError::Cancelled), "{err:?}");
    assert_eq!(rebuilder.phase(), RebuildPhase::Finished);
    assert!(manager.active_record().is_none());
}
