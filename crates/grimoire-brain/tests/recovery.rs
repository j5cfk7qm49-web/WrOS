#![cfg(test)]
use std::fs;

#[cfg(feature = "qualification")]
use grimoire_brain::automerge_store::AutomergeStore;
use grimoire_brain::loro_store::LoroStore;
use grimoire_brain::model::{Change, Edit, NodeId, OpId, Place};
use grimoire_brain::replica::Replica;
use grimoire_brain::storage::{DurableStore, Journal, StorageError};

fn edit(device: u64, clock: u64, change: Change) -> Edit {
    Edit {
        id: OpId { device, clock },
        dependencies: (clock > 1)
            .then_some(OpId {
                device,
                clock: clock.saturating_sub(1),
            })
            .into_iter()
            .collect(),
        change,
    }
}

fn page(device: u64) -> NodeId {
    NodeId::Note(OpId { device, clock: 1 })
}

fn create(device: u64) -> Edit {
    edit(
        device,
        1,
        Change::Create {
            node: page(device),
            place: Place::default(),
        },
    )
}

fn insert(device: u64) -> Edit {
    edit(
        device,
        2,
        Change::InsertText {
            node: page(device),
            after: None,
            text: "Words".into(),
        },
    )
}

fn amend(device: u64) -> Edit {
    edit(
        device,
        3,
        Change::EditText {
            token: OpId { device, clock: 2 },
            text: "Recovered words".into(),
        },
    )
}

#[test]
fn a_checkpoint_that_fails_gives_back_its_space() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    let mut disk = DurableStore::open(root, 1).unwrap();
    disk.append(create(1)).unwrap();
    disk.append(insert(1)).unwrap();
    let names = || {
        let mut names: Vec<_> = fs::read_dir(root)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .filter(|name| name.starts_with("checkpoint-"))
            .collect();
        names.sort();
        names
    };
    let before = names();
    // The checkpoint is written, and then can't become the current one.
    fs::create_dir(root.join("CURRENT.new")).unwrap();
    assert!(disk.checkpoint().is_err());
    assert_eq!(names(), before);
    drop(disk);
    fs::remove_dir(root.join("CURRENT.new")).unwrap();
    let mut disk = DurableStore::open(root, 1).unwrap();
    assert!(disk.recovery().quarantined.is_empty());
    assert_eq!(
        disk.project().unwrap().body(page(1)).as_deref(),
        Some("Words")
    );
    disk.checkpoint().unwrap();
}

#[test]
fn interrupted_checkpoint_keeps_pending_update() {
    checkpoint_keeps_pending_update::<LoroStore>();
}

#[test]
#[cfg(feature = "qualification")]
fn interrupted_automerge_checkpoint_keeps_pending_update() {
    checkpoint_keeps_pending_update::<AutomergeStore>();
}

fn checkpoint_keeps_pending_update<S: Replica>() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    let mut source = S::new(1).unwrap();
    let base = source.append(create(1)).unwrap();
    let missing = source.append(insert(1)).unwrap();
    let parked = source.append(amend(1)).unwrap();

    let mut disk = Journal::<S>::open(root, 2).unwrap();
    disk.import(&base).unwrap();
    disk.checkpoint().unwrap();
    disk.import(&parked).unwrap();
    assert!(disk.has_pending().unwrap());
    disk.checkpoint().unwrap();
    drop(disk);

    let original = root.join("journal/00000000000000000002.update");
    assert_eq!(&fs::read(&original).unwrap()[32..], parked);
    fs::write(
        root.join("checkpoint-00000000000000000003.snapshot"),
        b"incomplete",
    )
    .unwrap();
    fs::write(root.join("CURRENT.new"), b"not published").unwrap();
    fs::write(
        root.join("journal/00000000000000000003.update"),
        b"torn tail",
    )
    .unwrap();

    let mut recovered = Journal::<S>::open(root, 2).unwrap();
    assert!(recovered.has_pending().unwrap());
    assert_eq!(
        recovered.project().unwrap().body(page(1)),
        Some(String::new())
    );
    assert_eq!(recovered.recovery().quarantined.len(), 3);
    assert!(
        recovered
            .recovery()
            .quarantined
            .iter()
            .all(|path| path.is_file())
    );
    assert!(original.is_file());

    recovered.import(&missing).unwrap();
    assert!(!recovered.has_pending().unwrap());
    assert_eq!(
        recovered.project().unwrap().body(page(1)),
        Some("Recovered words".into())
    );
    recovered.checkpoint().unwrap();
    assert!(
        original.is_file(),
        "the previous checkpoint may still need its journal"
    );
    recovered.checkpoint().unwrap();
    assert!(
        !original.exists(),
        "a verified fallback now covers the parked operation"
    );
    drop(recovered);
    let reopened = Journal::<S>::open(root, 2).unwrap();
    assert_eq!(
        reopened.project().unwrap().body(page(1)),
        Some("Recovered words".into())
    );
    assert!(!reopened.has_pending().unwrap());
}

#[test]
fn a_damaged_latest_checkpoint_uses_the_previous_one_and_replays_saves() {
    damaged_checkpoint_uses_previous::<LoroStore>();
}

#[test]
#[cfg(feature = "qualification")]
fn damaged_automerge_checkpoint_uses_previous() {
    damaged_checkpoint_uses_previous::<AutomergeStore>();
}

fn damaged_checkpoint_uses_previous<S: Replica>() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    let mut disk = Journal::<S>::open(root, 3).unwrap();
    disk.append(create(3)).unwrap();
    disk.checkpoint().unwrap();
    disk.append(insert(3)).unwrap();
    disk.checkpoint().unwrap();
    disk.append(amend(3)).unwrap();
    drop(disk);
    fs::write(
        root.join("checkpoint-00000000000000000002.snapshot"),
        b"damaged",
    )
    .unwrap();

    let mut recovered = Journal::<S>::open(root, 3).unwrap();
    assert!(recovered.recovery().used_previous_checkpoint);
    assert_eq!(
        recovered.project().unwrap().body(page(3)),
        Some("Recovered words".into())
    );
    recovered.checkpoint().unwrap();
    drop(recovered);
    let reopened = Journal::<S>::open(root, 3).unwrap();
    assert!(!reopened.recovery().used_previous_checkpoint);
    assert_eq!(
        reopened.project().unwrap().body(page(3)),
        Some("Recovered words".into())
    );
}

#[test]
fn rc36_maj_b_001_missing_manifest_preserves_committed_checkpoints() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    let mut disk = DurableStore::open(root, 3).unwrap();
    disk.append(create(3)).unwrap();
    disk.checkpoint().unwrap();
    disk.append(insert(3)).unwrap();
    disk.checkpoint().unwrap();
    drop(disk);
    fs::remove_file(root.join("CURRENT")).unwrap();
    assert!(DurableStore::open(root, 3).is_err());
    for n in [1, 2] {
        assert!(root.join(format!("checkpoint-{n:020}.snapshot")).is_file());
    }
}

#[test]
fn rc36_maj_b_001_first_unpublished_checkpoint_can_replay() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    let mut disk = DurableStore::open(root, 3).unwrap();
    disk.append(create(3)).unwrap();
    disk.checkpoint().unwrap();
    drop(disk);
    fs::rename(root.join("CURRENT"), root.join("CURRENT.new")).unwrap();
    let disk = DurableStore::open(root, 3).unwrap();
    assert_eq!(disk.project().unwrap().body(page(3)), Some(String::new()));
}

/// A library whose first checkpoint stopped before CURRENT was in place, as `stop` leaves it.
fn first_checkpoint_stopped<S: Replica>(
    waiting: bool,
    stop: impl Fn(&std::path::Path),
) -> tempfile::TempDir {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    let mut source = S::new(1).unwrap();
    let base = source.append(create(1)).unwrap();
    let words = source.append(insert(1)).unwrap();
    let later = source.append(amend(1)).unwrap();
    let mut disk = Journal::<S>::open(root, 2).unwrap();
    disk.import(&base).unwrap();
    if !waiting {
        disk.import(&words).unwrap();
    }
    disk.import(&later).unwrap();
    assert_eq!(disk.has_pending().unwrap(), waiting);
    disk.checkpoint().unwrap();
    drop(disk);
    stop(root);
    folder
}

#[test]
fn a_new_library_opens_however_far_a_failed_checkpoints_tidying_got() {
    // The manifest goes first, then the updates still waiting, then the snapshot.
    let files = ["CURRENT", "pending", "snapshot"].map(|kind| match kind {
        "CURRENT" => kind.to_owned(),
        kind => format!("checkpoint-00000000000000000001.{kind}"),
    });
    for done in 1..=files.len() {
        let folder = first_checkpoint_stopped::<LoroStore>(true, |root| {
            for file in &files[..done] {
                fs::remove_file(root.join(file)).unwrap();
            }
        });
        let disk = DurableStore::open(folder.path(), 2).unwrap();
        assert!(disk.has_pending().unwrap(), "{done}");
        assert_eq!(disk.project().unwrap().body(page(1)), Some("".into()));
    }
}

fn a_stopped_first_checkpoint_replays<S: Replica>() {
    let unpublished = |root: &std::path::Path| {
        fs::rename(root.join("CURRENT"), root.join("CURRENT.new")).unwrap();
    };
    let torn = |root: &std::path::Path| {
        fs::remove_file(root.join("CURRENT")).unwrap();
        fs::write(root.join("CURRENT.new"), b"half").unwrap();
    };
    let missing = |root: &std::path::Path| fs::remove_file(root.join("CURRENT")).unwrap();
    for waiting in [false, true] {
        let stops: [&dyn Fn(&std::path::Path); 3] = [&unpublished, &torn, &missing];
        for stop in stops {
            let folder = first_checkpoint_stopped::<S>(waiting, stop);
            let mut disk = Journal::<S>::open(folder.path(), 2).unwrap();
            assert_eq!(disk.has_pending().unwrap(), waiting);
            let words = if waiting { "" } else { "Recovered words" };
            assert_eq!(disk.project().unwrap().body(page(1)), Some(words.into()));
            // And the next checkpoint goes through.
            disk.checkpoint().unwrap();
            drop(disk);
            assert!(Journal::<S>::open(folder.path(), 2).is_ok());

            let folder = first_checkpoint_stopped::<S>(waiting, stop);
            let root = folder.path();
            let parked = root.join("checkpoint-00000000000000000001.pending");
            fs::remove_file(root.join("journal/00000000000000000002.update")).unwrap();
            if !waiting {
                // An edit the checkpoint holds and the journal has lost is never passed over.
                assert!(Journal::<S>::open(root, 2).is_err());
                assert!(
                    root.join("checkpoint-00000000000000000001.snapshot")
                        .is_file()
                );
            } else if parked.is_file() {
                // A waiting one goes back into the journal, and stays there. A try at that which
                // was cut short doesn't get in the way. Automerge, which only tests build, has no
                // such file: its snapshot holds the edit, and a journal that lost it can't have it
                // back. WrOS's own libraries always have one.
                fs::write(root.join("journal/00000000000000000002.new"), b"half").unwrap();
                for _ in 0..2 {
                    let disk = Journal::<S>::open(root, 2).unwrap();
                    assert!(disk.has_pending().unwrap());
                }
            }

            // Power can also go between the checkpoint's own two files, or between setting them
            // aside.
            for gone in ["pending", "snapshot"] {
                let folder = first_checkpoint_stopped::<S>(waiting, &missing);
                let root = folder.path();
                let _ = fs::remove_file(root.join(format!("checkpoint-{:020}.{gone}", 1)));
                let disk = Journal::<S>::open(root, 2).unwrap();
                assert_eq!(disk.has_pending().unwrap(), waiting);
                assert_eq!(disk.project().unwrap().body(page(1)), Some(words.into()));
            }
        }
    }
}

#[test]
fn a_first_checkpoint_stopped_at_any_point_replays_the_journal() {
    a_stopped_first_checkpoint_replays::<LoroStore>();
}

#[test]
#[cfg(feature = "qualification")]
fn a_stopped_first_automerge_checkpoint_replays_the_journal() {
    a_stopped_first_checkpoint_replays::<AutomergeStore>();
}

#[test]
fn a_torn_save_set_aside_earlier_does_not_block_the_fallback() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    let mut disk = DurableStore::open(root, 3).unwrap();
    disk.append(create(3)).unwrap();
    disk.checkpoint().unwrap();
    drop(disk);
    fs::write(root.join("journal/00000000000000000002.update"), b"torn").unwrap();
    let mut disk = DurableStore::open(root, 3).unwrap();
    assert_eq!(disk.recovery().quarantined.len(), 1);
    disk.append(insert(3)).unwrap();
    disk.checkpoint().unwrap();
    drop(disk);
    let damaged = root.join("checkpoint-00000000000000000002.snapshot");
    fs::write(damaged, b"damaged").unwrap();

    let disk = DurableStore::open(root, 3).unwrap();
    assert!(disk.recovery().used_previous_checkpoint);
    assert_eq!(disk.project().unwrap().body(page(3)), Some("Words".into()));
    drop(disk);
    // A gap nobody set aside is still refused.
    fs::remove_file(root.join("journal/00000000000000000003.update")).unwrap();
    assert!(DurableStore::open(root, 3).is_err());
}

#[test]
fn rc36_maj_b_002_fallback_needs_every_promised_update() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    let mut disk = DurableStore::open(root, 3).unwrap();
    disk.append(create(3)).unwrap();
    disk.checkpoint().unwrap();
    disk.append(insert(3)).unwrap();
    disk.checkpoint().unwrap();
    drop(disk);
    fs::write(
        root.join("checkpoint-00000000000000000002.snapshot"),
        b"damaged",
    )
    .unwrap();
    let update = root.join("journal/00000000000000000002.update");
    let saved = fs::read(&update).unwrap();
    fs::remove_file(&update).unwrap();
    assert!(DurableStore::open(root, 3).is_err());
    fs::write(&update, b"broken").unwrap();
    assert!(DurableStore::open(root, 3).is_err());
    assert_eq!(fs::read(&update).unwrap(), b"broken");
    fs::write(update, saved).unwrap();
    let disk = DurableStore::open(root, 3).unwrap();
    assert_eq!(
        disk.project().unwrap().body(page(3)).as_deref(),
        Some("Words")
    );
}

#[test]
fn a_failed_save_cannot_serve_or_acknowledge_its_transient_edit() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    let mut disk = DurableStore::open(root, 4).unwrap();
    disk.append(create(4)).unwrap();
    disk.checkpoint().unwrap();

    fs::rename(root.join("journal"), root.join("original-journal")).unwrap();
    fs::write(root.join("journal"), b"blocks a write").unwrap();
    assert!(matches!(disk.append(insert(4)), Err(StorageError::Io(_))));
    assert!(matches!(disk.project(), Err(StorageError::ReopenRequired)));
    assert!(matches!(
        disk.append(amend(4)),
        Err(StorageError::ReopenRequired)
    ));
    drop(disk);

    fs::remove_file(root.join("journal")).unwrap();
    fs::rename(root.join("original-journal"), root.join("journal")).unwrap();
    let reopened = DurableStore::open(root, 4).unwrap();
    assert_eq!(
        reopened.project().unwrap().body(page(4)),
        Some(String::new())
    );
}
