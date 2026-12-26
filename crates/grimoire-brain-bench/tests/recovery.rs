#![cfg(test)]
//! The recovery tests run against Automerge, moved here from
//! `grimoire-brain/tests/brain/recovery.rs`, where the same checks run against Loro.
use std::fs;

use grimoire_brain::model::{Change, Edit, NodeId, OpId, Place};
use grimoire_brain::replica::Replica;
use grimoire_brain::storage::Journal;
use grimoire_brain_bench::automerge_store::AutomergeStore;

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
fn a_stopped_first_automerge_checkpoint_replays_the_journal() {
    a_stopped_first_checkpoint_replays::<AutomergeStore>();
}
