#![cfg(test)]
//! Round 112 (4906653601): the Go back fixture publishes real placement
//! commands, and a restore from the checkpoint files alone still replays
//! the Outline's graph, in both storage branches. This is the part of the
//! shipped-binary test in `graph_publication.rs` that runs without the
//! shipped RC35 binary.

use std::fs;
use std::path::Path;

use grimoire_brain::graph::LibraryId;
use grimoire_brain::graph::items::{
    ItemGraph, Parent, PlacementId, PreparedCommand, create_item_command, move_placement_command,
    place_existing_command,
};
use grimoire_brain::graph::publication::{Command, Domain, ENVELOPE_VERSION, History, Subchange};
use grimoire_brain::loro_store::PagedLoroStore;
use grimoire_brain::model::{Change, Edit, NodeId, OpId, Place};
use grimoire_brain::storage::Journal;

type Store = Journal<PagedLoroStore>;
const DEVICE: u64 = 17;
const LIBRARY: LibraryId = LibraryId(361);

fn publish(disk: &mut Store, prepared: &PreparedCommand) {
    disk.append_graph(&prepared.command, &prepared.legacy)
        .unwrap();
}

fn order(graph: &ItemGraph, parent: Parent) -> Vec<NodeId> {
    graph
        .children(parent)
        .iter()
        .map(|placement| placement.child)
        .collect()
}

/// Publishes a create, a reorder and a second placement under `parent`,
/// after its only child `first`. Returns the created note.
fn publish_placements(disk: &mut Store, device: u64, parent: NodeId, first: NodeId) -> NodeId {
    let history: History = disk.graph_history().unwrap();
    let created = create_item_command(
        &history,
        LIBRARY,
        device,
        Parent::Item(parent),
        Some(PlacementId::Legacy(first)),
        "Placed by RC36".into(),
        None,
    )
    .unwrap();
    publish(disk, &created);
    let item = created.created_item.unwrap();
    let placement = created.created_placement.unwrap();
    // Go back sees each step in the order this build shows.
    let moved = move_placement_command(
        &disk.graph_history().unwrap(),
        LIBRARY,
        device,
        placement,
        Parent::Item(parent),
        None,
    )
    .unwrap();
    publish(disk, &moved);
    assert_eq!(
        disk.project().unwrap().children(Some(parent)),
        [item, first],
        "the compatible order Go back reads"
    );
    let shared = place_existing_command(
        &disk.graph_history().unwrap(),
        LIBRARY,
        device,
        item,
        Parent::Root,
        None,
    )
    .unwrap();
    publish(disk, &shared);
    item
}

fn copy_checkpoint(root: &Path, restore: &Path) {
    fs::create_dir_all(restore.join("journal")).unwrap();
    for entry in fs::read_dir(root).unwrap().map(Result::unwrap) {
        let name = entry.file_name();
        let name = name.to_str().unwrap();
        if name == "CURRENT" || name.ends_with(".snapshot") {
            fs::copy(entry.path(), restore.join(name)).unwrap();
        }
    }
}

#[test]
fn placement_commands_replay_after_reopen_and_checkpoint_restore_r112() {
    for checkpoint in [false, true] {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path().join("store");
        let mut disk = Store::open(&root, DEVICE).unwrap();
        let page = OpId {
            clock: 1,
            device: DEVICE,
        };
        disk.append(Edit {
            id: page,
            dependencies: Default::default(),
            change: Change::CreateWithText {
                place: Place::default(),
                text: "Page".into(),
                tag: None,
            },
        })
        .unwrap();
        let page = NodeId::Note(page);
        let first = OpId {
            clock: 2,
            device: DEVICE,
        };
        disk.append(Edit {
            id: first,
            dependencies: [OpId {
                clock: 1,
                device: DEVICE,
            }]
            .into(),
            change: Change::CreateWithText {
                place: Place {
                    parent: Some(page),
                    after: None,
                },
                text: "From the shipped writer".into(),
                tag: None,
            },
        })
        .unwrap();
        let first = NodeId::Note(first);
        let item = publish_placements(&mut disk, DEVICE, page, first);
        if checkpoint {
            disk.checkpoint().unwrap();
            disk.checkpoint().unwrap();
            assert_eq!(fs::read_dir(root.join("journal")).unwrap().count(), 0);
        } else {
            assert!(!root.join("CURRENT").exists());
        }
        drop(disk);

        // Reopen as this build does, then from the checkpoint files alone.
        let reopened = Store::open(&root, DEVICE).unwrap();
        let mut stores = vec![reopened];
        if checkpoint {
            let restore = scratch.path().join("isolated-restore");
            copy_checkpoint(&root, &restore);
            stores.push(Store::open(&restore, DEVICE + 2).unwrap());
        }
        for store in &stores {
            let history = store.graph_history().unwrap();
            assert_eq!(history.library, Some(LIBRARY));
            let graph = ItemGraph::replay(&history).expect("the Outline reads it");
            assert_eq!(order(&graph, Parent::Item(page)), [item, first]);
            assert!(order(&graph, Parent::Root).contains(&item));
            assert_eq!(store.project().unwrap().children(Some(page)), [item, first]);
        }
    }
}

/// Why the shipped fixture changed: its old Items payload was a string,
/// which the Outline cannot read once it is in the library.
#[test]
fn the_old_opaque_items_payload_stops_the_outline_r112() {
    let scratch = tempfile::tempdir().unwrap();
    let mut disk = Store::open(&scratch.path().join("store"), DEVICE).unwrap();
    let history = disk.graph_history().unwrap();
    let (id, dependencies) = history.next_graph(DEVICE).unwrap();
    let opaque = Command {
        version: ENVELOPE_VERSION,
        library: LIBRARY,
        id,
        dependencies,
        legacy: Vec::new(),
        changes: vec![Subchange::encode(Domain::Items, 1, &"session 1 fixture").unwrap()],
    };
    disk.append_graph(&opaque, &[]).unwrap();
    assert!(ItemGraph::replay(&disk.graph_history().unwrap()).is_err());
}
