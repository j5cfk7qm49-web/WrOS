#![cfg(test)]
//! Round 114: CodeRabbit Major findings on PR #250 for WrOS bundles.

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::json;
use sha2::{Digest, Sha256};

use grimoire_brain::graph::LibraryId;
use grimoire_brain::graph::bundle::{
    BundleError, ExportOptions, ImportCandidate, ImportOutcome, RestoreOptions,
    checkpoint_receipt_sha256, export_library_dir, pin_replica, pin_store_dir,
    plan_isolated_restore, restore_bundle_isolated, validate_and_classify_import, validate_bundle,
};
use grimoire_brain::graph::publication::{
    Command, Domain, ENVELOPE_VERSION, GraphError, History, Subchange,
};
use grimoire_brain::library::{Bibliography, Edition, Media, MediaKind};
use grimoire_brain::loro_store::PagedLoroStore;
use grimoire_brain::model::{Change, Edit, OpId, Place};
use grimoire_brain::replica::{Checkpoint, Replica};
use grimoire_brain::storage::Journal;

type Store = Journal<PagedLoroStore>;

const DEVICE_A: u64 = 401;
const DEVICE_B: u64 = 402;
const LIBRARY_ID: LibraryId = LibraryId(114_114);

fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn op(device: u64, clock: u64) -> OpId {
    OpId { clock, device }
}

fn note_edit(history: &History, device: u64, text: &str) -> Edit {
    let (id, dependencies) = history.next_legacy(device).unwrap();
    Edit {
        id,
        dependencies,
        change: Change::CreateWithText {
            place: Place::default(),
            text: text.to_owned(),
            tag: None,
        },
    }
}

/// A graph command whose envelope is valid (version 1) but whose Items
/// subchange is a payload version this build does not understand.
fn future_items_command(history: &History, device: u64) -> Command {
    let (id, dependencies) = history.next_graph(device).unwrap();
    Command {
        version: ENVELOPE_VERSION,
        library: LIBRARY_ID,
        id,
        dependencies,
        changes: vec![Subchange {
            domain: Domain::Items,
            version: 2,
            payload: json!({"future": "items change"}),
        }],
        legacy: Vec::new(),
    }
}

struct Library {
    _root: tempfile::TempDir,
    dir: PathBuf,
}

impl Library {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("live-library");
        fs::create_dir_all(dir.join("store")).unwrap();
        fs::create_dir_all(dir.join("files")).unwrap();
        fs::write(dir.join("device-id"), format!("{DEVICE_A}\n")).unwrap();
        Self { _root: root, dir }
    }

    fn store_dir(&self) -> PathBuf {
        self.dir.join("store")
    }

    fn open(&self) -> Store {
        Store::open(&self.store_dir(), DEVICE_A).unwrap()
    }

    fn work(&self) -> PathBuf {
        let work = self.dir.parent().unwrap().join("work");
        fs::create_dir_all(&work).unwrap();
        work
    }
}

fn rewrite_manifest(bundle: &Path, edit: impl FnOnce(&mut serde_json::Value)) {
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(bundle.join("manifest.json")).unwrap()).unwrap();
    edit(&mut manifest);
    let bytes = serde_json::to_vec_pretty(&manifest).unwrap();
    fs::write(bundle.join("manifest.json"), &bytes).unwrap();
    fs::write(
        bundle.join("manifest.sha256"),
        format!("{}\n", sha256_hex(&bytes)),
    )
    .unwrap();
}

/// Finding 4906675875: the checkpoint receipt must cover parked pending
/// updates, so stripping them is detected.
#[test]
fn r114_checkpoint_receipt_covers_pending_updates() {
    let mut origin = PagedLoroStore::new(DEVICE_A).unwrap();
    let first = Edit {
        id: op(DEVICE_A, 1),
        dependencies: BTreeSet::new(),
        change: Change::CreateWithText {
            place: Place::default(),
            text: "First".into(),
            tag: None,
        },
    };
    let second = Edit {
        id: op(DEVICE_A, 2),
        dependencies: [op(DEVICE_A, 1)].into(),
        change: Change::CreateWithText {
            place: Place::default(),
            text: "Second".into(),
            tag: None,
        },
    };
    let _first_bytes = origin.append(first).unwrap();
    let second_bytes = origin.append(second).unwrap();

    // A replica that received only the second update parks it as pending.
    let mut parked = PagedLoroStore::new(DEVICE_B).unwrap();
    parked.import(&second_bytes).unwrap();
    let pinned = pin_replica(&parked).unwrap();
    assert!(
        pinned.checkpoint.pending.is_some(),
        "fixture must carry a parked update"
    );

    let local = PagedLoroStore::new(DEVICE_B).unwrap();

    // The full checkpoint with its receipt verifies.
    let full = validate_and_classify_import(
        &local,
        &ImportCandidate::Checkpoint {
            receipt_sha256: checkpoint_receipt_sha256(&pinned.checkpoint),
            checkpoint: pinned.checkpoint.clone(),
        },
    );
    assert!(full.verified_receipt, "{full:?}");

    // Stripping the parked update must fail the same receipt.
    let stripped = validate_and_classify_import(
        &local,
        &ImportCandidate::Checkpoint {
            receipt_sha256: checkpoint_receipt_sha256(&pinned.checkpoint),
            checkpoint: Checkpoint {
                snapshot: pinned.checkpoint.snapshot.clone(),
                pending: None,
            },
        },
    );
    assert!(!stripped.verified_receipt, "{stripped:?}");
    assert!(matches!(stripped.outcome, ImportOutcome::Damaged { .. }));

    // Tampering with the parked bytes fails it too.
    let mut tampered_pending = pinned.checkpoint.pending.clone().unwrap();
    tampered_pending.push(0);
    let tampered = validate_and_classify_import(
        &local,
        &ImportCandidate::Checkpoint {
            receipt_sha256: checkpoint_receipt_sha256(&pinned.checkpoint),
            checkpoint: Checkpoint {
                snapshot: pinned.checkpoint.snapshot.clone(),
                pending: Some(tampered_pending),
            },
        },
    );
    assert!(!tampered.verified_receipt, "{tampered:?}");

    // A checkpoint with no parked updates keeps its plain snapshot receipt,
    // so receipts already sent for such checkpoints stay valid.
    let plain = pin_replica(&origin).unwrap();
    assert!(plain.checkpoint.pending.is_none());
    assert_eq!(
        checkpoint_receipt_sha256(&plain.checkpoint),
        sha256_hex(&plain.checkpoint.snapshot)
    );
}

/// Finding 4906675883: an import whose envelope is valid but whose domain
/// payload version is unknown is `Unsupported`, never `Applied`.
#[test]
fn r114_import_classifies_unsupported_domain_payload() {
    let mut local = PagedLoroStore::new(DEVICE_A).unwrap();
    let history = local.graph_history().unwrap();
    local.append(note_edit(&history, DEVICE_A, "Base")).unwrap();
    let history = local.graph_history().unwrap();

    let commands = vec![future_items_command(&history, DEVICE_B)];
    let edits: Vec<Edit> = Vec::new();
    let receipt = sha256_hex(&serde_json::to_vec(&(&edits, &commands)).unwrap());
    let outcome = validate_and_classify_import(
        &local,
        &ImportCandidate::Operations {
            receipt_sha256: receipt,
            edits,
            commands,
        },
    );
    assert!(outcome.verified_receipt);
    assert!(
        matches!(outcome.outcome, ImportOutcome::Unsupported { .. }),
        "{outcome:?}"
    );
    assert!(outcome.applied_frontier.is_none());
    assert!(outcome.next_revision.is_none());
}

/// Finding 4906675918: restore must not activate a library whose journal holds
/// a domain payload this build cannot replay. Read-only inspection still
/// works and reports the blocker.
#[test]
fn r114_restore_blocks_unreplayable_domain_payload() {
    let library = Library::new();
    {
        let mut store = library.open();
        let history = store.graph_history().unwrap();
        store.append(note_edit(&history, DEVICE_A, "Base")).unwrap();
        let history = store.graph_history().unwrap();
        let command = future_items_command(&history, DEVICE_A);
        store.append_graph(&command, &[]).unwrap();
        store.checkpoint().unwrap();
    }
    let work = library.work();
    let bundle = work.join("bundle");
    export_library_dir(&library.dir, &bundle, &ExportOptions::default()).unwrap();

    // Inspection stays available.
    let inspection = validate_bundle(&bundle).unwrap();
    assert_eq!(inspection.library_id, Some(LIBRARY_ID));
    assert_eq!(
        inspection.unsupported_payloads,
        vec![(Domain::Items, 2)],
        "inspection reports the unreplayable payload"
    );
    let plan = plan_isolated_restore(&bundle, &RestoreOptions::default()).unwrap();
    assert!(
        plan.blockers.iter().any(|b| b.contains("Items")),
        "{:?}",
        plan.blockers
    );

    let destination = work.join("restored");
    let result = restore_bundle_isolated(&bundle, &destination, &RestoreOptions::default());
    assert!(
        matches!(
            result,
            Err(BundleError::Graph(GraphError::UnsupportedPayload(
                Domain::Items,
                2
            )))
        ),
        "{result:?}"
    );
    assert!(!destination.exists());
}

/// Finding 4906675940: an attachment the history requires but the inventory
/// leaves out must block a strict restore like an explicit `Missing` entry.
#[test]
fn r114_inventory_omission_blocks_strict_restore() {
    let library = Library::new();
    let blob = b"%PDF-1.7\nomitted attachment\n%%EOF\n";
    let blob_hash = sha256_hex(blob);
    {
        let mut store = library.open();
        let mut bibliography = Bibliography::new();
        bibliography.insert("id".into(), json!("work-114"));
        bibliography.insert("type".into(), json!("book"));
        bibliography.insert("title".into(), json!("Omitted Survey"));
        let mut edition = Edition::new(bibliography, 1_733_900_000);
        edition.files.push(Media {
            sha256: blob_hash.clone(),
            size: blob.len() as u64,
            name: "omitted.pdf".into(),
            kind: MediaKind::Pdf,
        });
        let history = store.graph_history().unwrap();
        let (id, dependencies) = history.next_legacy(DEVICE_A).unwrap();
        store
            .append(Edit {
                id,
                dependencies,
                change: Change::CreateWork {
                    place: Place::default(),
                    edition,
                },
            })
            .unwrap();
    }
    let work = library.work();
    let bundle = work.join("bundle");
    // The blob is not on disk, so the exporter records it as Missing.
    export_library_dir(&library.dir, &bundle, &ExportOptions::default()).unwrap();
    rewrite_manifest(&bundle, |manifest| {
        manifest["attachments"]["entries"] = json!([]);
    });

    let inspection = validate_bundle(&bundle).unwrap();
    assert!(
        inspection
            .missing_blobs
            .iter()
            .any(|b| b.sha256 == blob_hash),
        "an omitted required hash is reported missing: {:?}",
        inspection.missing_blobs
    );

    let destination = work.join("strict");
    let result = restore_bundle_isolated(
        &bundle,
        &destination,
        &RestoreOptions {
            device_id: None,
            allow_missing_blobs: false,
        },
    );
    assert!(
        matches!(result, Err(BundleError::MissingBlobs { ref hashes, .. }) if hashes.contains(&blob_hash)),
        "{result:?}"
    );
    assert!(!destination.exists());
}

/// Finding 4906675915: a disk pin must not read the checkpoint and journal
/// while the writer holds the publication lock (it may be compacting).
#[test]
fn r114_disk_pin_waits_for_the_publication_lock() {
    let library = Library::new();
    {
        let mut store = library.open();
        let history = store.graph_history().unwrap();
        store
            .append(note_edit(&history, DEVICE_A, "Saved"))
            .unwrap();
    }
    let lock = File::options()
        .read(true)
        .write(true)
        .open(library.store_dir().join("publish.lock"))
        .unwrap();
    lock.lock().unwrap();

    let store_dir = library.store_dir();
    let reader = std::thread::spawn(move || {
        pin_store_dir(&store_dir)
            .unwrap()
            .frontier
            .legacy_edit_count
    });
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::MetadataExt;
        // Btrfs reports different device numbers in stat and /proc/locks.
        // Another file system can have the same number, so the request must
        // be this program's own too.
        let target = lock.metadata().unwrap().ino().to_string();
        let own = std::process::id().to_string();
        // Linux marks a queued request with an arrow. A reader that skips
        // the lock finishes instead, however late the scheduler starts it.
        let began = std::time::Instant::now();
        loop {
            assert!(
                !reader.is_finished(),
                "the pin did not wait for publication"
            );
            assert!(
                began.elapsed().as_secs() < 60,
                "/proc/locks never showed the request"
            );
            if fs::read_to_string("/proc/locks")
                .unwrap()
                .lines()
                .any(|line| {
                    let mut fields = line.split_whitespace().skip(1);
                    fields.next() == Some("->")
                        && fields.nth(3) == Some(own.as_str())
                        && fields.next().and_then(|id| id.rsplit(':').next())
                            == Some(target.as_str())
                })
            {
                break;
            }
            std::thread::yield_now();
        }
    }
    lock.unlock().unwrap();
    assert_eq!(reader.join().unwrap(), 1);
}

/// Finding 4906675893: a store export must take its checkpoint and its record
/// stream from one read, so a save during export cannot split them.
#[test]
fn r114_store_export_is_consistent_while_a_writer_saves() {
    let library = Library::new();
    let stop = Arc::new(AtomicBool::new(false));
    let writer = {
        let stop = Arc::clone(&stop);
        let store_dir = library.store_dir();
        std::thread::spawn(move || {
            let mut store = Store::open(&store_dir, DEVICE_A).unwrap();
            let mut count = 0u32;
            while !stop.load(Ordering::Relaxed) {
                let history = store.graph_history().unwrap();
                store
                    .append(note_edit(&history, DEVICE_A, &format!("Note {count}")))
                    .unwrap();
                count += 1;
            }
            count
        })
    };
    let work = library.work();
    let mut failures = Vec::new();
    for round in 0..40 {
        let bundle = work.join(format!("bundle-{round}"));
        match export_library_dir(&library.dir, &bundle, &ExportOptions::default()) {
            Ok(_) => {
                if let Err(error) = validate_bundle(&bundle) {
                    failures.push(format!("round {round}: {error}"));
                }
            }
            Err(error) => failures.push(format!("round {round} export: {error}")),
        }
    }
    stop.store(true, Ordering::Relaxed);
    let saved = writer.join().unwrap();
    assert!(saved > 0);
    assert!(failures.is_empty(), "{failures:#?}");
}

/// Finding 4906675929: a legacy-only library keeps one identity through
/// export, restore, re-export and its first graph command, with no new file
/// in the library: the identity comes from its oldest v1 edit.
#[test]
fn r114_legacy_only_restore_keeps_explicit_library_id() {
    let library = Library::new();
    let oldest = {
        let mut store = library.open();
        let history = store.graph_history().unwrap();
        let edit = note_edit(&history, DEVICE_A, "Legacy only");
        let id = edit.id;
        store.append(edit).unwrap();
        id
    };
    let derived = LibraryId::from_oldest_edit(oldest);
    let work = library.work();

    // An explicit ID that is not the library's own is refused.
    let refused = export_library_dir(
        &library.dir,
        &work.join("bundle-wrong"),
        &ExportOptions {
            explicit_library_id: Some(LIBRARY_ID),
            ..ExportOptions::default()
        },
    );
    assert!(
        matches!(refused, Err(BundleError::LibraryIdMismatch { .. })),
        "{refused:?}"
    );

    let bundle = work.join("bundle");
    let report = export_library_dir(&library.dir, &bundle, &ExportOptions::default()).unwrap();
    assert_eq!(report.manifest.library_id, Some(derived));

    let restored = work.join("restored");
    let restore = restore_bundle_isolated(&bundle, &restored, &RestoreOptions::default()).unwrap();
    assert_eq!(restore.library_id, Some(derived));

    let again = work.join("bundle-again");
    let report = export_library_dir(&restored, &again, &ExportOptions::default()).unwrap();
    assert_eq!(report.manifest.library_id, Some(derived));
}
