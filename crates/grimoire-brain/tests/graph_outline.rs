#![cfg(test)]
#![cfg(feature = "runtime")]

//! Brain session 10: the terminal Outline's placement actions on `PagedBrain`.

use std::collections::BTreeSet;
use std::path::Path;

use chrono::NaiveDate;
use grimoire_brain::bounded_store::{OutlineEntry, PagedBrain};
use grimoire_brain::graph::items::{ItemStatus, PlacementId};
use grimoire_brain::loro_store::PagedLoroStore;
use grimoire_brain::model::{NodeId, Place};
use grimoire_brain::storage::Journal;

const DEVICE: u64 = 7;

fn date() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 12, 11).unwrap()
}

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
        let today = brain.ensure_today(date()).unwrap();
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
    // v1 cannot say "first" in one move, so Go back keeps the note in its
    // compatible parent without promising the order.
    assert_eq!(f.brain.project().unwrap().parent(second), Some(f.today));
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
