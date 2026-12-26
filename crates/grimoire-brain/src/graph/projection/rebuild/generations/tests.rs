//! Tests for cache folder safety, single ownership, health and read-only
//! opening of published generations (issue #291: MAJ-B-007, CR250-027,
//! CR250-028, CR250-029).

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use super::*;
use crate::graph::query::CancelHandle;

const LIBRARY: LibraryId = LibraryId(4242);

fn revision() -> Revision {
    Revision {
        library: LIBRARY,
        frontier: BTreeSet::new(),
        schema: GRAPH_PROJECTION_SCHEMA,
    }
}

/// Stage and activate an empty generation.
fn activate_empty<B: GenerationBackend>(manager: &GenerationManager<B>) -> GenerationRecord {
    let budget = SpaceBudget::default();
    let staged = manager
        .begin_staging(revision(), &budget, &OsSpaceChecker)
        .unwrap();
    manager
        .activate(
            staged,
            revision(),
            IndexStatus::Current,
            0,
            &budget,
            &OsSpaceChecker,
            false,
            false,
            manager.active_record().map(|r| r.generation),
            &CancelHandle::default(),
        )
        .unwrap()
}

/// An invented manuscript, with some names that look like the cache's own.
fn invented_manuscript(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let files: [(&str, &[u8]); 7] = [
        (
            "chapter-01.md",
            b"# The lighthouse\n\nIt was a dark and stormy night.\n",
        ),
        (
            "chapter-02.md",
            b"# The keeper\n\nShe counted the gulls twice.\n",
        ),
        ("ACTIVE.new", b"not a cache file"),
        ("gen-00000000000000000001.ref", b"looks like a generation"),
        (
            "gen-00000000000000000002.staging.ref",
            b"looks like staging",
        ),
        (
            "staging/gen-00000000000000000003.staging.ref",
            b"nested staging",
        ),
        (
            "generations/gen-00000000000000000004.ref",
            b"nested generation",
        ),
    ];
    let mut out = BTreeMap::new();
    for (name, bytes) in files {
        let path = dir.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, bytes).unwrap();
        out.insert(path, bytes.to_vec());
    }
    out
}

fn assert_untouched(files: &BTreeMap<PathBuf, Vec<u8>>) {
    for (path, bytes) in files {
        let found =
            fs::read(path).unwrap_or_else(|err| panic!("{} was removed: {err}", path.display()));
        assert_eq!(&found, bytes, "{} was changed", path.display());
    }
}

#[cfg(unix)]
#[test]
fn opening_refuses_linked_cache_folders_and_keeps_every_byte() {
    use std::os::unix::fs::symlink;

    for linked in ["graph-v1", "staging", "generations"] {
        let outside = tempfile::tempdir().unwrap();
        let manuscript = outside.path().join("manuscript");
        let files = invented_manuscript(&manuscript);

        let cache = tempfile::tempdir().unwrap();
        let graph = cache.path().join(GRAPH_CACHE_SUBDIR);
        let link = if linked == "graph-v1" {
            graph.clone()
        } else {
            fs::create_dir_all(&graph).unwrap();
            graph.join(linked)
        };
        symlink(&manuscript, &link).unwrap();

        let opened = GenerationManager::open(cache.path(), ReferenceBackend::new());
        assert!(
            opened.is_err(),
            "opening must refuse a linked `{linked}` folder"
        );
        assert_untouched(&files);
    }
}

#[test]
fn clean_up_keeps_files_the_cache_did_not_make() {
    let cache = tempfile::tempdir().unwrap();
    let manager = GenerationManager::open(cache.path(), ReferenceBackend::new()).unwrap();
    let staging = manager.staging_dir();
    let generations = manager.generations_dir();
    drop(manager);

    let keep = [
        staging.join("notes.txt"),
        staging.join("gen-1.staging.ref"),
        generations.join("README"),
        generations.join("gen-00000000000000000007.ref.bak"),
        generations.join("gen-0000000000000000000x.ref"),
    ];
    for path in &keep {
        fs::write(path, b"someone else's").unwrap();
    }
    let crashed = [
        staging.join("gen-00000000000000000005.staging.ref"),
        staging.join("gen-00000000000000000005.staging.ref.new"),
        staging.join("gen-00000000000000000006.staging.sqlite-wal"),
        generations.join("gen-00000000000000000005.ref"),
    ];
    for path in &crashed {
        fs::write(path, b"left by a crash").unwrap();
    }

    let manager = GenerationManager::open(cache.path(), ReferenceBackend::new()).unwrap();
    for path in &keep {
        assert!(path.exists(), "{} must be kept", path.display());
    }
    for path in &crashed {
        assert!(!path.exists(), "{} must be cleaned up", path.display());
    }
    // A new generation never reuses a number already on disk.
    let record = activate_empty(&manager);
    assert!(record.generation.0 > 6);
}

#[cfg(unix)]
#[test]
fn clean_up_never_follows_a_link_with_a_cache_name() {
    use std::os::unix::fs::symlink;

    let outside = tempfile::tempdir().unwrap();
    let target = outside.path().join("chapter-03.md");
    fs::write(&target, b"The tide came in at noon.").unwrap();

    let cache = tempfile::tempdir().unwrap();
    let manager = GenerationManager::open(cache.path(), ReferenceBackend::new()).unwrap();
    let staged_link = manager
        .staging_dir()
        .join("gen-00000000000000000009.staging.sqlite");
    let gen_link = manager
        .generations_dir()
        .join("gen-00000000000000000009.sqlite");
    drop(manager);
    symlink(&target, &staged_link).unwrap();
    symlink(&target, &gen_link).unwrap();

    let manager = GenerationManager::open(cache.path(), ReferenceBackend::new()).unwrap();
    assert_eq!(fs::read(&target).unwrap(), b"The tide came in at noon.");
    let record = activate_empty(&manager);
    assert!(record.generation.0 > 9);
    assert_eq!(fs::read(&target).unwrap(), b"The tide came in at noon.");
}

#[test]
fn active_names_with_path_parts_are_refused() {
    let outside = tempfile::tempdir().unwrap();
    let decoy = outside.path().join("chapter-04.md");
    fs::write(&decoy, b"Do not delete me.").unwrap();

    for filename in [
        "../../chapter-04.md".to_string(),
        decoy.display().to_string(),
        "gen-00000000000000000001.ref/../x".to_string(),
        "gen-00000000000000000002.ref".to_string(), // wrong number for generation 1
    ] {
        let cache = tempfile::tempdir().unwrap();
        let manager = GenerationManager::open(cache.path(), ReferenceBackend::new()).unwrap();
        let root = manager.graph_cache_dir().to_path_buf();
        drop(manager);
        let manifest = ActiveManifest {
            schema: MANIFEST_SCHEMA,
            active: GenerationRecord {
                generation: GenerationId(1),
                library: LIBRARY,
                schema: GRAPH_PROJECTION_SCHEMA,
                frontier: BTreeSet::new(),
                filename: filename.clone(),
                status: StoredIndexStatus::Current,
                journal_tail: 0,
            },
            previous: None,
        };
        write_checked(
            &root.join(ACTIVE_MANIFEST),
            &serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();

        let manager = GenerationManager::open(cache.path(), ReferenceBackend::new()).unwrap();
        assert_eq!(manager.active_record(), None, "{filename} must be refused");
        assert!(
            matches!(manager.health(None), CacheHealth::Corrupt(_)),
            "{filename} must read as corrupt"
        );
        activate_empty(&manager);
        assert_eq!(fs::read(&decoy).unwrap(), b"Do not delete me.");
    }
}

#[test]
fn a_second_manager_never_removes_the_first_ones_staging() {
    let cache = tempfile::tempdir().unwrap();
    let first = GenerationManager::open(cache.path(), ReferenceBackend::new()).unwrap();
    let staged = first
        .begin_staging(revision(), &SpaceBudget::default(), &OsSpaceChecker)
        .unwrap();
    assert!(staged.staging_path.exists());

    let second = GenerationManager::open(cache.path(), ReferenceBackend::new());
    assert!(
        matches!(second, Err(RebuildError::CacheBusy)),
        "a second manager must not take over a cache in use"
    );
    assert!(
        staged.staging_path.exists(),
        "the first manager's staging must stay"
    );

    // The first manager can still finish its work.
    let budget = SpaceBudget::default();
    first
        .activate(
            staged,
            revision(),
            IndexStatus::Current,
            0,
            &budget,
            &OsSpaceChecker,
            false,
            false,
            None,
            &CancelHandle::default(),
        )
        .unwrap();
    assert!(first.open_read().is_ok());
}

#[test]
fn files_left_by_a_crashed_owner_are_still_removed() {
    let cache = tempfile::tempdir().unwrap();
    let first = GenerationManager::open(cache.path(), ReferenceBackend::new()).unwrap();
    activate_empty(&first);
    let staging = first.staging_dir();
    // A crash leaves staging behind, and its lock goes with the program.
    let staged = first
        .begin_staging(revision(), &SpaceBudget::default(), &OsSpaceChecker)
        .unwrap();
    let left = staging.join(staged.staging_path.file_name().unwrap());
    let bytes = fs::read(&left).unwrap();
    drop(staged);
    drop(first);
    fs::write(&left, bytes).unwrap();
    assert_eq!(fs::read_dir(&staging).unwrap().count(), 1);

    let second = GenerationManager::open(cache.path(), ReferenceBackend::new()).unwrap();
    assert_eq!(fs::read_dir(&staging).unwrap().count(), 0);
    assert!(second.active_record().is_some());
}

#[test]
fn a_fresh_reference_backend_needs_a_rebuild() {
    let cache = tempfile::tempdir().unwrap();
    let first = GenerationManager::open(cache.path(), ReferenceBackend::new()).unwrap();
    activate_empty(&first);
    assert!(matches!(
        first.health(Some(LIBRARY)),
        CacheHealth::Healthy(_)
    ));
    drop(first);

    // The marker file is intact, but a new backend holds no data for it.
    let fresh = GenerationManager::open(cache.path(), ReferenceBackend::new()).unwrap();
    let health = fresh.health(Some(LIBRARY));
    assert!(
        matches!(health, CacheHealth::NeedsRebuild(_)),
        "got {health:?}"
    );
    assert!(fresh.open_read().is_err());
}

#[cfg(feature = "runtime")]
#[test]
fn reading_a_published_sqlite_generation_never_waits_for_a_writer() {
    let cache = tempfile::tempdir().unwrap();
    let manager = GenerationManager::open(cache.path(), SqliteBackend).unwrap();
    let record = activate_empty(&manager);
    let path = manager.generation_path(&record.filename);
    let before = fs::read(&path).unwrap();

    // Somebody else holds the write lock on the published file.
    let other = rusqlite::Connection::open(&path).unwrap();
    other.busy_timeout(std::time::Duration::ZERO).unwrap();
    other.execute_batch("BEGIN IMMEDIATE;").unwrap();

    let started = std::time::Instant::now();
    let read = manager
        .open_read()
        .expect("a read must not need the write lock");
    assert_eq!(read.stamp().revision, record.revision());
    assert!(matches!(
        manager.health(Some(LIBRARY)),
        CacheHealth::Healthy(_)
    ));
    assert!(started.elapsed() < std::time::Duration::from_secs(1));
    drop(read);
    other.execute_batch("ROLLBACK;").unwrap();
    drop(other);
    assert_eq!(fs::read(&path).unwrap(), before, "reading must not write");
}

#[cfg(feature = "runtime")]
#[test]
fn opening_a_sqlite_generation_checks_its_stamp() {
    let cache = tempfile::tempdir().unwrap();
    let manager = GenerationManager::open(cache.path(), SqliteBackend).unwrap();
    let record = activate_empty(&manager);
    let path = manager.generation_path(&record.filename);
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute(
        "UPDATE graph_stamp SET schema_version = schema_version + 1 WHERE singleton = 1",
        [],
    )
    .unwrap();
    drop(conn);
    assert!(manager.open_read().is_err());
    assert!(matches!(manager.health(None), CacheHealth::Corrupt(_)));
}

mod busy {
    //! One cache, two managers and a live reader, through a rebuild, a
    //! journal checkpoint and a failed activation.

    use std::collections::BTreeSet;
    use std::fs;
    use std::sync::Arc;

    use super::super::super::{BoundedRebuilder, RebuildConfig, RebuildPhase, StepOutcome};
    use super::super::*;
    use crate::graph::items::ItemStatus;
    use crate::graph::query::CancelHandle;
    use crate::loro_store::PagedLoroStore;
    use crate::model::{Change, Edit, NodeId, OpId, Place};
    use crate::storage::Journal;

    const DEVICE: u64 = 77;
    const LIBRARY: LibraryId = LibraryId(4243);

    fn op(clock: u64) -> OpId {
        OpId {
            clock,
            device: DEVICE,
        }
    }

    fn note(clock: u64) -> NodeId {
        NodeId::Note(op(clock))
    }

    fn append(journal: &mut Journal<PagedLoroStore>, clock: u64) {
        let dependencies: BTreeSet<OpId> = (clock > 1).then(|| op(clock - 1)).into_iter().collect();
        journal
            .append(Edit {
                id: op(clock),
                dependencies,
                change: Change::CreateWithText {
                    place: Place::default(),
                    text: format!("Invented note {clock}"),
                    tag: None,
                },
            })
            .unwrap();
    }

    fn config(fail: bool) -> RebuildConfig {
        RebuildConfig {
            batch_size: 2,
            default_library: LIBRARY,
            fail_activation_before_commit: fail,
            ..RebuildConfig::default()
        }
    }

    fn assert_busy(cache: &std::path::Path) {
        assert!(matches!(
            GenerationManager::open(cache, ReferenceBackend::new()),
            Err(RebuildError::CacheBusy)
        ));
    }

    #[test]
    fn two_managers_and_a_live_reader_through_rebuild_checkpoint_and_failure() {
        let journal_dir = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        let space: Arc<dyn SpaceChecker> = Arc::new(OsSpaceChecker);
        let cancel = CancelHandle::default();

        let mut journal = Journal::<PagedLoroStore>::open(journal_dir.path(), DEVICE).unwrap();
        for clock in 1..=6 {
            append(&mut journal, clock);
        }

        let first = GenerationManager::open(cache.path(), ReferenceBackend::new()).unwrap();
        let g1 = BoundedRebuilder::new(journal_dir.path(), &first, config(false), space.clone())
            .run_to_completion(&cancel)
            .unwrap()
            .record;
        let reader = first.open_read().unwrap();
        assert_eq!(reader.generation(), g1.generation);
        assert_eq!(reader.item(note(6)).unwrap().status, ItemStatus::Live);
        assert_busy(cache.path());

        // A rebuild with a checkpoint taken while it runs.
        for clock in 7..=9 {
            append(&mut journal, clock);
        }
        let mut rebuilder =
            BoundedRebuilder::new(journal_dir.path(), &first, config(false), space.clone());
        while rebuilder.phase() != RebuildPhase::StagingFacts {
            assert!(matches!(
                rebuilder.step(&cancel).unwrap(),
                StepOutcome::Progressed(_)
            ));
        }
        rebuilder.step(&cancel).unwrap();
        let staging_count = fs::read_dir(first.staging_dir()).unwrap().count();
        assert!(staging_count > 0);
        assert_busy(cache.path());
        assert_eq!(
            fs::read_dir(first.staging_dir()).unwrap().count(),
            staging_count,
            "the refused manager must not touch the first one's staging"
        );
        append(&mut journal, 10);
        journal.checkpoint().unwrap();
        let g2 = rebuilder.run_to_completion(&cancel).unwrap().record;
        assert!(g2.generation > g1.generation);
        assert_busy(cache.path());

        // The reader still reads its own generation.
        assert_eq!(reader.item(note(6)).unwrap().status, ItemStatus::Live);
        assert_eq!(reader.item(note(10)).unwrap().status, ItemStatus::Missing);
        assert!(first.generation_path(&g1.filename).exists());

        // A failed activation keeps everything as it was.
        append(&mut journal, 11);
        let failed = BoundedRebuilder::new(journal_dir.path(), &first, config(true), space.clone())
            .run_to_completion(&cancel);
        assert!(matches!(failed, Err(RebuildError::ActivationAborted(_))));
        assert_eq!(first.active_record().unwrap().generation, g2.generation);
        assert_eq!(fs::read_dir(first.staging_dir()).unwrap().count(), 0);
        assert_eq!(reader.item(note(6)).unwrap().status, ItemStatus::Live);
        assert_busy(cache.path());

        // The superseded generation goes when its last reader does.
        drop(reader);
        assert!(!first.generation_path(&g1.filename).exists());

        // Once the first manager is gone, the second one opens it.
        drop(first);
        drop(journal);
        let second = GenerationManager::open(cache.path(), ReferenceBackend::new()).unwrap();
        assert_eq!(second.active_record().unwrap().generation, g2.generation);
    }
}

#[test]
fn a_cache_deleted_while_the_app_runs_can_be_rebuilt() {
    let cache = tempfile::tempdir().unwrap();
    let manager = GenerationManager::open(cache.path(), ReferenceBackend::new()).unwrap();
    activate_empty(&manager);
    fs::remove_dir_all(manager.graph_cache_dir()).unwrap();
    assert!(matches!(manager.health(None), CacheHealth::Missing));
    activate_empty(&manager);
    assert!(manager.open_read().is_ok());
}

/// Every way a cache folder can go while a manager has it open.
#[test]
fn only_the_folders_that_are_gone_are_made_again() {
    for gone in ["", STAGING_DIR, GENERATIONS_DIR] {
        let cache = tempfile::tempdir().unwrap();
        let manager = GenerationManager::open(cache.path(), ReferenceBackend::new()).unwrap();
        let before = activate_empty(&manager);
        let reader = manager.open_read().unwrap();
        fs::remove_dir_all(manager.graph_cache_dir().join(gone)).unwrap();

        // Until something new is active, a generation whose file is still
        // there can be read, and one whose file is gone can't.
        let staged = manager
            .begin_staging(revision(), &SpaceBudget::default(), &OsSpaceChecker)
            .unwrap();
        assert_eq!(manager.open_read().is_ok(), gone == STAGING_DIR, "{gone:?}");
        drop(staged);

        let after = activate_empty(&manager);
        assert!(after.generation > before.generation, "{gone:?}");
        assert!(
            matches!(manager.health(None), CacheHealth::Healthy(_)),
            "{gone:?}"
        );

        // The old reader still reads, and leaves the new files alone.
        assert_eq!(reader.stamp().revision, before.revision());
        drop(reader);
        assert!(manager.open_read().is_ok(), "{gone:?}");
        assert!(!manager.generation_path(&before.filename).exists());

        // There is one owner, and it lets go.
        assert!(
            matches!(
                GenerationManager::open(cache.path(), ReferenceBackend::new()),
                Err(RebuildError::CacheBusy)
            ),
            "{gone:?}"
        );
        drop(manager);
        assert!(
            GenerationManager::open(cache.path(), ReferenceBackend::new()).is_ok(),
            "{gone:?}"
        );
    }
}

#[cfg(feature = "runtime")]
#[test]
fn a_sqlite_reader_outlives_a_deleted_cache() {
    let cache = tempfile::tempdir().unwrap();
    let manager = GenerationManager::open(cache.path(), SqliteBackend).unwrap();
    let before = activate_empty(&manager);
    let reader = manager.open_read().unwrap();
    fs::remove_dir_all(manager.graph_cache_dir()).unwrap();
    activate_empty(&manager);
    let missing = NodeId::Note(crate::model::OpId {
        clock: 1,
        device: 1,
    });
    assert_eq!(
        reader.item(missing).unwrap().status,
        crate::graph::items::ItemStatus::Missing
    );
    assert_eq!(reader.stamp().revision, before.revision());
    drop(reader);
    assert!(matches!(manager.health(None), CacheHealth::Healthy(_)));
    assert!(manager.open_read().is_ok());
}

#[cfg(target_os = "linux")]
#[test]
fn a_cache_made_again_by_somebody_else_is_not_taken_over() {
    let cache = tempfile::tempdir().unwrap();
    let first = GenerationManager::open(cache.path(), ReferenceBackend::new()).unwrap();
    activate_empty(&first);
    fs::remove_dir_all(first.graph_cache_dir()).unwrap();
    let second = GenerationManager::open(cache.path(), ReferenceBackend::new()).unwrap();
    activate_empty(&second);
    let theirs = activate_empty(&second);

    let refused = first.begin_staging(revision(), &SpaceBudget::default(), &OsSpaceChecker);
    assert!(matches!(refused, Err(RebuildError::CacheBusy)));
    assert!(second.open_read().is_ok());

    // Once they are done, the first one goes on after their numbers.
    drop(second);
    assert!(activate_empty(&first).generation > theirs.generation);
    assert!(first.open_read().is_ok());
}

#[cfg(unix)]
#[test]
fn a_cache_folder_replaced_by_a_link_is_refused() {
    for linked in ["", STAGING_DIR, GENERATIONS_DIR] {
        let outside = tempfile::tempdir().unwrap();
        let manuscript = outside.path().join("manuscript");
        let files = invented_manuscript(&manuscript);
        let cache = tempfile::tempdir().unwrap();
        let manager = GenerationManager::open(cache.path(), ReferenceBackend::new()).unwrap();
        activate_empty(&manager);
        // Without the trailing slash that joining "" would leave.
        let folder: PathBuf = manager
            .graph_cache_dir()
            .join(linked)
            .components()
            .collect();
        fs::remove_dir_all(&folder).unwrap();
        std::os::unix::fs::symlink(&manuscript, &folder).unwrap();

        let refused = manager.begin_staging(revision(), &SpaceBudget::default(), &OsSpaceChecker);
        assert!(
            matches!(refused, Err(RebuildError::UnsafeCacheFolder(_))),
            "{linked:?}"
        );
        assert_untouched(&files);
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_rebuild_in_a_folder_that_was_moved_away_is_not_published() {
    let cache = tempfile::tempdir().unwrap();
    let manager = GenerationManager::open(cache.path(), ReferenceBackend::new()).unwrap();
    let budget = SpaceBudget::default();
    let staged = manager
        .begin_staging(revision(), &budget, &OsSpaceChecker)
        .unwrap();
    fs::rename(manager.graph_cache_dir(), cache.path().join("moved")).unwrap();
    // Another rebuild makes the folder again.
    let current = activate_empty(&manager);

    let late = manager.activate(
        staged,
        revision(),
        IndexStatus::Current,
        0,
        &budget,
        &OsSpaceChecker,
        false,
        false,
        None,
        &CancelHandle::default(),
    );
    assert!(matches!(late, Err(RebuildError::ActivationAborted(_))));
    assert_eq!(manager.active_record(), Some(current));
    assert!(matches!(manager.health(None), CacheHealth::Healthy(_)));
}

#[test]
fn a_staged_generation_keeps_the_cache_folders_open() {
    let cache = tempfile::tempdir().unwrap();
    let manager = GenerationManager::open(cache.path(), ReferenceBackend::new()).unwrap();
    let staged = manager
        .begin_staging(revision(), &SpaceBudget::default(), &OsSpaceChecker)
        .unwrap();
    let staging = manager.staging_dir();
    drop(manager);
    assert!(staged.staging_path.exists());
    assert!(matches!(
        GenerationManager::open(cache.path(), ReferenceBackend::new()),
        Err(RebuildError::CacheBusy)
    ));
    drop(staged);
    assert_eq!(fs::read_dir(staging).unwrap().count(), 0);
    assert!(GenerationManager::open(cache.path(), ReferenceBackend::new()).is_ok());
}
