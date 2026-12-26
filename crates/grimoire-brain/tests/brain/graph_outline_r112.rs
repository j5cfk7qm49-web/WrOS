#![cfg(test)]
#![cfg(feature = "runtime")]

//! Round 112 checks for PR #250 review findings on the Outline's store:
//! bounded route work, the library identity of a v1 library and undo of a
//! v1 move.

use std::fs;
use std::path::Path;

use chrono::NaiveDate;
use grimoire_brain::bounded_store::{OutlineEntry, PagedBrain};
use grimoire_brain::graph::items::{ItemGraph, PlacementId};
use grimoire_brain::model::{NodeId, Place};

const DEVICE: u64 = 7;
const OTHER: u64 = 8;

fn date() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 12, 11).unwrap()
}

fn children(brain: &mut PagedBrain, parent: Option<NodeId>) -> Vec<OutlineEntry> {
    brain.outline_children(parent, 0, 120).unwrap()
}

fn titles(entries: &[OutlineEntry]) -> Vec<String> {
    entries.iter().map(|entry| entry.row.body.clone()).collect()
}

fn placement_of(entries: &[OutlineEntry], body: &str) -> PlacementId {
    entries
        .iter()
        .find(|entry| entry.row.body == body)
        .map(|entry| entry.placement)
        .unwrap()
}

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
    let today = l.brain.ensure_today(date()).unwrap();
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
    let today = a.ensure_today(date()).unwrap();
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
    let today = brain.ensure_today(date()).unwrap();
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
