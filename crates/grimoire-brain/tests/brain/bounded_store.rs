#![cfg(all(feature = "runtime", target_os = "linux"))]

use grimoire_brain::bounded_store::PagedBrain;
use grimoire_brain::loro_store::PagedLoroStore;
use grimoire_brain::model::{Change, Edit, NodeId, OpId, Place};
use grimoire_brain::replica::Replica;
use grimoire_brain::storage::Journal;

fn id(clock: u64) -> OpId {
    OpId { clock, device: 1 }
}

fn edit(clock: u64, before: Option<u64>, change: Change) -> Edit {
    Edit {
        id: id(clock),
        dependencies: before.map(id).into_iter().collect(),
        change,
    }
}

fn history() -> (NodeId, [Edit; 3]) {
    // Start at the end of a Loro map page so the dependent edit arrives in a
    // separate page.
    let node = NodeId::Note(id(4094));
    let edits = [
        edit(
            4094,
            None,
            Change::Create {
                node,
                place: Place::default(),
            },
        ),
        edit(
            4095,
            Some(4094),
            Change::InsertText {
                node,
                after: None,
                text: "Old".into(),
            },
        ),
        edit(
            4096,
            Some(4095),
            Change::EditText {
                token: id(4095),
                text: "Edited".into(),
            },
        ),
    ];
    (node, edits)
}

#[test]
fn paged_loro_rebuilds_a_stale_view_after_a_durable_update() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let (node, [create, insert, amend]) = history();
    let mut disk = PagedBrain::open(root, 1).unwrap();
    disk.append(create).unwrap();
    disk.append(insert).unwrap();
    assert_eq!(disk.note(node).unwrap().as_deref(), Some("Old"));
    disk.checkpoint().unwrap();
    drop(disk);

    // Simulate an interruption after the journal acknowledged the action,
    // before the independently stored projection was updated.
    let mut disk = Journal::<PagedLoroStore>::open(root, 1).unwrap();
    disk.append(amend).unwrap();
    drop(disk);
    let mut disk = PagedBrain::open(root, 1).unwrap();
    assert_eq!(disk.note(node).unwrap().as_deref(), Some("Edited"));
    assert_eq!(
        disk.project().unwrap().body(node).as_deref(),
        Some("Edited")
    );
}

#[test]
fn paged_loro_keeps_out_of_order_updates_between_pages() {
    let directory = tempfile::tempdir().unwrap();
    let (node, [create, insert, amend]) = history();
    let mut origin = PagedLoroStore::new(1).unwrap();
    let create = origin.append(create).unwrap();
    let insert = origin.append(insert).unwrap();
    let amend = origin.append(amend).unwrap();
    let mut disk = PagedBrain::open(directory.path(), 2).unwrap();
    disk.import(&create).unwrap();
    disk.import(&amend).unwrap();
    disk.checkpoint().unwrap();
    assert_eq!(disk.note(node).unwrap().as_deref(), Some(""));
    drop(disk);

    let mut disk = PagedBrain::open(directory.path(), 2).unwrap();
    disk.import(&insert).unwrap();
    assert_eq!(disk.note(node).unwrap().as_deref(), Some("Edited"));
}
