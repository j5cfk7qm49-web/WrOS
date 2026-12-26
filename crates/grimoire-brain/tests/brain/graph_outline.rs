#![cfg(test)]
#![cfg(feature = "runtime")]
//! Brain session 10: the terminal Outline's placement actions on `PagedBrain`.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use grimoire_brain::bounded_store::{OutlineEntry, PagedBrain};
use grimoire_brain::graph::items::{ItemGraph, ItemStatus, PlacementId};
use grimoire_brain::loro_store::PagedLoroStore;
use grimoire_brain::model::{NodeId, Place};
use grimoire_brain::storage::Journal;

use crate::common::today;

const DEVICE: u64 = 7;

fn titles(entries: &[OutlineEntry]) -> Vec<String> {
    entries.iter().map(|entry| entry.row.body.clone()).collect()
}

fn children(brain: &mut PagedBrain, parent: Option<NodeId>) -> Vec<OutlineEntry> {
    brain.outline_children(parent, 0, 120).unwrap()
}

fn placement_of(entries: &[OutlineEntry], body: &str) -> PlacementId {
    entries
        .iter()
        .find(|entry| entry.row.body == body)
        .map(|entry| entry.placement)
        .unwrap()
}

fn command_count(root: &Path) -> usize {
    let journal = Journal::<PagedLoroStore>::open(root, DEVICE).unwrap();
    journal.graph_history().unwrap().commands.len()
}

/// Today with an interview note, and a named project page.
struct Fixture {
    _dir: tempfile::TempDir,
    root: std::path::PathBuf,
    brain: PagedBrain,
    today: NodeId,
    project: NodeId,
    interview: NodeId,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("store");
        let mut brain = PagedBrain::open(&root, DEVICE).unwrap();
        let today = brain.ensure_today(today()).unwrap();
        let project = brain
            .create_note_with_text(Place::default(), "Project page")
            .unwrap();
        let interview = brain
            .create_note_with_text(
                Place {
                    parent: Some(today),
                    after: None,
                },
                "Interview with Ana",
            )
            .unwrap();
        Self {
            _dir: dir,
            root,
            brain,
            today,
            project,
            interview,
        }
    }

    fn reopen(&mut self) {
        let temporary =
            PagedBrain::open(self._dir.path().join("spare").as_path(), DEVICE + 1).unwrap();
        drop(std::mem::replace(&mut self.brain, temporary));
        self.brain = PagedBrain::open(&self.root, DEVICE).unwrap();
    }

    fn commands(&mut self) -> usize {
        let temporary =
            PagedBrain::open(self._dir.path().join("spare").as_path(), DEVICE + 1).unwrap();
        drop(std::mem::replace(&mut self.brain, temporary));
        let count = command_count(&self.root);
        self.brain = PagedBrain::open(&self.root, DEVICE).unwrap();
        count
    }
}

const OTHER: u64 = 8;

/// Every update in a library's journal, without its checksum.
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

fn visits<T>(work: impl FnOnce() -> T) -> (T, u64) {
    let before = ItemGraph::route_visits_on_this_thread();
    let value = work();
    (value, ItemGraph::route_visits_on_this_thread() - before)
}

/// A note `layers` deep in which every note sits under both notes of the
/// layer above it, so the last note has 2^layers routes from the root.
struct Layered {
    _dir: tempfile::TempDir,
    brain: PagedBrain,
    last: NodeId,
    last_parent: NodeId,
}

fn layered(layers: usize) -> Layered {
    let dir = tempfile::tempdir().unwrap();
    let mut brain = PagedBrain::open(&dir.path().join("store"), DEVICE).unwrap();
    let mut pair = [
        brain
            .create_note_with_text(Place::default(), "L0 left")
            .unwrap(),
        brain
            .create_note_with_text(Place::default(), "L0 right")
            .unwrap(),
    ];
    let mut above = pair;
    for layer in 1..=layers {
        let mut next = [pair[0]; 2];
        for (side, slot) in next.iter_mut().enumerate() {
            let title = format!("L{layer} {}", ["left", "right"][side]);
            let (node, _) = brain
                .create_placed_note(Some(pair[0]), None, &title, None, Default::default())
                .unwrap();
            brain.place_existing(node, Some(pair[1]), None).unwrap();
            *slot = node;
        }
        above = pair;
        pair = next;
    }
    Layered {
        _dir: dir,
        brain,
        last: pair[0],
        last_parent: above[1],
    }
}

#[test]
fn a_library_without_graph_commands_keeps_its_v1_reads_and_moves() {
    let mut f = Fixture::new();
    let second = f
        .brain
        .create_note_with_text(
            Place {
                parent: Some(f.today),
                after: Some(f.interview),
            },
            "Second thought",
        )
        .unwrap();
    assert!(!f.brain.graph_active());
    let rows = children(&mut f.brain, Some(f.today));
    assert_eq!(titles(&rows), ["Interview with Ana", "Second thought"]);
    assert_eq!(rows[0].placement, PlacementId::Legacy(f.interview));
    assert_eq!(titles(&children(&mut f.brain, None)), ["Project page"]);

    // A reorder to the top stays a v1 move with nothing to undo.
    let change = f
        .brain
        .move_placement(PlacementId::Legacy(second), Some(f.today), None)
        .unwrap();
    assert_eq!(change.command, None);
    assert!(!f.brain.graph_active());
    assert_eq!(
        titles(&children(&mut f.brain, Some(f.today))),
        ["Second thought", "Interview with Ana"]
    );
    assert_eq!(
        f.brain
            .placement_state(PlacementId::Legacy(second))
            .unwrap(),
        Some((second, Some(f.today)))
    );
    assert!(f.brain.unfiled(0, 32).unwrap().is_empty());
    assert_eq!(f.commands(), 0);
}

#[test]
fn a_placed_item_appears_wherever_its_shared_parent_is_unfolded() {
    let mut f = Fixture::new();
    let hub = f
        .brain
        .create_note_with_text(Place::default(), "Hub page")
        .unwrap();
    let change = f
        .brain
        .place_existing(f.interview, Some(f.project), None)
        .unwrap();
    assert!(change.command.is_some());
    assert!(f.brain.graph_active());
    assert_eq!(f.commands(), 1, "one user command, published once");

    // The project page is placed under the hub too, so it is a shared parent.
    let first = f
        .brain
        .place_existing(f.project, Some(hub), None)
        .unwrap()
        .placement
        .unwrap();
    assert!(matches!(first, PlacementId::Created(_)));
    assert_eq!(f.commands(), 2);

    let under_project = children(&mut f.brain, Some(f.project));
    assert_eq!(titles(&under_project), ["Interview with Ana"]);
    assert!(
        children(&mut f.brain, Some(f.today))
            .iter()
            .any(|entry| entry.row.id == f.interview)
    );
    let under_hub = children(&mut f.brain, Some(hub));
    assert_eq!(titles(&under_hub), ["Project page"]);
    assert!(under_hub[0].row.has_children);

    // Editing through either location changes the one item.
    f.brain
        .set_note(f.interview, "Interview with Ana, revised")
        .unwrap();
    assert_eq!(
        titles(&children(&mut f.brain, Some(f.project))),
        ["Interview with Ana, revised"]
    );

    // Named pages still list each page once; the project page is now also
    // under the hub.
    assert_eq!(
        titles(&children(&mut f.brain, None)),
        ["Project page", "Hub page"]
    );

    let locations = f.brain.locations(f.interview).unwrap();
    assert_eq!(locations.len(), 2);
    let today = locations
        .iter()
        .find(|location| location.parent == Some(f.today))
        .unwrap();
    assert_eq!(today.routes.len(), 1);
    assert_eq!(today.routes[0][0].title, "Today 2026-12-11");
    let project = locations
        .iter()
        .find(|location| location.parent == Some(f.project))
        .unwrap();
    assert_eq!(project.parent_title, "Project page");
    // Through Pages, and through the hub.
    assert_eq!(project.routes.len(), 2);
    for route in &project.routes {
        assert_eq!(route.last().unwrap().item, f.interview);
        let placements: Vec<_> = route.iter().map(|step| step.placement).collect();
        assert!(
            f.brain
                .refresh_route(&placements, f.interview)
                .unwrap()
                .valid
        );
    }

    // A self-placement or a path back to the parent is refused.
    assert!(f.brain.place_existing(hub, Some(f.project), None).is_err());
    assert!(
        f.brain
            .place_existing(f.project, Some(f.project), None)
            .is_err()
    );
    assert_eq!(f.commands(), 2);

    // The shared outline survives a reopen with its cache rebuilt.
    f.reopen();
    assert_eq!(
        titles(&children(&mut f.brain, Some(f.project))),
        ["Interview with Ana, revised"]
    );
}

#[test]
fn removing_one_placement_keeps_the_others_and_undo_brings_it_back() {
    let mut f = Fixture::new();
    f.brain
        .place_existing(f.interview, Some(f.project), None)
        .unwrap();
    let hub = f
        .brain
        .create_note_with_text(Place::default(), "Hub page")
        .unwrap();
    f.brain.place_existing(f.project, Some(hub), None).unwrap();

    let project_rows = children(&mut f.brain, Some(f.project));
    let shared = placement_of(&project_rows, "Interview with Ana");
    let preview = f.brain.removal_preview(shared).unwrap();
    assert_eq!(preview.parent, Some(f.project));
    assert_eq!(preview.parent_title, "Project page");
    assert_eq!(preview.parent_routes, 2, "the project page is shared");
    assert_eq!(preview.other_locations, 1);

    let removal = f.brain.remove_placement(shared).unwrap();
    assert!(children(&mut f.brain, Some(f.project)).is_empty());
    assert_eq!(
        titles(&children(&mut f.brain, Some(f.today))),
        ["Interview with Ana"]
    );
    assert_eq!(f.brain.placement_state(shared).unwrap(), None);
    assert!(f.brain.note(f.interview).unwrap().is_some());

    f.brain
        .undo_placement_change(removal.command.unwrap())
        .unwrap();
    assert_eq!(
        titles(&children(&mut f.brain, Some(f.project))),
        ["Interview with Ana"]
    );
    assert_eq!(
        f.brain.placement_state(shared).unwrap(),
        Some((f.interview, Some(f.project)))
    );

    // Removing the last placement leaves the item in Unfiled.
    let today_rows = children(&mut f.brain, Some(f.today));
    f.brain
        .remove_placement(placement_of(&today_rows, "Interview with Ana"))
        .unwrap();
    f.brain.remove_placement(shared).unwrap();
    assert_eq!(
        f.brain.item_status(f.interview).unwrap(),
        ItemStatus::Unfiled
    );
    let unfiled = f.brain.unfiled(0, 32).unwrap();
    assert_eq!(unfiled.len(), 1);
    assert_eq!(unfiled[0].id, f.interview);
    assert!(f.brain.note(f.interview).unwrap().is_some());
    // Refiling from Unfiled is an ordinary placement.
    f.brain
        .place_existing(f.interview, Some(f.today), None)
        .unwrap();
    assert!(f.brain.unfiled(0, 32).unwrap().is_empty());
}

#[test]
fn delete_everywhere_counts_placements_hides_the_item_and_restores() {
    let mut f = Fixture::new();
    let child = f
        .brain
        .create_note_with_text(
            Place {
                parent: Some(f.interview),
                after: None,
            },
            "A quote from the interview",
        )
        .unwrap();
    f.brain
        .place_existing(f.interview, Some(f.project), None)
        .unwrap();

    let preview = f.brain.delete_preview(f.interview).unwrap();
    assert_eq!(preview.placements, 2);
    assert_eq!(preview.children, 1);
    assert_eq!(preview.title, "Interview with Ana");

    let before = f.commands();
    let deletion = f.brain.delete_everywhere(f.interview).unwrap();
    assert_eq!(f.commands(), before + 1);
    assert!(children(&mut f.brain, Some(f.today)).is_empty());
    assert!(children(&mut f.brain, Some(f.project)).is_empty());
    assert_eq!(f.brain.note(f.interview).unwrap(), None);
    assert_eq!(
        f.brain.item_status(f.interview).unwrap(),
        ItemStatus::Deleted
    );
    assert!(f.brain.delete_preview(f.interview).is_err());
    // The child keeps its identity and is reachable from Unfiled.
    let unfiled = f.brain.unfiled(0, 32).unwrap();
    assert_eq!(
        unfiled.iter().map(|row| row.id).collect::<Vec<_>>(),
        [child]
    );
    assert_eq!(
        f.brain.note(child).unwrap().as_deref(),
        Some("A quote from the interview")
    );

    // Go back reads one compatible outline without the deleted item.
    let v1 = f.brain.project().unwrap();
    assert!(!v1.is_visible(f.interview));
    assert!(v1.is_visible(child));

    f.brain
        .undo_placement_change(deletion.command.unwrap())
        .unwrap();
    assert_eq!(
        titles(&children(&mut f.brain, Some(f.project))),
        ["Interview with Ana"]
    );
    assert!(f.brain.project().unwrap().is_visible(f.interview));

    // Delete again, then restore through the item.
    f.brain.delete_everywhere(f.interview).unwrap();
    f.brain.restore_item(f.interview).unwrap();
    assert_eq!(
        titles(&children(&mut f.brain, Some(f.today))),
        ["Interview with Ana"]
    );
    assert_eq!(
        titles(&children(&mut f.brain, Some(f.project))),
        ["Interview with Ana"]
    );
    assert!(f.brain.restore_item(f.interview).is_err());
}

#[test]
fn indent_outdent_and_reorder_publish_graph_moves_with_v1_mirrors() {
    let mut f = Fixture::new();
    let second = f
        .brain
        .create_note_with_text(
            Place {
                parent: Some(f.today),
                after: Some(f.interview),
            },
            "Second thought",
        )
        .unwrap();
    // Activate the graph with a shared placement elsewhere.
    f.brain
        .place_existing(f.interview, Some(f.project), None)
        .unwrap();
    let rows = children(&mut f.brain, Some(f.today));
    let interview_here = placement_of(&rows, "Interview with Ana");
    let second_here = placement_of(&rows, "Second thought");

    // Indent the second thought under the interview (Tab).
    let change = f
        .brain
        .move_placement(second_here, Some(f.interview), None)
        .unwrap();
    assert!(change.command.is_some());
    assert_eq!(
        titles(&children(&mut f.brain, Some(f.today))),
        ["Interview with Ana"]
    );
    // The interview is shared, so its child appears under the project too.
    assert_eq!(
        titles(&children(&mut f.brain, Some(f.interview))),
        ["Second thought"]
    );
    assert!(children(&mut f.brain, Some(f.project))[0].row.has_children);
    // The move of a v1 placement is mirrored for Go back.
    assert_eq!(f.brain.project().unwrap().parent(second), Some(f.interview));

    // Outdent (Shift-Tab) back after the interview, then reorder above it.
    f.brain
        .move_placement(second_here, Some(f.today), Some(interview_here))
        .unwrap();
    assert_eq!(
        titles(&children(&mut f.brain, Some(f.today))),
        ["Interview with Ana", "Second thought"]
    );
    f.brain
        .move_placement(second_here, Some(f.today), None)
        .unwrap();
    assert_eq!(
        titles(&children(&mut f.brain, Some(f.today))),
        ["Second thought", "Interview with Ana"]
    );
    // Go back sees the same order: v1's mirror puts the note first.
    assert_eq!(
        f.brain.project().unwrap().children(Some(f.today)),
        [second, f.interview]
    );
    // A move into its own child is refused.
    assert!(
        f.brain
            .move_placement(interview_here, Some(second), None)
            .is_ok()
    );
    assert!(
        f.brain
            .move_placement(second_here, Some(f.interview), None)
            .is_err()
    );

    // The older v1 move call routes through the graph once it is active,
    // and keeps v1's meaning: no anchor appends.
    f.brain
        .move_note(
            f.interview,
            Place {
                parent: Some(f.today),
                after: Some(second),
            },
        )
        .unwrap();
    assert_eq!(
        titles(&children(&mut f.brain, Some(f.today))),
        ["Second thought", "Interview with Ana"]
    );
    f.brain
        .move_note(
            second,
            Place {
                parent: Some(f.today),
                after: None,
            },
        )
        .unwrap();
    assert_eq!(
        titles(&children(&mut f.brain, Some(f.today))),
        ["Interview with Ana", "Second thought"]
    );
}

#[test]
fn new_notes_after_activation_take_graph_positions_and_keep_cards() {
    let mut f = Fixture::new();
    f.brain
        .place_existing(f.interview, Some(f.project), None)
        .unwrap();
    let rows = children(&mut f.brain, Some(f.project));
    let anchor = placement_of(&rows, "Interview with Ana");
    let (node, placement) = f
        .brain
        .create_placed_note(
            Some(f.project),
            Some(anchor),
            "Capital of France :: Paris",
            None,
            BTreeSet::new(),
        )
        .unwrap();
    assert_eq!(placement, PlacementId::Legacy(node));
    assert_eq!(
        titles(&children(&mut f.brain, Some(f.project))),
        ["Interview with Ana", "Capital of France :: Paris"]
    );
    assert_eq!(f.brain.due_cards(i64::MAX / 2, None).unwrap().count, 1);
    // Go back sees the new note in its compatible location.
    assert!(f.brain.project().unwrap().is_visible(node));

    // An ordinary v1 edit after graph commands allocates its clock above
    // them, so a reopened library replays in the same order.
    f.brain.set_note(node, "Capital of Italy :: Rome").unwrap();
    f.reopen();
    assert_eq!(
        titles(&children(&mut f.brain, Some(f.project))),
        ["Interview with Ana", "Capital of Italy :: Rome"]
    );
}

#[test]
fn a_stale_route_falls_back_to_its_closest_surviving_ancestor() {
    let mut f = Fixture::new();
    let quote = f
        .brain
        .create_note_with_text(
            Place {
                parent: Some(f.interview),
                after: None,
            },
            "A quote",
        )
        .unwrap();
    let today_route = children(&mut f.brain, None);
    assert!(today_route.iter().all(|entry| entry.row.id != f.today));
    let route = vec![
        PlacementId::Legacy(f.today),
        PlacementId::Legacy(f.interview),
        PlacementId::Legacy(quote),
    ];
    assert!(f.brain.refresh_route(&route, quote).unwrap().valid);
    f.brain
        .remove_placement(PlacementId::Legacy(f.interview))
        .unwrap();
    let refreshed = f.brain.refresh_route(&route, quote).unwrap();
    assert!(!refreshed.valid);
    assert_eq!(refreshed.surviving_ancestor, [PlacementId::Legacy(f.today)]);
}

// Round 109: Go back order and the bounded refresh after publishing.
fn counts() -> std::collections::BTreeMap<&'static str, u64> {
    PagedBrain::refresh_counts()
}

/// The titles under today and the project page, as the Outline shows them.
fn outline(brain: &mut PagedBrain, f_today: NodeId, f_project: NodeId) -> Vec<Vec<String>> {
    vec![
        titles(&children(brain, Some(f_today))),
        titles(&children(brain, Some(f_project))),
    ]
}

/// Close the Brain, open the library as the v1 reader alone, and return the
/// order it shows under `parent`.
fn go_back_order(f: &mut Fixture, parent: NodeId) -> Vec<NodeId> {
    let temporary = PagedBrain::open(f._dir.path().join("spare").as_path(), DEVICE + 1).unwrap();
    drop(std::mem::replace(&mut f.brain, temporary));
    let order = Journal::<PagedLoroStore>::open(&f.root, DEVICE)
        .unwrap()
        .project()
        .unwrap()
        .children(Some(parent));
    f.brain = PagedBrain::open(&f.root, DEVICE).unwrap();
    order
}

#[test]
fn a_note_created_first_is_first_for_go_back() {
    let mut f = Fixture::new();
    f.brain
        .place_existing(f.interview, Some(f.project), None)
        .unwrap();
    let (node, _) = f
        .brain
        .create_placed_note(Some(f.today), None, "Opening line", None, BTreeSet::new())
        .unwrap();
    assert_eq!(
        titles(&children(&mut f.brain, Some(f.today))),
        ["Opening line", "Interview with Ana"]
    );
    let today = f.today;
    assert_eq!(go_back_order(&mut f, today), [node, f.interview]);
}

#[test]
fn a_graph_command_after_a_large_history_publishes_its_delta() {
    let mut f = Fixture::new();
    let mut last = f.interview;
    for index in 0..400 {
        last = f
            .brain
            .create_note_with_text(
                Place {
                    parent: Some(f.today),
                    after: Some(last),
                },
                &format!("Thought {index}"),
            )
            .unwrap();
    }
    f.brain
        .place_existing(f.interview, Some(f.project), None)
        .unwrap();
    // One cold read after activation loads the history once.
    let before_rows = children(&mut f.brain, Some(f.today));
    assert_eq!(before_rows.len(), 120);
    let start = counts();

    let (opening, opening_at) = f
        .brain
        .create_placed_note(Some(f.today), None, "Opening line", None, BTreeSet::new())
        .unwrap();
    assert!(f.brain.view_is_current().unwrap());
    let thought = placement_of(&children(&mut f.brain, Some(f.today)), "Thought 3");
    f.brain
        .move_placement(thought, Some(f.today), None)
        .unwrap();
    assert!(f.brain.view_is_current().unwrap());
    f.brain
        .move_placement(opening_at, Some(f.project), None)
        .unwrap();
    let (node, _) = f
        .brain
        .create_placed_note(Some(f.project), None, "Plan", None, BTreeSet::new())
        .unwrap();
    f.brain
        .place_existing(node, Some(f.today), Some(thought))
        .unwrap();
    f.brain.remove_placement(opening_at).unwrap();
    assert!(f.brain.view_is_current().unwrap());
    let shown = outline(&mut f.brain, f.today, f.project);
    let end = counts();

    // No command reloaded the history, replayed it or rebuilt the view.
    for key in [
        "history_loads",
        "graph_full_replays",
        "view_left_stale",
        "graph_replays_in_memory",
    ] {
        assert_eq!(end[key], start[key], "{key} changed");
    }
    assert_eq!(end["view_advances"] - start["view_advances"], 6);
    assert_eq!(end["graph_advances"] - start["graph_advances"], 6);
    assert_eq!(end["view_left_stale"], start["view_left_stale"]);

    assert_eq!(shown[0][..3], ["Thought 3", "Plan", "Interview with Ana"]);
    assert_eq!(shown[1], ["Plan", "Interview with Ana"]);
    assert_eq!(f.brain.item_status(opening).unwrap(), ItemStatus::Unfiled);
    // A full rebuild from the journal shows the same outline and Go back
    // shows the same order.
    f.reopen();
    assert_eq!(outline(&mut f.brain, f.today, f.project), shown);
    let today = f.today;
    let go_back = go_back_order(&mut f, today);
    // The second placement of "Plan" is graph-only; v1 shows the note once,
    // under the project.
    assert_eq!(go_back[..2], [placement_node(thought), f.interview]);
}

fn placement_node(placement: PlacementId) -> NodeId {
    match placement {
        PlacementId::Legacy(node) => node,
        PlacementId::Created(_) => panic!("expected a v1 placement"),
    }
}

/// A Brain with the graph active and a few placement commands published.
fn published() -> (Fixture, Vec<Vec<String>>, usize) {
    let mut f = Fixture::new();
    f.brain
        .place_existing(f.interview, Some(f.project), None)
        .unwrap();
    f.brain
        .create_placed_note(Some(f.today), None, "Opening line", None, BTreeSet::new())
        .unwrap();
    let rows = children(&mut f.brain, Some(f.today));
    f.brain
        .move_placement(
            placement_of(&rows, "Interview with Ana"),
            Some(f.today),
            None,
        )
        .unwrap();
    let shown = outline(&mut f.brain, f.today, f.project);
    let commands = f.commands();
    (f, shown, commands)
}

fn view_db(f: &Fixture) -> rusqlite::Connection {
    let db = rusqlite::Connection::open(f.root.join("live.sqlite")).unwrap();
    db.busy_timeout(std::time::Duration::from_secs(5)).unwrap();
    db
}

#[test]
fn losing_the_view_cache_keeps_the_journal_and_rebuilds_the_outline() {
    let (mut f, shown, commands) = published();
    let temporary = PagedBrain::open(f._dir.path().join("spare").as_path(), DEVICE + 1).unwrap();
    drop(std::mem::replace(&mut f.brain, temporary));
    for name in ["live.sqlite", "live.sqlite-wal", "live.sqlite-shm"] {
        let _ = std::fs::remove_file(f.root.join(name));
    }
    f.brain = PagedBrain::open(&f.root, DEVICE).unwrap();
    assert_eq!(outline(&mut f.brain, f.today, f.project), shown);
    assert_eq!(f.commands(), commands);
}

#[test]
fn a_save_while_another_connection_has_the_view_stale_keeps_the_journal() {
    let (mut f, _, commands) = published();
    // Another connection has started over on the view: its stamp is stale.
    view_db(&f)
        .execute("UPDATE view_state SET stamp=x'00' WHERE singleton=1", [])
        .unwrap();
    let start = counts();
    f.brain
        .create_placed_note(
            Some(f.project),
            None,
            "Saved meanwhile",
            None,
            BTreeSet::new(),
        )
        .unwrap();
    // The command first finished the view from the journal, then saved and
    // applied its delta to the finished view.
    assert_eq!(counts()["view_advances"], start["view_advances"] + 1);
    assert!(f.brain.view_is_current().unwrap());
    assert_eq!(
        titles(&children(&mut f.brain, Some(f.project))),
        ["Saved meanwhile", "Interview with Ana"]
    );
    assert_eq!(f.commands(), commands + 1);
}

#[test]
fn a_restart_mid_rebuild_keeps_the_journal_and_reads_the_outline() {
    let (mut f, shown, commands) = published();
    let temporary = PagedBrain::open(f._dir.path().join("spare").as_path(), DEVICE + 1).unwrap();
    drop(std::mem::replace(&mut f.brain, temporary));
    // The process stopped part way through a rebuild of the view.
    view_db(&f)
        .execute_batch(
            "BEGIN;
             DELETE FROM live_outline WHERE rowid % 2 = 0;
             UPDATE view_state SET stamp=x'00' WHERE singleton=1;
             COMMIT;",
        )
        .unwrap();
    f.brain = PagedBrain::open(&f.root, DEVICE).unwrap();
    assert_eq!(outline(&mut f.brain, f.today, f.project), shown);
    assert_eq!(f.commands(), commands);
}

#[test]
fn a_view_write_failure_after_the_save_keeps_the_journal_and_rebuilds() {
    // Low space or a busy cache can stop the view transaction after the
    // journal save. The command stays saved and the next read rebuilds.
    let (mut f, _, commands) = published();
    let blocker = view_db(&f);
    blocker.execute_batch("BEGIN IMMEDIATE;").unwrap();
    let start = counts();
    f.brain
        .create_placed_note(
            Some(f.project),
            None,
            "Saved while blocked",
            None,
            BTreeSet::new(),
        )
        .unwrap();
    assert_eq!(counts()["view_left_stale"], start["view_left_stale"] + 1);
    blocker.execute_batch("ROLLBACK;").unwrap();
    drop(blocker);
    assert!(!f.brain.view_is_current().unwrap());
    assert_eq!(
        titles(&children(&mut f.brain, Some(f.project))),
        ["Saved while blocked", "Interview with Ana"]
    );
    assert!(f.brain.view_is_current().unwrap());
    assert_eq!(f.commands(), commands + 1);
}

// Round 111: typing while the graph is active keeps the cached graph.
/// The journal's graph history, read with the Brain closed.
fn graph_history(f: &mut Fixture) -> grimoire_brain::graph::publication::History {
    let temporary = PagedBrain::open(f._dir.path().join("spare").as_path(), DEVICE + 1).unwrap();
    drop(std::mem::replace(&mut f.brain, temporary));
    let history = Journal::<PagedLoroStore>::open(&f.root, DEVICE)
        .unwrap()
        .graph_history()
        .unwrap();
    f.brain = PagedBrain::open(&f.root, DEVICE).unwrap();
    history
}

/// The next plain v1 edit this device would append.
fn next_edit(
    f: &mut Fixture,
    change: grimoire_brain::model::Change,
) -> grimoire_brain::model::Edit {
    let (id, dependencies) = graph_history(f).next_legacy(DEVICE).unwrap();
    grimoire_brain::model::Edit {
        id,
        dependencies,
        change,
    }
}

#[test]
fn typing_in_a_note_while_the_graph_is_active_reloads_nothing() {
    let (mut f, _, _) = published();
    // A v1 create while the graph is active replays on the next read.
    let empty = f
        .brain
        .create_note(Place {
            parent: Some(f.project),
            after: None,
        })
        .unwrap();
    let before = outline(&mut f.brain, f.today, f.project);
    let start = counts();

    f.brain
        .set_note(f.interview, "Interview with Ana and Ben")
        .unwrap();
    f.brain
        .set_note(f.interview, "Interview with Ana and Ben, notes")
        .unwrap();
    // Typing into an empty note inserts its first text.
    f.brain.set_note(empty, "A fresh line").unwrap();
    f.brain.set_link(f.interview, f.project, true).unwrap();
    assert!(f.brain.view_is_current().unwrap());
    let typed = outline(&mut f.brain, f.today, f.project);
    assert_eq!(f.brain.item_status(empty).unwrap(), ItemStatus::Live);
    let end = counts();

    for key in [
        "history_loads",
        "graph_full_replays",
        "graph_replays_in_memory",
        "graph_edits_left_stale",
        "view_left_stale",
    ] {
        assert_eq!(end[key], start[key], "{key} changed");
    }
    assert_eq!(end["graph_edit_advances"] - start["graph_edit_advances"], 4);
    assert_eq!(typed.len(), before.len());
    assert!(
        typed[0].contains(&"Interview with Ana and Ben, notes".to_owned()),
        "{typed:?}"
    );
    assert!(typed[1].contains(&"A fresh line".to_owned()), "{typed:?}");

    // A full rebuild from the journal shows the same outline, and Go back
    // shows the same order and text.
    let today = f.today;
    let order = go_back_order(&mut f, today);
    f.reopen();
    assert_eq!(outline(&mut f.brain, f.today, f.project), typed);
    assert_eq!(go_back_order(&mut f, today), order);
    let temporary = PagedBrain::open(f._dir.path().join("spare").as_path(), DEVICE + 1).unwrap();
    drop(std::mem::replace(&mut f.brain, temporary));
    let v1 = Journal::<PagedLoroStore>::open(&f.root, DEVICE)
        .unwrap()
        .project()
        .unwrap();
    assert_eq!(
        v1.body(f.interview).as_deref(),
        Some("Interview with Ana and Ben, notes")
    );
    assert_eq!(v1.body(empty).as_deref(), Some("A fresh line"));
}

#[test]
fn a_v1_edit_advances_the_graph_only_when_it_matches_a_full_replay() {
    use grimoire_brain::graph::items::ItemGraph;
    use grimoire_brain::model::Change;

    let (mut f, _, _) = published();
    let mut checked = Vec::new();
    // Run one step, then check the delta against full replays.
    let mut step = |f: &mut Fixture, name: &str, run: &dyn Fn(&mut Fixture)| {
        let before = graph_history(f);
        run(f);
        let after = graph_history(f);
        let id = *after.legacy.keys().next_back().unwrap();
        assert!(!before.legacy.contains_key(&id), "{name} appended nothing");
        let mut graph = ItemGraph::replay(&before).unwrap();
        let advanced = graph.advance_legacy(&after, id).unwrap();
        if advanced {
            assert_eq!(graph, ItemGraph::replay(&after).unwrap(), "{name}");
        } else {
            assert_eq!(graph, ItemGraph::replay(&before).unwrap(), "{name}");
        }
        checked.push((name.to_owned(), advanced));
        id
    };

    let interview = f.interview;
    let project = f.project;
    step(&mut f, "edit text", &|f| {
        f.brain.set_note(interview, "Interview, edited").unwrap();
    });
    let empty = std::cell::Cell::new(None);
    step(&mut f, "v1 create", &|f| {
        empty.set(Some(
            f.brain
                .create_note(Place {
                    parent: Some(project),
                    after: None,
                })
                .unwrap(),
        ));
    });
    let empty = empty.get().unwrap();
    let token = step(&mut f, "insert text", &|f| {
        f.brain.set_note(empty, "First words").unwrap();
    });
    step(&mut f, "link", &|f| {
        f.brain.set_link(interview, project, true).unwrap();
    });
    step(&mut f, "v1 move", &|f| {
        let edit = next_edit(
            f,
            Change::Move {
                node: empty,
                place: Place {
                    parent: Some(interview),
                    after: None,
                },
            },
        );
        f.brain.append(edit).unwrap();
    });
    let typed = step(&mut f, "edit before delete", &|f| {
        f.brain.set_note(empty, "Second words").unwrap();
    });
    step(&mut f, "v1 delete", &|f| {
        let edit = next_edit(
            f,
            Change::Delete {
                members: BTreeSet::from([empty]),
            },
        );
        f.brain.append(edit).unwrap();
    });
    // Typing that races a deletion is an item conflict: full replay.
    step(&mut f, "edit a deleted note", &|f| {
        let edit = next_edit(
            f,
            Change::EditText {
                token,
                text: "Third words".into(),
            },
        );
        f.brain.append(edit).unwrap();
    });
    step(&mut f, "v1 undo", &|f| {
        let mut edit = next_edit(f, Change::Undo { target: typed });
        // An undo names its target among its dependencies.
        edit.dependencies.insert(typed);
        f.brain.append(edit).unwrap();
    });

    assert_eq!(
        checked,
        [
            ("edit text", true),
            ("v1 create", false),
            ("insert text", true),
            ("link", true),
            ("v1 move", false),
            ("edit before delete", true),
            ("v1 delete", false),
            ("edit a deleted note", false),
            ("v1 undo", false),
        ]
        .map(|(name, advanced)| (name.to_owned(), advanced))
    );

    // The cached outline after the session equals a full rebuild.
    let shown = outline(&mut f.brain, f.today, f.project);
    let under = titles(&children(&mut f.brain, Some(interview)));
    f.reopen();
    assert_eq!(outline(&mut f.brain, f.today, f.project), shown);
    assert_eq!(titles(&children(&mut f.brain, Some(interview))), under);
}

#[test]
fn a_v1_move_or_delete_with_a_warm_graph_still_matches_a_full_replay() {
    use grimoire_brain::model::Change;

    let (mut f, _, _) = published();
    let quote = f
        .brain
        .create_note_with_text(
            Place {
                parent: Some(f.project),
                after: None,
            },
            "A quote",
        )
        .unwrap();
    let edits: [(&str, Change); 2] = [
        (
            "move",
            Change::Move {
                node: quote,
                place: Place {
                    parent: Some(f.today),
                    after: None,
                },
            },
        ),
        (
            "delete",
            Change::Delete {
                members: BTreeSet::from([quote]),
            },
        ),
    ];
    for (name, change) in edits {
        let edit = next_edit(&mut f, change);
        // Warm the cached graph, then append the v1 edit to it.
        outline(&mut f.brain, f.today, f.project);
        let start = counts();
        f.brain.append(edit).unwrap();
        let shown = outline(&mut f.brain, f.today, f.project);
        let status = f.brain.item_status(quote).unwrap();
        let end = counts();
        assert_eq!(
            end["graph_edits_left_stale"] - start["graph_edits_left_stale"],
            1,
            "{name}"
        );
        assert_eq!(end["history_loads"] - start["history_loads"], 1, "{name}");
        f.reopen();
        assert_eq!(outline(&mut f.brain, f.today, f.project), shown, "{name}");
        assert_eq!(f.brain.item_status(quote).unwrap(), status, "{name}");
    }
    assert_eq!(f.brain.item_status(quote).unwrap(), ItemStatus::Deleted);
}

/// Round 111, gap 2: how long the first Outline read takes after opening a
/// large library. Run in release:
/// `cargo test -p grimoire-brain --features runtime --release --test
/// graph_outline -- --ignored --nocapture cold_open`.
#[test]
#[ignore = "builds 5,000 notes; run in release to measure the cold open"]
fn cold_open_of_a_large_library_is_measured() {
    use std::time::Instant;

    use grimoire_brain::graph::items::ItemGraph;

    const NOTES: usize = 5_000;
    const COMMANDS: usize = 300;
    let mut f = Fixture::new();
    let built = Instant::now();
    let mut notes = Vec::with_capacity(NOTES);
    let mut last = f.interview;
    for index in 0..NOTES {
        // Ten pages of notes under today, each holding the rest in order.
        let parent = if index % 500 == 0 {
            Some(f.today)
        } else {
            Some(notes[index - index % 500])
        };
        let after = if index % 500 == 0 { Some(last) } else { None };
        let node = f
            .brain
            .create_note_with_text(Place { parent, after }, &format!("Note {index}"))
            .unwrap();
        if index % 500 == 0 {
            last = node;
        }
        notes.push(node);
    }
    for index in 0..COMMANDS {
        let item = notes[(index * 7 + 1) % NOTES];
        if index % 2 == 0 {
            f.brain.place_existing(item, Some(f.project), None).unwrap();
        } else {
            let rows = children(&mut f.brain, Some(f.project));
            let moving = rows.last().unwrap().placement;
            f.brain
                .move_placement(moving, Some(f.project), None)
                .unwrap();
        }
    }
    // Optional typing history: `R111_EDITS_PER_NOTE` saves per note.
    let edits: usize = std::env::var("R111_EDITS_PER_NOTE")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(0);
    for round in 0..edits {
        for (index, &note) in notes.iter().enumerate() {
            f.brain
                .set_note(note, &format!("Note {index}, draft {round}"))
                .unwrap();
        }
    }
    let build = built.elapsed();
    let expected = outline(&mut f.brain, f.today, f.project);

    // Cold open with the outline view still current: the graph replays.
    f.reopen();
    let start = Instant::now();
    let first = children(&mut f.brain, Some(f.today));
    let cold_graph = start.elapsed();
    let start = Instant::now();
    children(&mut f.brain, Some(f.project));
    let warm = start.elapsed();
    assert_eq!(first.len(), 11);
    assert_eq!(outline(&mut f.brain, f.today, f.project), expected);

    // Cold open after losing the view cache: the view and graph rebuild.
    let temporary = PagedBrain::open(f._dir.path().join("spare").as_path(), DEVICE + 1).unwrap();
    drop(std::mem::replace(&mut f.brain, temporary));
    let start = Instant::now();
    let journal = Journal::<PagedLoroStore>::open(&f.root, DEVICE).unwrap();
    let journal_open = start.elapsed();
    let start = Instant::now();
    let history = journal.graph_history().unwrap();
    let history_load = start.elapsed();
    let start = Instant::now();
    ItemGraph::replay(&history).unwrap();
    let replay = start.elapsed();
    let start = Instant::now();
    journal.project().unwrap();
    let project = start.elapsed();
    drop(journal);
    for name in ["live.sqlite", "live.sqlite-wal", "live.sqlite-shm"] {
        let _ = std::fs::remove_file(f.root.join(name));
    }
    let start = Instant::now();
    f.brain = PagedBrain::open(&f.root, DEVICE).unwrap();
    let open = start.elapsed();
    let start = Instant::now();
    children(&mut f.brain, Some(f.today));
    let cold_view = start.elapsed();
    assert_eq!(outline(&mut f.brain, f.today, f.project), expected);

    eprintln!(
        "cold open, {NOTES} notes, {COMMANDS} graph commands, {} legacy edits:\n\
         build {build:?}\n\
         first read, view current: {cold_graph:?} (next read {warm:?})\n\
         open after losing the view: {open:?}; first read: {cold_view:?}\n\
         parts: journal open {journal_open:?}, graph history {history_load:?}, \
         item replay {replay:?}, v1 project {project:?}",
        history.legacy.len(),
    );
}

/// 4906668743: Delete and graph moves count the parent's routes without
/// building them. The parent here has 2^22 routes.
#[test]
fn removal_preview_counts_millions_of_parent_routes_quickly_r112() {
    let mut l = layered(23);
    let rows = children(&mut l.brain, Some(l.last_parent));
    let placement = placement_of(&rows, "L23 left");
    let (preview, visited) = visits(|| l.brain.removal_preview(placement).unwrap());
    assert_eq!(preview.parent_routes, 1 << 22);
    assert!(visited < 10_000, "visited {visited} placements");
}

/// 4906668749: Item locations lists a page of routes and counts the rest.
/// The note here has 2^23 routes.
#[test]
fn item_locations_page_their_routes_and_count_the_rest_r112() {
    let mut l = layered(23);
    let (locations, visited) = visits(|| l.brain.locations_page(l.last, 24).unwrap());
    assert_eq!(locations.len(), 2);
    let total: u64 = locations.iter().map(|location| location.route_count).sum();
    assert_eq!(total, 1 << 23);
    let listed: usize = locations.iter().map(|location| location.routes.len()).sum();
    assert_eq!(listed, 24);
    assert!(visited < 10_000, "visited {visited} placements");
    // Every listed route ends at the note.
    for location in &locations {
        for route in &location.routes {
            assert_eq!(route.last().unwrap().item, l.last);
        }
    }
}

/// 4906668733: returning to the Outline checks the breadcrumb without
/// listing the note's other routes.
#[test]
fn checking_a_breadcrumb_does_not_list_other_routes_r112() {
    let mut l = layered(22);
    let locations = l.brain.locations_page(l.last, 1).unwrap();
    let route: Vec<PlacementId> = locations[0].routes[0]
        .iter()
        .map(|step| step.placement)
        .collect();
    let (check, visited) = visits(|| l.brain.check_route(&route, l.last).unwrap());
    assert!(check.valid);
    assert_eq!(check.surviving_ancestor, route);
    assert!(visited < 10_000, "visited {visited} placements");
}

/// 4906653575: Item locations skips branches that cannot reach the note.
#[test]
fn item_locations_skip_unrelated_branches_r112() {
    let mut l = layered(20);
    let today = l.brain.ensure_today(today()).unwrap();
    let note = l
        .brain
        .create_note_with_text(
            Place {
                parent: Some(today),
                after: None,
            },
            "Lonely note",
        )
        .unwrap();
    let (locations, visited) = visits(|| l.brain.locations(note).unwrap());
    assert_eq!(locations.len(), 1);
    assert_eq!(locations[0].routes.len(), 1);
    assert_eq!(locations[0].route_count, 1);
    assert!(visited < 100, "visited {visited} placements");
}

/// 4906653593: two devices that each publish the first graph command of a
/// shared v1 library keep one library identity.
#[test]
fn two_devices_publishing_first_keep_one_library_r112() {
    let dir = tempfile::tempdir().unwrap();
    let (root_a, root_b) = (dir.path().join("a"), dir.path().join("b"));
    let mut a = PagedBrain::open(&root_a, DEVICE).unwrap();
    let today = a.ensure_today(today()).unwrap();
    let project = a
        .create_note_with_text(Place::default(), "Project page")
        .unwrap();
    let interview = a
        .create_note_with_text(
            Place {
                parent: Some(today),
                after: None,
            },
            "Interview with Ana",
        )
        .unwrap();
    let mut b = PagedBrain::open(&root_b, OTHER).unwrap();
    for update in updates(&root_a) {
        b.import(&update).unwrap();
    }
    assert!(!a.graph_active() && !b.graph_active());

    // Each device places a note before seeing the other's command.
    a.place_existing(interview, Some(project), None).unwrap();
    b.place_existing(project, Some(today), None).unwrap();
    for update in updates(&root_b) {
        a.import(&update).unwrap();
    }
    for update in updates(&root_a) {
        b.import(&update).unwrap();
    }

    for brain in [&mut a, &mut b] {
        let rows = brain
            .outline_children(Some(project), 0, 120)
            .expect("Outline reads after both devices published");
        assert_eq!(titles(&rows), ["Interview with Ana"]);
        let today_rows = brain.outline_children(Some(today), 0, 120).unwrap();
        assert!(titles(&today_rows).contains(&"Project page".to_owned()));
    }
}

/// 4906668900: a move in a library still on v1 can be undone.
#[test]
fn a_v1_move_can_be_undone_r112() {
    let dir = tempfile::tempdir().unwrap();
    let mut brain = PagedBrain::open(&dir.path().join("store"), DEVICE).unwrap();
    let today = brain.ensure_today(today()).unwrap();
    let first = brain
        .create_note_with_text(
            Place {
                parent: Some(today),
                after: None,
            },
            "First",
        )
        .unwrap();
    let second = brain
        .create_note_with_text(
            Place {
                parent: Some(today),
                after: Some(first),
            },
            "Second",
        )
        .unwrap();
    // Tab: tuck Second under First.
    let change = brain
        .move_placement(PlacementId::Legacy(second), Some(first), None)
        .unwrap();
    assert!(!brain.graph_active());
    assert_eq!(titles(&children(&mut brain, Some(today))), ["First"]);
    let undo = change
        .undo
        .expect("a v1 move gives Ctrl-Z something to undo");
    brain.undo_change(undo).unwrap();
    assert!(!brain.graph_active());
    assert_eq!(
        titles(&children(&mut brain, Some(today))),
        ["First", "Second"]
    );
}
