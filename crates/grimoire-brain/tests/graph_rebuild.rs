#![cfg(test)]

//! Integration tests for Brain session 7: bounded history replay, domain
//! payload version checks, unknown envelope carrying, atomic cache generation
//! activation, reader pinning, and recovery from cache loss, concurrent saves,
//! mid-rebuild restarts, and low disk space.

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use grimoire_brain::graph::edges::{
    Direction, EDGE_PAYLOAD_VERSION, EdgeCommand, EdgeId, EdgeKind,
};
use grimoire_brain::graph::items::{
    ItemStatus, OrderKey, Parent, Placement, PlacementCommand, PlacementId, Position,
};
use grimoire_brain::graph::projection::rebuild::{
    BoundedRebuilder, CacheHealth, GenerationManager, RebuildConfig, RebuildError, RebuildPhase,
    ReferenceBackend, SpaceBudget, SpaceChecker, StepOutcome,
};
use grimoire_brain::graph::projection::{IndexStatus, ReadRevision};
use grimoire_brain::graph::publication::{
    Command, Domain, ENVELOPE_VERSION, GraphError, Subchange,
};
use grimoire_brain::graph::query::CancelHandle;
use grimoire_brain::graph::{Creation, LibraryId, Lifecycle};
use grimoire_brain::loro_store::PagedLoroStore;
use grimoire_brain::model::{Change, Edit, NodeId, OpId, Place};
use grimoire_brain::replica::StoreError;
use grimoire_brain::storage::{Journal, StorageError};
use loro::{ExportMode, LoroDoc};
use sha2::{Digest, Sha256};

type Store = Journal<PagedLoroStore>;

const DEVICE: u64 = 42;
const LIBRARY: LibraryId = LibraryId(707);

struct MockSpaceChecker {
    available: Arc<AtomicU64>,
}

impl MockSpaceChecker {
    fn new(bytes: u64) -> (Arc<Self>, Arc<AtomicU64>) {
        let available = Arc::new(AtomicU64::new(bytes));
        (
            Arc::new(Self {
                available: Arc::clone(&available),
            }),
            available,
        )
    }
}

impl SpaceChecker for MockSpaceChecker {
    fn available_bytes(&self, _path: &Path) -> io::Result<u64> {
        Ok(self.available.load(Ordering::SeqCst))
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

fn create_note(clock: u64, deps: BTreeSet<OpId>, text: &str) -> Edit {
    Edit {
        id: op(clock),
        dependencies: deps,
        change: Change::CreateWithText {
            place: Place::default(),
            text: text.to_string(),
            tag: None,
        },
    }
}

fn seed_journal(dir: &Path, count: u64) -> Store {
    let mut store = Store::open(dir, DEVICE).unwrap();
    let mut prev: Option<OpId> = None;
    for clock in 1..=count {
        let deps = prev.into_iter().collect();
        let edit = create_note(clock, deps, &format!("Note {clock}"));
        prev = Some(edit.id);
        store.append(edit).unwrap();
    }
    store
}

fn default_config(batch_size: usize) -> RebuildConfig {
    RebuildConfig {
        batch_size,
        default_library: LIBRARY,
        ..RebuildConfig::default()
    }
}

#[test]
fn cache_loss_leaves_journal_intact_and_rebuilds_cleanly() {
    let journal_dir = tempfile::tempdir().unwrap();
    let cache_dir = tempfile::tempdir().unwrap();
    let legacy_live = cache_dir.path().join("live.sqlite");
    fs::write(&legacy_live, b"legacy-v1-must-stay-untouched").unwrap();

    let mut store = seed_journal(journal_dir.path(), 10);
    // Also append a graph command so the library ID is recorded in Loro.
    let history = store.graph_history().unwrap();
    let (cmd_id, deps) = history.next_graph(DEVICE).unwrap();
    let edge_id = EdgeId::Created(Creation {
        operation: cmd_id,
        slot: 0,
    });
    let edge_cmd = EdgeCommand::CreateEdge {
        id: edge_id,
        from: node(1),
        to: node(2),
        kind: EdgeKind::Plain,
        details: Some("supports".into()),
    };
    let cmd = Command {
        version: ENVELOPE_VERSION,
        library: LIBRARY,
        id: cmd_id,
        dependencies: deps,
        changes: vec![Subchange::encode(Domain::Edges, EDGE_PAYLOAD_VERSION, &edge_cmd).unwrap()],
        legacy: Vec::new(),
    };
    store.append_graph(&cmd, &[]).unwrap();
    let expected_tips = store.graph_history().unwrap().tips().clone();
    drop(store);

    let (space, _) = MockSpaceChecker::new(512 * 1024 * 1024);
    let backend = ReferenceBackend::new();
    let manager = GenerationManager::open(cache_dir.path(), backend.clone()).unwrap();
    assert_eq!(manager.health(Some(LIBRARY)), CacheHealth::Missing);

    let mut rebuilder = BoundedRebuilder::new(
        journal_dir.path(),
        &manager,
        default_config(4),
        space.clone(),
    );
    let report = rebuilder
        .run_to_completion(&CancelHandle::default())
        .unwrap();
    assert_eq!(report.record.library, LIBRARY);
    assert_eq!(report.record.frontier, expected_tips);

    // 1. Complete cache loss: delete `<cache_root>/graph-v1/`.
    fs::remove_dir_all(manager.graph_cache_dir()).unwrap();
    assert_eq!(manager.health(Some(LIBRARY)), CacheHealth::Missing);

    // Journal is completely intact and readable.
    let reopened_journal = Store::open(journal_dir.path(), DEVICE).unwrap();
    assert_eq!(
        reopened_journal.graph_history().unwrap().tips(),
        &expected_tips
    );
    drop(reopened_journal);

    // Rebuild from the intact journal into a fresh GenerationManager.
    let recovered = GenerationManager::open(cache_dir.path(), ReferenceBackend::new()).unwrap();
    let mut rebuilder = BoundedRebuilder::new(
        journal_dir.path(),
        &recovered,
        default_config(4),
        space.clone(),
    );
    let rebuilt = rebuilder
        .run_to_completion(&CancelHandle::default())
        .unwrap();
    assert_eq!(rebuilt.record.frontier, expected_tips);

    let read = recovered.open_read().unwrap();
    assert_eq!(read.stamp().revision.library, LIBRARY);
    assert_eq!(read.stamp().status, IndexStatus::Current);
    assert_eq!(read.item(node(1)).unwrap().status, ItemStatus::Live);
    assert_eq!(
        read.item(node(1)).unwrap().item.as_ref().unwrap().body,
        "Note 1"
    );
    let edges = read
        .connections(node(1), Direction::Outgoing, None, 10)
        .unwrap();
    assert_eq!(edges.rows.len(), 1);
    assert_eq!(edges.rows[0].edge.id, edge_id);

    // 2. Corrupt ACTIVE manifest -> detected as Corrupt, journal intact, rebuild recovers.
    fs::write(recovered.graph_cache_dir().join("ACTIVE"), b"corrupt-bytes").unwrap();
    assert!(matches!(
        recovered.health(Some(LIBRARY)),
        CacheHealth::Corrupt(_)
    ));
    let mut rebuilder =
        BoundedRebuilder::new(journal_dir.path(), &recovered, default_config(4), space);
    let after_corrupt = rebuilder
        .run_to_completion(&CancelHandle::default())
        .unwrap();
    assert_eq!(after_corrupt.record.frontier, expected_tips);
    assert!(matches!(
        recovered.health(Some(LIBRARY)),
        CacheHealth::Healthy(_)
    ));

    // Legacy v1 cache file was never touched.
    assert_eq!(
        fs::read(&legacy_live).unwrap(),
        b"legacy-v1-must-stay-untouched"
    );
}

#[test]
fn concurrent_rebuild_and_save_keeps_journal_intact_and_catches_up() {
    let journal_dir = tempfile::tempdir().unwrap();
    let cache_dir = tempfile::tempdir().unwrap();

    // Keep the live writer open (holding writer.lock) throughout the rebuild!
    let mut writer = seed_journal(journal_dir.path(), 12);

    let (space, _) = MockSpaceChecker::new(512 * 1024 * 1024);
    let backend = ReferenceBackend::new();
    let manager = GenerationManager::open(cache_dir.path(), backend).unwrap();

    // Build an initial active generation G1 so we also prove G1 stays readable
    // during the concurrent rebuild.
    let mut initial = BoundedRebuilder::new(
        journal_dir.path(),
        &manager,
        default_config(4),
        space.clone(),
    );
    let g1 = initial.run_to_completion(&CancelHandle::default()).unwrap();
    let pinned_g1 = manager.open_read().unwrap();
    assert_eq!(pinned_g1.generation(), g1.record.generation);

    // Start a second rebuild while the writer concurrently saves new notes.
    let mut rebuilder =
        BoundedRebuilder::new(journal_dir.path(), &manager, default_config(4), space);
    let cancel = CancelHandle::default();

    // Step past PinJournal and into LoadingUpdates / ScanningLegacyPages.
    let first_step = rebuilder.step(&cancel).unwrap();
    assert!(matches!(first_step, StepOutcome::Progressed(_)));
    let second_step = rebuilder.step(&cancel).unwrap();
    assert!(matches!(second_step, StepOutcome::Progressed(_)));

    // Concurrent saves while rebuild is mid-flight!
    let mut prev = op(12);
    for clock in 13..=16 {
        let edit = create_note(clock, [prev].into(), &format!("Concurrent note {clock}"));
        prev = edit.id;
        writer.append(edit).unwrap();
    }

    // Prior generation G1 still sees the original 12 notes and no partial state.
    assert_eq!(pinned_g1.item(node(12)).unwrap().status, ItemStatus::Live);
    assert_eq!(
        pinned_g1.item(node(16)).unwrap().status,
        ItemStatus::Missing
    );

    // Finish the rebuild: it catches up with clocks 13..=16 before activating G2.
    let report = rebuilder.run_to_completion(&cancel).unwrap();
    assert!(report.catch_up_rounds >= 1);
    assert_eq!(
        report.record.status,
        grimoire_brain::graph::projection::rebuild::StoredIndexStatus::Current
    );
    assert_eq!(
        &report.record.frontier,
        writer.graph_history().unwrap().tips()
    );

    // New readers immediately see the concurrent saves in G2.
    let read_g2 = manager.open_read().unwrap();
    assert_ne!(read_g2.generation(), pinned_g1.generation());
    assert_eq!(read_g2.item(node(16)).unwrap().status, ItemStatus::Live);
    assert_eq!(
        read_g2.item(node(16)).unwrap().item.as_ref().unwrap().body,
        "Concurrent note 16"
    );

    // Old reader pinned to G1 STILL reads G1 cleanly without interference.
    assert_eq!(
        pinned_g1.item(node(16)).unwrap().status,
        ItemStatus::Missing
    );
    assert_eq!(pinned_g1.item(node(12)).unwrap().status, ItemStatus::Live);
}

#[test]
fn restart_mid_rebuild_cleans_staging_and_preserves_prior_generation() {
    let journal_dir = tempfile::tempdir().unwrap();
    let cache_dir = tempfile::tempdir().unwrap();

    let mut store = seed_journal(journal_dir.path(), 8);
    let (space, _) = MockSpaceChecker::new(512 * 1024 * 1024);
    let backend = ReferenceBackend::new();
    let manager = GenerationManager::open(cache_dir.path(), backend.clone()).unwrap();

    // Activate generation 1.
    let g1 = BoundedRebuilder::new(
        journal_dir.path(),
        &manager,
        default_config(4),
        space.clone(),
    )
    .run_to_completion(&CancelHandle::default())
    .unwrap();
    assert_eq!(g1.record.generation.0, 1);

    // Append more edits to the journal.
    let edit9 = create_note(9, [op(8)].into(), "Note 9 after G1");
    store.append(edit9).unwrap();
    let expected_after = store.graph_history().unwrap().tips().clone();
    drop(store);

    // Begin a rebuild, step until StagingFacts has created staging files, then
    // simulate an abrupt crash by writing stray crash artifacts and dropping
    // both the rebuilder and manager without activating.
    let mut rebuilder = BoundedRebuilder::new(
        journal_dir.path(),
        &manager,
        default_config(2),
        space.clone(),
    );
    let cancel = CancelHandle::default();
    while rebuilder.phase() != RebuildPhase::StagingFacts {
        assert!(matches!(
            rebuilder.step(&cancel).unwrap(),
            StepOutcome::Progressed(_)
        ));
    }
    // Step once inside StagingFacts so staging file is populated.
    assert!(matches!(
        rebuilder.step(&cancel).unwrap(),
        StepOutcome::Progressed(_)
    ));

    // Simulate crash leftovers that Drop wouldn't have cleaned in a power cut:
    // a stray `ACTIVE.new`, a partial staging file, and an orphaned gen file.
    let active_new = manager.graph_cache_dir().join("ACTIVE.new");
    let staging_leftover = manager
        .staging_dir()
        .join("gen-00000000000000000002.staging.ref");
    let orphan_gen = manager
        .generations_dir()
        .join("gen-00000000000000000002.ref");
    drop(rebuilder);
    drop(manager);
    fs::write(&active_new, b"half-written").unwrap();
    fs::write(&staging_leftover, b"partial-staging").unwrap();
    fs::write(&orphan_gen, b"orphaned-gen").unwrap();
    assert!(
        staging_leftover.exists(),
        "leftover staging file must exist immediately before restart"
    );

    // Restart: reopen GenerationManager.
    let restarted = GenerationManager::open(cache_dir.path(), backend).unwrap();
    // Stray crash artifacts are cleaned up.
    assert!(!restarted.graph_cache_dir().join("ACTIVE.new").exists());
    assert_eq!(fs::read_dir(restarted.staging_dir()).unwrap().count(), 0);
    assert!(
        !restarted
            .generations_dir()
            .join("gen-00000000000000000002.ref")
            .exists()
    );

    // Prior generation G1 is still active and readable!
    assert_eq!(
        restarted.active_record().unwrap().generation,
        g1.record.generation
    );
    let read_g1 = restarted.open_read().unwrap();
    assert_eq!(read_g1.item(node(8)).unwrap().status, ItemStatus::Live);
    assert_eq!(read_g1.item(node(9)).unwrap().status, ItemStatus::Missing);
    drop(read_g1);

    // Journal is completely intact, and a retry rebuild activates cleanly.
    let retry = BoundedRebuilder::new(journal_dir.path(), &restarted, default_config(4), space)
        .run_to_completion(&CancelHandle::default())
        .unwrap();
    assert_eq!(retry.record.frontier, expected_after);
    let read_new = restarted.open_read().unwrap();
    assert_eq!(read_new.item(node(9)).unwrap().status, ItemStatus::Live);
}

#[test]
fn low_space_before_and_during_rebuild_leaves_journal_and_prior_generation_intact() {
    let journal_dir = tempfile::tempdir().unwrap();
    let cache_dir = tempfile::tempdir().unwrap();

    let mut store = seed_journal(journal_dir.path(), 10);
    let (space, available) = MockSpaceChecker::new(512 * 1024 * 1024);
    let backend = ReferenceBackend::new();
    let manager = GenerationManager::open(cache_dir.path(), backend).unwrap();

    // Activate initial generation G1.
    let g1 = BoundedRebuilder::new(
        journal_dir.path(),
        &manager,
        default_config(4),
        space.clone(),
    )
    .run_to_completion(&CancelHandle::default())
    .unwrap();

    // Add more edits to trigger a second rebuild.
    store
        .append(create_note(11, [op(10)].into(), "Note 11"))
        .unwrap();
    let expected_tips = store.graph_history().unwrap().tips().clone();
    drop(store);

    // Case 1: Low space BEFORE staging starts.
    available.store(1024, Ordering::SeqCst);
    let mut low_before = BoundedRebuilder::new(
        journal_dir.path(),
        &manager,
        default_config(4),
        space.clone(),
    );
    let err = low_before
        .run_to_completion(&CancelHandle::default())
        .unwrap_err();
    assert!(matches!(err, RebuildError::LowSpace { .. }));
    assert_eq!(fs::read_dir(manager.staging_dir()).unwrap().count(), 0);
    assert_eq!(
        manager.active_record().unwrap().generation,
        g1.record.generation
    );

    // Case 2: Space drops mid-rebuild during StagingFacts.
    available.store(512 * 1024 * 1024, Ordering::SeqCst);
    let mut low_mid = BoundedRebuilder::new(
        journal_dir.path(),
        &manager,
        default_config(2),
        space.clone(),
    );
    let cancel = CancelHandle::default();
    while low_mid.phase() != RebuildPhase::StagingFacts {
        assert!(matches!(
            low_mid.step(&cancel).unwrap(),
            StepOutcome::Progressed(_)
        ));
    }
    // Stage one batch, then drop free space below threshold.
    assert!(matches!(
        low_mid.step(&cancel).unwrap(),
        StepOutcome::Progressed(_)
    ));
    available.store(512, Ordering::SeqCst);
    let err = low_mid.run_to_completion(&cancel).unwrap_err();
    assert!(matches!(err, RebuildError::LowSpace { .. }));
    assert_eq!(fs::read_dir(manager.staging_dir()).unwrap().count(), 0);

    // Prior generation G1 is still readable and active.
    let read_g1 = manager.open_read().unwrap();
    assert_eq!(read_g1.generation(), g1.record.generation);
    assert_eq!(read_g1.item(node(10)).unwrap().status, ItemStatus::Live);
    assert_eq!(read_g1.item(node(11)).unwrap().status, ItemStatus::Missing);
    drop(read_g1);

    // Case 3: Staging budget cap exceeded.
    available.store(512 * 1024 * 1024, Ordering::SeqCst);
    let mut tiny_budget_cfg = default_config(4);
    tiny_budget_cfg.space_budget = SpaceBudget {
        min_free_bytes: 1024,
        max_staging_bytes: 512,
    };
    let err = BoundedRebuilder::new(journal_dir.path(), &manager, tiny_budget_cfg, space.clone())
        .run_to_completion(&cancel)
        .unwrap_err();
    assert!(matches!(err, RebuildError::StagingBudgetExceeded { .. }));
    assert_eq!(fs::read_dir(manager.staging_dir()).unwrap().count(), 0);

    // Case 4: Space recovers -> rebuild succeeds and journal is completely intact.
    let recovered = BoundedRebuilder::new(journal_dir.path(), &manager, default_config(4), space)
        .run_to_completion(&cancel)
        .unwrap();
    assert_eq!(recovered.record.frontier, expected_tips);
    let read_new = manager.open_read().unwrap();
    assert_eq!(read_new.item(node(11)).unwrap().status, ItemStatus::Live);
}

#[test]
fn large_rebuild_yields_regularly_with_strictly_bounded_steps() {
    let journal_dir = tempfile::tempdir().unwrap();
    let cache_dir = tempfile::tempdir().unwrap();

    // Representative large journal: 500 notes so every phase spans many steps.
    const NOTE_COUNT: u64 = 500;
    const BATCH_SIZE: usize = 32;
    let store = seed_journal(journal_dir.path(), NOTE_COUNT);
    let expected_tips = store.graph_history().unwrap().tips().clone();
    drop(store);

    let (space, _) = MockSpaceChecker::new(512 * 1024 * 1024);
    let manager = GenerationManager::open(cache_dir.path(), ReferenceBackend::new()).unwrap();
    let mut rebuilder = BoundedRebuilder::new(
        journal_dir.path(),
        &manager,
        default_config(BATCH_SIZE),
        space,
    );
    let cancel = CancelHandle::default();

    let mut steps = 0usize;
    let mut max_units = 0usize;
    let mut saw_loading = 0usize;
    let mut saw_scanning = 0usize;
    let mut saw_staging = 0usize;
    let mut input_loop_ticks = 0usize;

    let report = loop {
        // Simulated input loop tick between bounded rebuild steps.
        input_loop_ticks += 1;
        match rebuilder.step(&cancel).unwrap() {
            StepOutcome::Progressed(progress) => {
                steps += 1;
                assert!(
                    progress.units_processed <= BATCH_SIZE,
                    "step {steps} in {:?} processed {} units > batch_size {BATCH_SIZE}",
                    progress.phase,
                    progress.units_processed
                );
                max_units = max_units.max(progress.units_processed);
                match progress.phase {
                    RebuildPhase::LoadingUpdates => saw_loading += 1,
                    RebuildPhase::ScanningLegacyPages => saw_scanning += 1,
                    RebuildPhase::StagingFacts => saw_staging += 1,
                    _ => {}
                }
            }
            StepOutcome::Completed(report) => break report,
        }
    };

    // Each major phase yielded multiple times so the input loop ran freely.
    assert!(
        saw_loading >= 15,
        "expected >=15 loading steps, got {saw_loading}"
    );
    assert!(
        saw_scanning >= 15,
        "expected >=15 scanning steps, got {saw_scanning}"
    );
    assert!(
        saw_staging >= 30,
        "expected >=30 staging steps, got {saw_staging}"
    );
    assert!(steps >= 60);
    assert_eq!(input_loop_ticks, steps + 1);
    assert!(max_units <= BATCH_SIZE);
    assert_eq!(report.record.frontier, expected_tips);
    assert_eq!(report.legacy_edits_scanned, NOTE_COUNT as usize);

    // Verify full data fidelity in the activated generation.
    let read = manager.open_read().unwrap();
    assert_eq!(read.item(node(1)).unwrap().status, ItemStatus::Live);
    assert_eq!(
        read.item(node(NOTE_COUNT)).unwrap().status,
        ItemStatus::Live
    );
    assert_eq!(
        read.item(node(NOTE_COUNT))
            .unwrap()
            .item
            .as_ref()
            .unwrap()
            .body,
        format!("Note {NOTE_COUNT}")
    );
}

#[test]
fn activation_is_all_or_nothing_and_retires_prior_generation_after_readers_drop() {
    let journal_dir = tempfile::tempdir().unwrap();
    let cache_dir = tempfile::tempdir().unwrap();

    let mut store = seed_journal(journal_dir.path(), 5);
    let (space, _) = MockSpaceChecker::new(512 * 1024 * 1024);
    let manager = GenerationManager::open(cache_dir.path(), ReferenceBackend::new()).unwrap();

    // Activate G1.
    let g1 = BoundedRebuilder::new(
        journal_dir.path(),
        &manager,
        default_config(4),
        space.clone(),
    )
    .run_to_completion(&CancelHandle::default())
    .unwrap();
    let g1_path = manager.generation_path(&g1.record.filename);
    assert!(g1_path.is_file());

    // Pin a reader on G1.
    let reader_g1 = manager.open_read().unwrap();
    assert_eq!(manager.active_reader_count(g1.record.generation), 1);

    // Append new edits.
    store
        .append(create_note(6, [op(5)].into(), "Note 6"))
        .unwrap();
    drop(store);

    // 1. Injected failure right before atomic ACTIVE commit -> all-or-nothing!
    let mut fail_cfg = default_config(4);
    fail_cfg.fail_activation_before_commit = true;
    let err = BoundedRebuilder::new(journal_dir.path(), &manager, fail_cfg, space.clone())
        .run_to_completion(&CancelHandle::default())
        .unwrap_err();
    assert!(matches!(err, RebuildError::ActivationAborted(_)));
    assert_eq!(
        manager.active_record().unwrap().generation,
        g1.record.generation
    );
    let still_g1 = manager.open_read().unwrap();
    assert_eq!(still_g1.generation(), g1.record.generation);
    assert_eq!(still_g1.item(node(6)).unwrap().status, ItemStatus::Missing);
    drop(still_g1);

    // 2. Normal activation of G2 while reader_g1 is still alive!
    let g2 = BoundedRebuilder::new(journal_dir.path(), &manager, default_config(4), space)
        .run_to_completion(&CancelHandle::default())
        .unwrap();
    assert!(g2.record.generation > g1.record.generation);

    // New readers see G2.
    let reader_g2 = manager.open_read().unwrap();
    assert_eq!(reader_g2.generation(), g2.record.generation);
    assert_eq!(reader_g2.item(node(6)).unwrap().status, ItemStatus::Live);

    // Pinned G1 reader still sees G1, and G1's file has NOT been deleted yet!
    assert_eq!(reader_g1.item(node(5)).unwrap().status, ItemStatus::Live);
    assert_eq!(reader_g1.item(node(6)).unwrap().status, ItemStatus::Missing);
    assert!(g1_path.is_file());

    // Dropping the last G1 reader automatically retires G1's files from disk.
    drop(reader_g1);
    assert!(!g1_path.exists());
    assert!(manager.generation_path(&g2.record.filename).is_file());
}

#[test]
fn unsupported_domain_payload_version_rejected_before_applying_revision() {
    let journal_dir = tempfile::tempdir().unwrap();
    let cache_dir = tempfile::tempdir().unwrap();

    let mut store = seed_journal(journal_dir.path(), 3);
    let (space, _) = MockSpaceChecker::new(512 * 1024 * 1024);
    let manager = GenerationManager::open(cache_dir.path(), ReferenceBackend::new()).unwrap();

    // Activate initial valid G1.
    let g1 = BoundedRebuilder::new(
        journal_dir.path(),
        &manager,
        default_config(4),
        space.clone(),
    )
    .run_to_completion(&CancelHandle::default())
    .unwrap();

    // Append a graph command carrying an unsupported Domain::Edges payload version (99).
    let history = store.graph_history().unwrap();
    let (cmd_id, deps) = history.next_graph(DEVICE).unwrap();
    let future_cmd = Command {
        version: ENVELOPE_VERSION,
        library: LIBRARY,
        id: cmd_id,
        dependencies: deps,
        changes: vec![Subchange {
            domain: Domain::Edges,
            version: 99,
            payload: serde_json::json!({"future_field": true}),
        }],
        legacy: Vec::new(),
    };
    store.append_graph(&future_cmd, &[]).unwrap();
    drop(store);

    let err = BoundedRebuilder::new(journal_dir.path(), &manager, default_config(4), space)
        .run_to_completion(&CancelHandle::default())
        .unwrap_err();
    assert!(matches!(
        err,
        RebuildError::UnsupportedPayload {
            command,
            domain: Domain::Edges,
            version: 99,
            supported: EDGE_PAYLOAD_VERSION,
        } if command == cmd_id
    ));

    // Prior generation G1 remains active and readable, staging is clean, and
    // journal still holds the command untouched.
    assert_eq!(
        manager.active_record().unwrap().generation,
        g1.record.generation
    );
    assert_eq!(fs::read_dir(manager.staging_dir()).unwrap().count(), 0);
    let reopened = Store::open(journal_dir.path(), DEVICE).unwrap();
    assert!(
        reopened
            .graph_history()
            .unwrap()
            .commands
            .contains_key(&cmd_id)
    );
}

#[test]
fn unknown_graph_envelope_is_carried_and_reported_at_activation_never_dropped() {
    let journal_dir = tempfile::tempdir().unwrap();
    let cache_dir = tempfile::tempdir().unwrap();

    let mut store = seed_journal(journal_dir.path(), 4);
    let (space, _) = MockSpaceChecker::new(512 * 1024 * 1024);
    let manager = GenerationManager::open(cache_dir.path(), ReferenceBackend::new()).unwrap();

    // Activate initial valid G1.
    let g1 = BoundedRebuilder::new(
        journal_dir.path(),
        &manager,
        default_config(4),
        space.clone(),
    )
    .run_to_completion(&CancelHandle::default())
    .unwrap();

    // Import a future graph envelope (version 82) into brain-graph-commands-v1
    // and checkpoint the journal so it must survive both journal & checkpoint.
    let raw_record = r#"{"version":82,"replacement":"future format"}"#;
    let key = format!("{:x}", Sha256::digest(raw_record.as_bytes()));
    let future_doc = LoroDoc::new();
    future_doc
        .get_map("brain-graph-commands-v1")
        .insert(&key, raw_record)
        .unwrap();
    store
        .import(&future_doc.export(ExportMode::all_updates()).unwrap())
        .unwrap();
    store.checkpoint().unwrap();
    drop(store);

    // Step the rebuilder: unknown envelope is carried during scanning and
    // reported at activation, never dropped.
    let mut rebuilder =
        BoundedRebuilder::new(journal_dir.path(), &manager, default_config(4), space);
    let cancel = CancelHandle::default();
    let mut saw_activating_phase = false;
    let err = loop {
        if rebuilder.phase() == RebuildPhase::Activating {
            saw_activating_phase = true;
            // Carried before activation!
            assert_eq!(rebuilder.unknown_envelopes().len(), 1);
            assert_eq!(rebuilder.unknown_envelopes()[0].version, 82);
            assert_eq!(rebuilder.unknown_envelopes()[0].raw_json, raw_record);
        }
        match rebuilder.step(&cancel) {
            Ok(StepOutcome::Progressed(_)) => {}
            Ok(StepOutcome::Completed(_)) => {
                panic!("activation must report unknown graph envelope instead of succeeding");
            }
            Err(err) => break err,
        }
    };
    assert!(saw_activating_phase);
    match err {
        RebuildError::UnknownEnvelopes { envelopes, .. } => {
            assert_eq!(envelopes.len(), 1);
            assert_eq!(envelopes[0].key, key);
            assert_eq!(envelopes[0].version, 82);
            assert_eq!(envelopes[0].raw_json, raw_record);
        }
        other => panic!("expected UnknownEnvelopes, got {other:?}"),
    }

    // Prior generation G1 remains active and readable, staging is clean.
    assert_eq!(
        manager.active_record().unwrap().generation,
        g1.record.generation
    );
    assert_eq!(fs::read_dir(manager.staging_dir()).unwrap().count(), 0);

    // The journal still carries the unknown envelope untouched (never dropped).
    let reopened = Store::open(journal_dir.path(), DEVICE).unwrap();
    assert!(matches!(
        reopened.graph_history(),
        Err(StorageError::Store(StoreError::Graph(
            GraphError::UnsupportedEnvelope(82)
        )))
    ));
}

#[test]
fn cancellation_mid_rebuild_cleans_staging_and_preserves_prior_generation() {
    let journal_dir = tempfile::tempdir().unwrap();
    let cache_dir = tempfile::tempdir().unwrap();

    let mut store = seed_journal(journal_dir.path(), 10);
    let (space, _) = MockSpaceChecker::new(512 * 1024 * 1024);
    let manager = GenerationManager::open(cache_dir.path(), ReferenceBackend::new()).unwrap();

    let g1 = BoundedRebuilder::new(
        journal_dir.path(),
        &manager,
        default_config(4),
        space.clone(),
    )
    .run_to_completion(&CancelHandle::default())
    .unwrap();

    store
        .append(create_note(11, [op(10)].into(), "Note 11"))
        .unwrap();
    drop(store);

    let cancel = CancelHandle::default();
    let mut rebuilder =
        BoundedRebuilder::new(journal_dir.path(), &manager, default_config(2), space);
    while rebuilder.phase() != RebuildPhase::StagingFacts {
        assert!(matches!(
            rebuilder.step(&cancel).unwrap(),
            StepOutcome::Progressed(_)
        ));
    }
    cancel.clone().cancel();
    let err = rebuilder.step(&cancel).unwrap_err();
    assert!(matches!(err, RebuildError::Cancelled));
    assert_eq!(fs::read_dir(manager.staging_dir()).unwrap().count(), 0);
    assert_eq!(
        manager.active_record().unwrap().generation,
        g1.record.generation
    );
}

#[test]
fn graph_placement_commands_rebuild_into_projection_with_shared_children() {
    let journal_dir = tempfile::tempdir().unwrap();
    let cache_dir = tempfile::tempdir().unwrap();

    let mut store = seed_journal(journal_dir.path(), 3);
    let history = store.graph_history().unwrap();
    let (cmd_id, deps) = history.next_graph(DEVICE).unwrap();
    let extra_placement_id = PlacementId::Created(Creation {
        operation: cmd_id,
        slot: 0,
    });
    let place_cmd = PlacementCommand::Place(Placement {
        id: extra_placement_id,
        child: node(2),
        position: Position {
            parent: Parent::Item(node(1)),
            after: None,
            order: OrderKey(vec![1]),
        },
        lifecycle: Lifecycle::Live,
    });
    let cmd = Command {
        version: ENVELOPE_VERSION,
        library: LIBRARY,
        id: cmd_id,
        dependencies: deps,
        changes: vec![Subchange::encode(Domain::Items, 1, &place_cmd).unwrap()],
        legacy: Vec::new(),
    };
    store.append_graph(&cmd, &[]).unwrap();
    drop(store);

    let (space, _) = MockSpaceChecker::new(512 * 1024 * 1024);
    let manager = GenerationManager::open(cache_dir.path(), ReferenceBackend::new()).unwrap();
    let report = BoundedRebuilder::new(journal_dir.path(), &manager, default_config(4), space)
        .run_to_completion(&CancelHandle::default())
        .unwrap();
    assert_eq!(report.graph_commands_scanned, 1);

    let read = manager.open_read().unwrap();
    let children = read.children(Parent::Item(node(1)), None, 10).unwrap();
    assert_eq!(children.rows.len(), 1);
    assert_eq!(children.rows[0].id, extra_placement_id);
    assert_eq!(children.rows[0].child, node(2));

    let root_children = read.children(Parent::Root, None, 10).unwrap();
    assert!(
        root_children
            .rows
            .iter()
            .any(|p| p.id == PlacementId::Legacy(node(2)) && p.child == node(2)),
        "note 2 must keep its original root placement: {:?}",
        root_children.rows
    );
}

#[cfg(feature = "runtime")]
mod sqlite_rebuild_tests {
    use super::*;
    use grimoire_brain::graph::projection::rebuild::SqliteBackend;

    #[test]
    fn sqlite_generation_activation_pinning_and_restart_recovery() {
        let journal_dir = tempfile::tempdir().unwrap();
        let cache_dir = tempfile::tempdir().unwrap();

        let mut store = seed_journal(journal_dir.path(), 6);
        let (space, _) = MockSpaceChecker::new(512 * 1024 * 1024);
        let manager = GenerationManager::open(cache_dir.path(), SqliteBackend).unwrap();

        let g1 = BoundedRebuilder::new(
            journal_dir.path(),
            &manager,
            default_config(3),
            space.clone(),
        )
        .run_to_completion(&CancelHandle::default())
        .unwrap();
        let g1_path = manager.generation_path(&g1.record.filename);
        assert!(g1_path.is_file());

        // Pin a real SQLite WAL snapshot reader on G1.
        let read_g1 = manager.open_read().unwrap();
        assert_eq!(read_g1.item(node(6)).unwrap().status, ItemStatus::Live);

        // Append note 7 and activate G2 while read_g1 stays open.
        store
            .append(create_note(7, [op(6)].into(), "Note 7"))
            .unwrap();
        drop(store);

        let g2 = BoundedRebuilder::new(journal_dir.path(), &manager, default_config(3), space)
            .run_to_completion(&CancelHandle::default())
            .unwrap();
        assert!(g2.record.generation > g1.record.generation);

        let read_g2 = manager.open_read().unwrap();
        assert_eq!(read_g2.item(node(7)).unwrap().status, ItemStatus::Live);
        assert_eq!(read_g1.item(node(7)).unwrap().status, ItemStatus::Missing);
        assert!(g1_path.is_file());

        drop(read_g1);
        assert!(!g1_path.exists());
        drop(read_g2);
        drop(manager);

        // Cold restart with a brand-new GenerationManager<SqliteBackend> reads G2 directly from disk.
        let reopened = GenerationManager::open(cache_dir.path(), SqliteBackend).unwrap();
        assert!(matches!(
            reopened.health(Some(LIBRARY)),
            CacheHealth::Healthy(_)
        ));
        let after_restart = reopened.open_read().unwrap();
        assert_eq!(
            after_restart.item(node(7)).unwrap().status,
            ItemStatus::Live
        );
    }
}
