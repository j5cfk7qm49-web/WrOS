#![cfg(test)]
#![cfg(feature = "runtime")]
//! Finding 4906675929 on PR #250: a v1-only library keeps one identity through
//! export, restore, re-export and its first graph command, and a bundle that
//! names an identity the restored store could not keep is refused.

use std::fs;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use grimoire_brain::bounded_store::PagedBrain;
use grimoire_brain::graph::LibraryId;
use grimoire_brain::graph::bundle::{
    BundleError, ExportOptions, RestoreOptions, export_library_dir, plan_isolated_restore,
    restore_bundle_isolated,
};
use grimoire_brain::graph::publication::History;
use grimoire_brain::loro_store::PagedLoroStore;
use grimoire_brain::model::{Change, Edit, NodeId, OpId, Place};
use grimoire_brain::storage::Journal;

type Store = Journal<PagedLoroStore>;

const DEVICE: u64 = 929;
const OTHER_ID: LibraryId = LibraryId(4_906_675_929);

fn note_edit(history: &History, text: &str) -> Edit {
    let (id, dependencies) = history.next_legacy(DEVICE).unwrap();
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

fn new_library(root: &Path) -> PathBuf {
    let dir = root.join("live-library");
    fs::create_dir_all(dir.join("store")).unwrap();
    fs::create_dir_all(dir.join("files")).unwrap();
    fs::write(dir.join("device-id"), format!("{DEVICE}\n")).unwrap();
    dir
}

fn save_note(library: &Path, text: &str) -> OpId {
    let mut store = Store::open(&library.join("store"), DEVICE).unwrap();
    let edit = note_edit(&store.graph_history().unwrap(), text);
    let id = edit.id;
    store.append(edit).unwrap();
    id
}

fn published_id(library: &Path) -> Option<LibraryId> {
    let store = Store::open(&library.join("store"), DEVICE).unwrap();
    store.graph_history().unwrap().library
}

fn rewrite_library_id(bundle: &Path, id: LibraryId) {
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(bundle.join("manifest.json")).unwrap()).unwrap();
    manifest["library_id"] = serde_json::to_value(id).unwrap();
    let bytes = serde_json::to_vec_pretty(&manifest).unwrap();
    fs::write(bundle.join("manifest.json"), &bytes).unwrap();
    fs::write(
        bundle.join("manifest.sha256"),
        format!("{:x}\n", Sha256::digest(&bytes)),
    )
    .unwrap();
}

/// An empty library has no identity until its first graph command generates
/// one, so an explicit ID cannot be carried through a restore.
#[test]
fn an_empty_library_refuses_an_explicit_id_at_export() {
    let root = tempfile::tempdir().unwrap();
    let library = new_library(root.path());

    let refused = export_library_dir(
        &library,
        &root.path().join("bundle"),
        &ExportOptions {
            explicit_library_id: Some(OTHER_ID),
            ..ExportOptions::default()
        },
    );
    assert!(
        matches!(
            refused,
            Err(BundleError::LibraryIdMismatch {
                expected: Some(OTHER_ID),
                found: None
            })
        ),
        "{refused:?}"
    );
    assert!(!root.path().join("bundle").exists());
}

/// A v1-only bundle whose manifest names an identity other than the one the
/// library derives from its oldest edit is refused before anything is staged.
#[test]
fn a_v1_only_bundle_naming_another_id_is_refused_at_restore() {
    let root = tempfile::tempdir().unwrap();
    let library = new_library(root.path());
    save_note(&library, "Legacy only");

    let bundle = root.path().join("bundle");
    export_library_dir(&library, &bundle, &ExportOptions::default()).unwrap();
    rewrite_library_id(&bundle, OTHER_ID);

    let plan = plan_isolated_restore(&bundle, &RestoreOptions::default());
    assert!(
        matches!(
            plan,
            Err(BundleError::LibraryIdMismatch {
                expected: Some(OTHER_ID),
                ..
            })
        ),
        "{plan:?}"
    );
    let destination = root.path().join("restored");
    let restored = restore_bundle_isolated(&bundle, &destination, &RestoreOptions::default());
    assert!(
        matches!(
            restored,
            Err(BundleError::LibraryIdMismatch {
                expected: Some(OTHER_ID),
                ..
            })
        ),
        "{restored:?}"
    );
    assert!(!destination.exists());
}

/// The first graph command on a restored v1-only library publishes the same
/// identity the bundle recorded, and a re-export keeps it.
#[test]
fn a_restored_v1_only_library_publishes_the_recorded_id_on_its_first_graph_command() {
    let root = tempfile::tempdir().unwrap();
    let library = new_library(root.path());
    let oldest = save_note(&library, "Oldest note");
    let second = save_note(&library, "Second note");
    let derived = LibraryId::from_oldest_edit(oldest);

    let bundle = root.path().join("bundle");
    let report = export_library_dir(&library, &bundle, &ExportOptions::default()).unwrap();
    assert_eq!(report.manifest.library_id, Some(derived));

    let restored = root.path().join("restored");
    let restore = restore_bundle_isolated(&bundle, &restored, &RestoreOptions::default()).unwrap();
    assert_eq!(restore.library_id, Some(derived));
    assert_eq!(published_id(&restored), None);

    {
        let cache = root.path().join("cache");
        let mut brain = PagedBrain::open_library(&restored, &cache).unwrap();
        brain
            .place_existing(NodeId::Note(second), Some(NodeId::Note(oldest)), None)
            .unwrap();
    }
    assert_eq!(published_id(&restored), Some(derived));

    let again = root.path().join("bundle-again");
    let report = export_library_dir(&restored, &again, &ExportOptions::default()).unwrap();
    assert_eq!(report.manifest.library_id, Some(derived));
}
