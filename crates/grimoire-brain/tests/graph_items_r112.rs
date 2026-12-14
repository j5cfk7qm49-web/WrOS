#![cfg(test)]
//! Round 112 checks for PR #250 review findings on placements, Go back
//! mirrors and edge publication.

use std::collections::BTreeSet;

use grimoire_brain::graph::edges::{EdgeCommand, EdgeId, EdgeState};
use grimoire_brain::graph::items::{
    ItemGraph, ItemStatus, Parent, PlacementId, create_item_command, restore_item_command,
};
use grimoire_brain::graph::publication::{Command, ENVELOPE_VERSION, History};
use grimoire_brain::graph::{LibraryId, OperationId};
use grimoire_brain::loro_store::PagedLoroStore;
use grimoire_brain::model::{Change, Edit, NodeId, OpId, Place};
use grimoire_brain::storage::Journal;

type Store = Journal<PagedLoroStore>;

const LIB: LibraryId = LibraryId(9211);
const DEV_A: u64 = 111;
const DEV_B: u64 = 222;

struct Writer {
    _dir: tempfile::TempDir,
    store: Store,
    device: u64,
}

impl Writer {
    fn new(device: u64) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path(), device).unwrap();
        Self {
            _dir: dir,
            store,
            device,
        }
    }

    fn history(&self) -> History {
        self.store.graph_history().unwrap()
    }

    fn graph(&self) -> ItemGraph {
        ItemGraph::replay(&self.history()).unwrap()
    }

    fn import(&mut self, bytes: &[u8]) {
        self.store.import(bytes).unwrap();
    }

    fn append_v1(&mut self, change: Change) -> (OpId, Vec<u8>) {
        let (id, dependencies) = self.history().next_legacy(self.device).unwrap();
        let bytes = self
            .store
            .append(Edit {
                id,
                dependencies,
                change,
            })
            .unwrap();
        (id, bytes)
    }

    fn note(&mut self, parent: Option<NodeId>, after: Option<NodeId>, text: &str) -> NodeId {
        let (id, _) = self.append_v1(Change::CreateWithText {
            place: Place { parent, after },
            text: text.into(),
            tag: None,
        });
        NodeId::Note(id)
    }

    fn visible_in_go_back(&self, node: NodeId) -> bool {
        self.store.project().unwrap().is_visible(node)
    }
}

fn root_placement(graph: &ItemGraph, item: NodeId) -> PlacementId {
    graph
        .children(Parent::Root)
        .iter()
        .find(|placement| placement.child == item)
        .map(|placement| placement.id)
        .unwrap()
}

/// 4906653562: restoring one member of an old two-note deletion must not
/// show the other member again in Go back.
#[test]
fn restoring_one_member_keeps_the_rest_deleted_in_go_back_r112() {
    let mut writer = Writer::new(DEV_A);
    let parent = writer.note(None, None, "Parent");
    let child = writer.note(Some(parent), None, "Child");
    let members: BTreeSet<_> = [parent, child].into();
    let (deletion, _) = writer.append_v1(Change::Delete { members });
    assert!(!writer.visible_in_go_back(parent));

    let prepared = restore_item_command(
        &writer.history(),
        LIB,
        DEV_A,
        child,
        OperationId::Legacy(deletion),
    )
    .unwrap();
    writer
        .store
        .append_graph(&prepared.command, &prepared.legacy)
        .unwrap();
    let graph = writer.graph();
    assert_eq!(graph.status(parent), ItemStatus::Deleted);
    assert_ne!(graph.status(child), ItemStatus::Deleted);
    // This build still hides the parent, so Go back must too.
    assert!(
        !writer.visible_in_go_back(parent),
        "Go back showed a note this build keeps deleted"
    );

    // Restoring the last member mirrors the whole v1 restore.
    let prepared = restore_item_command(
        &writer.history(),
        LIB,
        DEV_A,
        parent,
        OperationId::Legacy(deletion),
    )
    .unwrap();
    writer
        .store
        .append_graph(&prepared.command, &prepared.legacy)
        .unwrap();
    assert_eq!(writer.graph().status(parent), ItemStatus::Live);
    assert!(writer.visible_in_go_back(parent));
    assert!(writer.visible_in_go_back(child));
}

/// 4906653562: a deletion of one note still mirrors its restore.
#[test]
fn restoring_a_single_note_deletion_still_mirrors_r112() {
    let mut writer = Writer::new(DEV_A);
    let note = writer.note(None, None, "Alone");
    let (deletion, _) = writer.append_v1(Change::Delete {
        members: [note].into(),
    });
    let prepared = restore_item_command(
        &writer.history(),
        LIB,
        DEV_A,
        note,
        OperationId::Legacy(deletion),
    )
    .unwrap();
    assert!(!prepared.legacy.is_empty());
    writer
        .store
        .append_graph(&prepared.command, &prepared.legacy)
        .unwrap();
    assert!(writer.visible_in_go_back(note));
}

/// 4906675959: a retarget of a v1 link fails edge replay, so publishing it
/// must fail and leave the journal as it was.
#[test]
fn retargeting_a_v1_link_is_refused_before_the_journal_r112() {
    let mut writer = Writer::new(DEV_A);
    let a = writer.note(None, None, "A");
    let b = writer.note(None, None, "B");
    let c = writer.note(None, None, "C");
    writer.append_v1(Change::SetLink {
        node: a,
        target: b,
        present: true,
    });
    let before = writer.history();
    let (id, dependencies) = before.next_graph(DEV_A).unwrap();
    let command = Command {
        version: ENVELOPE_VERSION,
        library: LIB,
        id,
        dependencies,
        changes: vec![
            EdgeCommand::SetTo {
                id: EdgeId::Legacy { from: a, to: b },
                to: c,
                resolves: BTreeSet::new(),
            }
            .to_subchange()
            .unwrap(),
        ],
        legacy: Vec::new(),
    };
    assert!(
        writer.store.append_graph(&command, &[]).is_err(),
        "a command edge replay rejects reached the journal"
    );
    let after = writer.history();
    assert_eq!(after.commands.len(), before.commands.len());
    // The library still rebuilds from disk.
    let Writer {
        _dir: dir, store, ..
    } = writer;
    drop(store);
    let reopened = Store::open(dir.path(), DEV_B).unwrap();
    EdgeState::replay_history(&reopened.graph_history().unwrap()).unwrap();
}

/// 4906653571 (plan only, not fixed in round 112): a note an older build
/// files after a note this build created and reordered keeps its place.
#[test]
#[ignore = "4906653571: replay redesign, plan only in round 112"]
fn old_build_insert_after_mirrored_reorder_keeps_its_place_r112() {
    let mut old = Writer::new(DEV_A);
    let mut new = Writer::new(DEV_B);
    let (a, ua) = old.append_v1(Change::CreateWithText {
        place: Place::default(),
        text: "A".into(),
        tag: None,
    });
    let (b, ub) = old.append_v1(Change::CreateWithText {
        place: Place {
            parent: None,
            after: Some(NodeId::Note(a)),
        },
        text: "B".into(),
        tag: None,
    });
    let (a, b) = (NodeId::Note(a), NodeId::Note(b));
    new.import(&ua);
    new.import(&ub);
    let after_a = root_placement(&new.graph(), a);
    let prepared = create_item_command(
        &new.history(),
        LIB,
        DEV_B,
        Parent::Root,
        Some(after_a),
        "C".into(),
        None,
    )
    .unwrap();
    let c = prepared.created_item.unwrap();
    let uc = new
        .store
        .append_graph(&prepared.command, &prepared.legacy)
        .unwrap();
    old.import(&uc);
    assert_eq!(old.store.project().unwrap().children(None), vec![a, c, b]);
    let (d, ud) = old.append_v1(Change::CreateWithText {
        place: Place {
            parent: None,
            after: Some(c),
        },
        text: "D".into(),
        tag: None,
    });
    let d = NodeId::Note(d);
    assert_eq!(
        old.store.project().unwrap().children(None),
        vec![a, c, d, b]
    );
    new.import(&ud);
    let order: Vec<_> = new
        .graph()
        .children(Parent::Root)
        .iter()
        .map(|placement| placement.child)
        .collect();
    assert_eq!(order, vec![a, c, d, b]);
}
