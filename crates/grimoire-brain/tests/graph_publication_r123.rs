#![cfg(test)]
//! Round 123 tests for Finding 2 (4906668754): one history read per Outline
//! placement edit, full validation on open/import/reload, and incremental
//! `History` advancement matching a fresh full read.

use std::collections::BTreeSet;

use grimoire_brain::graph::edges::EdgeCommand;
use grimoire_brain::graph::items::{
    ItemGraph, Parent, PlacementId, create_item_command, delete_item_command,
    move_placement_command, place_existing_command, remove_placement_command, restore_item_command,
    undo_command,
};
use grimoire_brain::graph::publication::{Command, ENVELOPE_VERSION};
use grimoire_brain::graph::{Creation, LibraryId, OperationId};
use grimoire_brain::loro_store::PagedLoroStore;
use grimoire_brain::model::{Change, Edit, NodeId, Place};
use grimoire_brain::storage::Journal;

type Store = Journal<PagedLoroStore>;

const LIB: LibraryId = LibraryId(9232);
const DEV_A: u64 = 123;

fn history_reads<T>(work: impl FnOnce() -> T) -> (T, u64) {
    let before = PagedLoroStore::graph_history_reads_on_this_thread();
    let value = work();
    (
        value,
        PagedLoroStore::graph_history_reads_on_this_thread() - before,
    )
}

/// `Journal::append_graph` reads history once (not twice), and
/// `Journal::append_graph_with` reuses a validated `History` with zero extra
/// document reads.
#[test]
fn journal_append_graph_and_append_graph_with_history_reads_r123() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path(), DEV_A).unwrap();

    let (mut history, init_reads) = history_reads(|| store.graph_history().unwrap());
    assert_eq!(init_reads, 1);

    // Direct `append_graph` reads history once instead of twice.
    let prepared1 = create_item_command(
        &history,
        LIB,
        DEV_A,
        Parent::Root,
        None,
        "First".into(),
        None,
    )
    .unwrap();
    let (_, append_reads) = history_reads(|| {
        store
            .append_graph(&prepared1.command, &prepared1.legacy)
            .unwrap()
    });
    assert_eq!(append_reads, 1);
    history
        .advance_graph(prepared1.command, prepared1.legacy)
        .unwrap();

    // `append_graph_with` reuses the validated `History` with zero reads.
    let prepared2 = create_item_command(
        &history,
        LIB,
        DEV_A,
        Parent::Root,
        None,
        "Second".into(),
        None,
    )
    .unwrap();
    let (_, append_with_reads) = history_reads(|| {
        store
            .append_graph_with(&history, &prepared2.command, &prepared2.legacy)
            .unwrap()
    });
    assert_eq!(append_with_reads, 0);
    history
        .advance_graph(prepared2.command, prepared2.legacy)
        .unwrap();

    assert_eq!(history, store.graph_history().unwrap());
}

/// Incrementally advancing `History` with `advance_legacy` and `advance_graph`
/// produces the exact same `History` as a fresh full `graph_history()` read
/// after a mix of plain v1 edits and graph commands.
#[test]
fn advanced_history_equals_fresh_full_read_after_mixed_edits_r123() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path(), DEV_A).unwrap();
    let mut advanced = store.graph_history().unwrap();

    let append_v1 = |store: &mut Store,
                     advanced: &mut grimoire_brain::graph::publication::History,
                     change: Change| {
        let (id, dependencies) = advanced.next_legacy(DEV_A).unwrap();
        let edit = Edit {
            id,
            dependencies,
            change,
        };
        store.append(edit.clone()).unwrap();
        advanced.advance_legacy(edit).unwrap();
        assert_eq!(*advanced, store.graph_history().unwrap());
        id
    };

    let append_cmd = |store: &mut Store,
                      advanced: &mut grimoire_brain::graph::publication::History,
                      command: Command,
                      legacy: Vec<Edit>| {
        store
            .append_graph_with(advanced, &command, &legacy)
            .unwrap();
        advanced.advance_graph(command, legacy).unwrap();
        assert_eq!(*advanced, store.graph_history().unwrap());
    };

    // Plain v1 creates, text edits, move, link, delete, restore, undo.
    let a_op = append_v1(
        &mut store,
        &mut advanced,
        Change::CreateWithText {
            place: Place::default(),
            text: "A".into(),
            tag: None,
        },
    );
    let a = NodeId::Note(a_op);
    let b_op = append_v1(
        &mut store,
        &mut advanced,
        Change::CreateWithText {
            place: Place {
                parent: None,
                after: Some(a),
            },
            text: "B".into(),
            tag: None,
        },
    );
    let b = NodeId::Note(b_op);
    let tok = append_v1(
        &mut store,
        &mut advanced,
        Change::InsertText {
            node: a,
            after: Some(a_op),
            text: " updated".into(),
        },
    );
    let _ = append_v1(
        &mut store,
        &mut advanced,
        Change::EditText {
            token: tok,
            text: " edited".into(),
        },
    );
    let del_op = append_v1(
        &mut store,
        &mut advanced,
        Change::Delete {
            members: BTreeSet::from([b]),
        },
    );
    let _ = append_v1(
        &mut store,
        &mut advanced,
        Change::Restore { deletion: del_op },
    );

    // Graph create, place existing, move, remove, delete, restore, undo.
    let created = create_item_command(
        &advanced,
        LIB,
        DEV_A,
        Parent::Root,
        Some(PlacementId::Legacy(a)),
        "C".into(),
        None,
    )
    .unwrap();
    let c = created.created_item.unwrap();
    let c_place = created.created_placement.unwrap();
    append_cmd(&mut store, &mut advanced, created.command, created.legacy);

    // Interleave another plain v1 edit after graph commands exist.
    let _ = append_v1(
        &mut store,
        &mut advanced,
        Change::SetLink {
            node: a,
            target: c,
            present: true,
        },
    );

    let placed = place_existing_command(&advanced, LIB, DEV_A, c, Parent::Item(b), None).unwrap();
    let extra_place = placed.created_placement.unwrap();
    append_cmd(&mut store, &mut advanced, placed.command, placed.legacy);

    let moved = move_placement_command(
        &advanced,
        LIB,
        DEV_A,
        c_place,
        Parent::Root,
        Some(PlacementId::Legacy(b)),
    )
    .unwrap();
    append_cmd(&mut store, &mut advanced, moved.command, moved.legacy);

    let removed = remove_placement_command(&advanced, LIB, DEV_A, extra_place).unwrap();
    let remove_id = removed.command.id;
    append_cmd(&mut store, &mut advanced, removed.command, removed.legacy);

    let undone = undo_command(&advanced, LIB, DEV_A, OperationId::Graph(remove_id)).unwrap();
    append_cmd(&mut store, &mut advanced, undone.command, undone.legacy);

    let deleted = delete_item_command(&advanced, LIB, DEV_A, c).unwrap();
    let delete_id = deleted.command.id;
    append_cmd(&mut store, &mut advanced, deleted.command, deleted.legacy);

    let restored =
        restore_item_command(&advanced, LIB, DEV_A, c, OperationId::Graph(delete_id)).unwrap();
    append_cmd(&mut store, &mut advanced, restored.command, restored.legacy);

    // Graph edge command (triggers the EdgeState check in prepare_graph_with).
    let (edge_cmd_id, edge_deps) = advanced.next_graph(DEV_A).unwrap();
    let edge_cmd = Command {
        version: ENVELOPE_VERSION,
        library: LIB,
        id: edge_cmd_id,
        dependencies: edge_deps,
        changes: vec![
            EdgeCommand::CreateKind {
                id: Creation {
                    operation: edge_cmd_id,
                    slot: 0,
                },
                label: "Supports".into(),
            }
            .to_subchange()
            .unwrap(),
        ],
        legacy: Vec::new(),
    };
    append_cmd(&mut store, &mut advanced, edge_cmd, Vec::new());

    // Final graph replay from the incrementally advanced history matches a
    // fresh full read of the journal.
    let fresh = store.graph_history().unwrap();
    assert_eq!(advanced, fresh);
    assert_eq!(
        ItemGraph::replay(&advanced).unwrap(),
        ItemGraph::replay(&fresh).unwrap()
    );
}

#[cfg(feature = "runtime")]
mod runtime_counts {
    use std::fs;
    use std::path::Path;

    use grimoire_brain::bounded_store::PagedBrain;
    use grimoire_brain::graph::items::PlacementId;
    use grimoire_brain::model::Place;

    use super::history_reads;

    const DEVICE: u64 = 123;
    const OTHER: u64 = 456;

    fn updates(root: &Path) -> Vec<Vec<u8>> {
        let mut paths: Vec<_> = fs::read_dir(root.join("journal"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "update"))
            .collect();
        paths.sort();
        paths
            .into_iter()
            .map(|path| fs::read(path).unwrap()[32..].to_vec())
            .collect()
    }

    /// One Outline placement edit reads the journal history at most once when
    /// cold and zero times once warm, while reload and import still run full
    /// validation.
    #[test]
    fn outline_placement_edit_reads_history_once_r123() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("store");
        let mut brain = PagedBrain::open(&root, DEVICE).unwrap();
        let a = brain.create_note_with_text(Place::default(), "A").unwrap();
        let b = brain.create_note_with_text(Place::default(), "B").unwrap();
        let c = brain.create_note_with_text(Place::default(), "C").unwrap();
        brain.place_existing(c, Some(a), None).unwrap();
        drop(brain);

        // Cold open + first placement edit: exactly 1 full history read.
        let mut brain = PagedBrain::open(&root, DEVICE).unwrap();
        let (_, cold_reads) = history_reads(|| {
            brain
                .move_placement(PlacementId::Legacy(b), None, None)
                .unwrap()
        });
        assert_eq!(
            cold_reads, 1,
            "cold placement edit should read history once, not re-read in prepare_graph"
        );

        // Subsequent placement edits on a warm cache: 0 full history reads.
        let (placed, warm_place_reads) =
            history_reads(|| brain.place_existing(b, Some(a), None).unwrap());
        assert_eq!(
            warm_place_reads, 0,
            "warm place_existing should reuse cached history"
        );

        let (removed, warm_remove_reads) =
            history_reads(|| brain.remove_placement(placed.placement.unwrap()).unwrap());
        assert_eq!(
            warm_remove_reads, 0,
            "warm remove_placement should reuse cached history"
        );

        let (_, warm_undo_reads) =
            history_reads(|| brain.undo_change(removed.undo.unwrap()).unwrap());
        assert_eq!(
            warm_undo_reads, 0,
            "warm undo_change should reuse cached history"
        );

        // Import from another device invalidates the cached history, so the
        // next graph read performs full validation (1 read).
        let peer_dir = tempfile::tempdir().unwrap();
        let peer_root = peer_dir.path().join("peer");
        let mut peer = PagedBrain::open(&peer_root, OTHER).unwrap();
        for update in updates(&root) {
            peer.import(&update).unwrap();
        }
        let before_count = updates(&peer_root).len();
        peer.create_note_with_text(Place::default(), "From peer")
            .unwrap();
        let peer_updates = updates(&peer_root);
        for update in &peer_updates[before_count..] {
            brain.import(update).unwrap();
        }
        let (_, post_import_reads) =
            history_reads(|| brain.outline_children(None, 0, 120).unwrap());
        assert_eq!(
            post_import_reads, 1,
            "import must trigger full history validation on the next graph read"
        );

        // Reloading from disk starts cold and validates once on the next edit.
        drop(brain);
        let mut reloaded = PagedBrain::open(&root, DEVICE).unwrap();
        let (_, reload_reads) = history_reads(|| {
            reloaded
                .move_placement(PlacementId::Legacy(b), None, Some(PlacementId::Legacy(a)))
                .unwrap()
        });
        assert_eq!(
            reload_reads, 1,
            "reload must trigger full history validation on the next edit"
        );
    }
}
