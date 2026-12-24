//! The terminal Outline's placement actions at 80x24: Place existing item…,
//! item locations, removing one placement with Undo, Delete item
//! everywhere…, Unfiled, the browse keys, focus, and drafts that survive
//! save errors and graph changes.

use super::*;
use grimoire_brain::bounded_store::PagedBrain;
use grimoire_brain::graph::items::PlacementId;
use grimoire_brain::model::NodeId;
use std::collections::BTreeSet;

struct Outlined {
    d: Desk,
    library: PathBuf,
    _data: tempfile::TempDir,
}

/// Outline at 80x24 with `notes` added to Today in order.
fn outlined(tag: &str, notes: &[&str]) -> Outlined {
    let data = tempfile::tempdir().unwrap();
    let library = data.path().join("Commonplace");
    let mut d = Desk::open(book(&format!("placing-{tag}"), true), 80, 24);
    d.app
        .commonplace
        .set_paths(library.clone(), data.path().join("cache"));
    d.press(KeyEvent::new(KeyCode::Char('3'), KeyModifiers::SUPER));
    for note in notes {
        d.key(KeyCode::Char('n'));
        d.typed(note);
        d.key(KeyCode::Enter);
    }
    Outlined {
        d,
        library,
        _data: data,
    }
}

fn shift(d: &mut Desk, code: KeyCode) {
    d.press(KeyEvent::new(code, KeyModifiers::SHIFT));
}

fn today() -> NodeId {
    NodeId::Today(chrono::Local::now().date_naive())
}

fn store(d: &mut Desk) -> &mut PagedBrain {
    d.app.outline_store_for_test().expect("the Outline's store")
}

/// The note whose first line is `title`, among `parent`'s children.
fn child(d: &mut Desk, parent: NodeId, title: &str) -> (NodeId, PlacementId) {
    let entry = store(d)
        .outline_children(Some(parent), 0, 64)
        .unwrap()
        .into_iter()
        .find(|entry| entry.row.body.lines().next() == Some(title))
        .unwrap_or_else(|| panic!("no {title} under {parent:?}"));
    (entry.row.id, entry.placement)
}

/// Down the list to the row titled `title`.
fn select(d: &mut Desk, title: &str) {
    for _ in 0..12 {
        d.key(KeyCode::Up);
    }
    for _ in 0..12 {
        if d.rows().iter().any(|row| {
            row.contains(&format!("› • {title}")) || row.contains(&format!("› ▸ {title}"))
        }) {
            return;
        }
        d.key(KeyCode::Down);
    }
    panic!("no {title} row:\n{}", d.rows().join("\n"));
}

/// Where each title shows, top to bottom.
fn order(d: &Desk, titles: &[&str]) -> Vec<usize> {
    titles
        .iter()
        .map(|title| {
            d.rows()
                .iter()
                .position(|row| {
                    row.contains(&format!("• {title}")) || row.contains(&format!("▸ {title}"))
                })
                .unwrap_or_else(|| panic!("no {title} row:\n{}", d.rows().join("\n")))
        })
        .collect()
}

fn ascending(rows: &[usize]) -> bool {
    rows.windows(2).all(|pair| pair[0] < pair[1])
}

/// Alpha (with Kid under it) in Today and placed again under Beta.
fn shared(tag: &str) -> Outlined {
    let mut o = outlined(tag, &["Alpha", "Beta"]);
    let d = &mut o.d;
    select(d, "Alpha");
    d.key(KeyCode::Right);
    d.key(KeyCode::Char('n'));
    d.typed("Kid");
    d.key(KeyCode::Enter);
    d.key(KeyCode::Left);
    select(d, "Alpha");
    d.menu(&["Edit", "Place existing item…"]);
    assert!(d.shows("Place which note?"), "{}", d.rows().join("\n"));
    d.key(KeyCode::Enter);
    select(d, "Beta");
    d.key(KeyCode::Right);
    d.key(KeyCode::Enter);
    assert!(d.app.msg.contains("It's in 2 places"), "{}", d.app.msg);
    d.key(KeyCode::Left);
    o
}

#[test]
fn place_existing_from_find_anything_shares_the_note_and_ctrl_z_takes_it_back() {
    let mut o = outlined("find", &["Alpha", "Beta"]);
    let d = &mut o.d;
    select(d, "Alpha");
    d.key(KeyCode::Right);
    d.key(KeyCode::Char('n'));
    d.typed("Shared child");
    d.key(KeyCode::Enter);
    d.key(KeyCode::Left);

    d.ctrl('k');
    d.typed("place existing");
    d.key(KeyCode::Enter);
    assert!(matches!(d.app.overlay, Overlay::None));
    assert!(d.shows("Place which note?"), "{}", d.rows().join("\n"));
    d.typed("Alpha");
    d.key(KeyCode::Enter);
    assert!(
        d.app.msg.contains("Choose where Alpha goes"),
        "{}",
        d.app.msg
    );
    assert!(d.shows("Placing Alpha"));
    select(d, "Beta");
    d.key(KeyCode::Right);
    assert!(d.shows("No notes here yet."));
    d.key(KeyCode::Enter);
    assert!(
        d.app.msg.contains("Placed Alpha here. It's in 2 places"),
        "{}",
        d.app.msg
    );
    // The placed row has the focus, and its children are the same ones.
    assert!(d.shows("› ▸ Alpha"), "{}", d.rows().join("\n"));
    d.key(KeyCode::Right);
    assert!(d.shows("Shared child"));
    d.key(KeyCode::Left);
    d.key(KeyCode::Left);
    assert!(d.info().contains("Outline · Today"));

    d.ctrl('z');
    assert_eq!(d.app.msg, "Undid placing Alpha.");
    select(d, "Beta");
    d.key(KeyCode::Right);
    assert!(d.shows("No notes here yet."));
    // Today's own Alpha never moved.
    d.key(KeyCode::Left);
    select(d, "Alpha");
    d.key(KeyCode::Right);
    assert!(d.shows("Shared child"));
}

#[test]
fn placing_refuses_a_spot_inside_the_note_and_esc_changes_nothing() {
    let mut o = outlined("cycle", &["Alpha"]);
    let d = &mut o.d;
    d.key(KeyCode::Right);
    d.key(KeyCode::Char('n'));
    d.typed("Inner");
    d.key(KeyCode::Enter);
    d.key(KeyCode::Left);
    d.menu(&["Edit", "Place existing item…"]);
    d.key(KeyCode::Enter);
    d.key(KeyCode::Right);
    d.key(KeyCode::Enter);
    assert!(
        d.app.msg.contains("inside the note itself"),
        "{}",
        d.app.msg
    );
    assert!(d.shows("Placing Alpha"));
    d.key(KeyCode::Esc);
    assert_eq!(d.app.msg, "Placing cancelled. Nothing changed.");
    assert!(!d.shows("Placing Alpha"));
    assert!(!store(d).graph_active(), "nothing was published");
}

#[test]
fn delete_takes_away_one_place_names_a_shared_parent_and_ctrl_z_puts_it_back() {
    let mut o = shared("remove");
    let d = &mut o.d;
    select(d, "Alpha");
    d.key(KeyCode::Right);
    assert!(d.shows("› • Kid"));
    d.key(KeyCode::Delete);
    assert!(
        d.app.msg.contains(
            "Removed Kid from Alpha. Alpha appears in 2 places, so the row is gone from each."
        ),
        "{}",
        d.app.msg
    );
    assert!(d.shows("No notes here yet."));
    // The same row went from the other place Alpha sits.
    d.key(KeyCode::Left);
    select(d, "Beta");
    d.key(KeyCode::Right);
    d.key(KeyCode::Right);
    assert!(d.shows("No notes here yet."));
    // With no place left, Kid waits in Unfiled.
    d.menu(&["Edit", "Unfiled"]);
    assert!(d.info().contains("Unfiled"), "{}", d.info());
    assert!(d.shows("Kid"));
    d.key(KeyCode::Delete);
    assert!(d.app.msg.contains("no place to remove"), "{}", d.app.msg);

    d.ctrl('z');
    assert_eq!(d.app.msg, "Undid removing Kid.");
    assert!(d.shows("Nothing is unfiled."), "{}", d.rows().join("\n"));
    d.key(KeyCode::Left);
    assert!(d.shows("Kid"));

    // A note in one place says it went to Unfiled.
    d.key(KeyCode::Char('t'));
    select(d, "Beta");
    d.key(KeyCode::Delete);
    assert!(
        d.app
            .msg
            .contains("It has no other place, so it's in Unfiled now."),
        "{}",
        d.app.msg
    );
}

#[test]
fn shift_delete_asks_with_the_count_and_focus_comes_back_to_the_list() {
    let mut o = shared("everywhere");
    let d = &mut o.d;
    select(d, "Alpha");
    shift(d, KeyCode::Delete);
    assert!(d.shows("Delete item everywhere?"));
    assert!(d.shows_wrapped("It has 2 places in the outline. It goes from every one."));
    assert!(d.shows("Enter Delete everywhere"));
    // The box has the keys: arrows and letters do nothing to the list.
    d.key(KeyCode::Down);
    d.key(KeyCode::Char('x'));
    assert!(d.shows("Delete item everywhere?"));
    d.key(KeyCode::Esc);
    assert_eq!(d.app.msg, "Nothing was deleted.");
    assert!(!d.menu_open());
    d.key(KeyCode::Down);
    assert!(d.shows("› ▸ Beta"), "{}", d.rows().join("\n"));

    d.key(KeyCode::Up);
    shift(d, KeyCode::Delete);
    d.key(KeyCode::Enter);
    assert!(
        d.app.msg.starts_with("Deleted Alpha everywhere."),
        "{}",
        d.app.msg
    );
    assert!(!d.shows("• Alpha") && !d.shows("▸ Alpha"));
    d.key(KeyCode::Right);
    assert!(d.shows("No notes here yet."), "Beta is empty");
    d.key(KeyCode::Left);

    d.ctrl('z');
    assert_eq!(d.app.msg, "Undid deleting Alpha.");
    assert!(d.shows("Alpha"));
    select(d, "Beta");
    d.key(KeyCode::Right);
    assert!(d.shows("Alpha"));
}

#[test]
fn item_locations_list_every_place_and_a_digit_opens_it() {
    let mut o = shared("locations");
    let d = &mut o.d;
    select(d, "Alpha");
    d.key(KeyCode::Char('i'));
    assert!(d.shows("Locations · 2 places"), "{}", d.rows().join("\n"));
    assert!(d.shows("1-9 Open a location"));
    let digit = d
        .rows()
        .iter()
        .find(|row| row.contains("› Beta"))
        .and_then(|row| row.trim_start().chars().next())
        .expect("a numbered route through Beta");
    assert!(digit.is_ascii_digit());
    d.key(KeyCode::Char(digit));
    assert!(d.info().contains("› Beta"), "{}", d.info());
    assert!(d.shows("› ▸ Alpha"), "{}", d.rows().join("\n"));
    d.key(KeyCode::Left);
    assert!(d.info().contains("Outline · Today"));

    // The menu row does what I does.
    select(d, "Beta");
    d.key(KeyCode::Right);
    d.menu(&["Edit", "Item locations"]);
    assert!(d.shows("Locations · 2 places"));
    d.key(KeyCode::Esc);
    assert!(!d.shows("Locations · 2 places"));
}

#[test]
fn the_browse_keys_still_work_before_and_after_the_first_graph_change() {
    for graph in [false, true] {
        let mut o = outlined(&format!("keys-{graph}"), &["Alpha", "Beta", "Gamma"]);
        let d = &mut o.d;
        if graph {
            // Remove and put back: the library now keeps graph commands.
            select(d, "Gamma");
            d.key(KeyCode::Delete);
            d.ctrl('z');
            assert!(store(d).graph_active());
        }
        assert!(ascending(&order(d, &["Alpha", "Beta", "Gamma"])));
        select(d, "Beta");
        d.key(KeyCode::Tab);
        assert!(d.shows("▸ Alpha"), "{graph}: {}", d.rows().join("\n"));
        assert!(!d.shows("Beta"));
        select(d, "Alpha");
        d.key(KeyCode::Right);
        assert!(d.shows("› • Beta"));
        shift(d, KeyCode::BackTab);
        assert!(d.info().contains("Outline · Today"));
        assert!(
            ascending(&order(d, &["Alpha", "Beta", "Gamma"])),
            "{graph}: {}",
            d.rows().join("\n")
        );
        assert!(d.shows("› • Beta"), "the moved row keeps the focus");
        shift(d, KeyCode::Down);
        assert!(ascending(&order(d, &["Alpha", "Gamma", "Beta"])), "{graph}");
        assert!(d.shows("› • Beta"));
        shift(d, KeyCode::Up);
        assert!(ascending(&order(d, &["Alpha", "Beta", "Gamma"])), "{graph}");
        assert!(d.shows("› • Beta"));

        // New child… starts a note at the end of the chosen note's children.
        select(d, "Alpha");
        d.menu(&["Edit", "New child…"]);
        assert!(d.shows("New child of Alpha"), "{}", d.rows().join("\n"));
        d.typed("Leaf");
        d.key(KeyCode::Enter);
        assert!(d.shows("▸ Alpha"));
        d.key(KeyCode::Right);
        assert!(d.shows("Leaf"));
        d.key(KeyCode::Left);

        d.key(KeyCode::Char('p'));
        assert!(d.info().contains("Outline · Pages"), "{}", d.info());
        d.key(KeyCode::Char('n'));
        d.typed("Hub");
        d.key(KeyCode::Enter);
        assert!(d.shows("Hub"));
        d.key(KeyCode::Char('t'));
        assert!(d.info().contains("Outline · Today"));
        assert!(ascending(&order(d, &["Alpha", "Beta", "Gamma"])));
    }
}

#[test]
fn a_draft_survives_focus_changes_and_asks_before_writing_over_changes() {
    let mut o = outlined("draft", &["Alpha", "Beta", "Gamma"]);
    let d = &mut o.d;
    let (alpha, _) = child(d, today(), "Alpha");
    let (beta, beta_place) = child(d, today(), "Beta");
    let (gamma, _) = child(d, today(), "Gamma");

    // Changed: the draft keeps its words through a trip to Write.
    select(d, "Alpha");
    d.key(KeyCode::Enter);
    d.typed(" mine");
    d.press(KeyEvent::new(KeyCode::Char('1'), KeyModifiers::SUPER));
    d.press(KeyEvent::new(KeyCode::Char('3'), KeyModifiers::SUPER));
    assert!(d.shows("Alpha mine"), "{}", d.rows().join("\n"));
    store(d)
        .set_note_with_links(alpha, "Alpha theirs", BTreeSet::new())
        .unwrap();
    d.key(KeyCode::Enter);
    assert!(
        d.app.msg.contains("changed while you edited"),
        "{}",
        d.app.msg
    );
    assert!(d.shows("Alpha mine"));
    assert!(d.shows("Enter Save anyway"));
    assert_eq!(
        store(d).note(alpha).unwrap().as_deref(),
        Some("Alpha theirs")
    );
    d.key(KeyCode::Enter);
    assert_eq!(store(d).note(alpha).unwrap().as_deref(), Some("Alpha mine"));

    // Moved: the place the draft started in went elsewhere.
    select(d, "Beta");
    d.key(KeyCode::Enter);
    d.typed("!");
    store(d)
        .move_placement(beta_place, Some(alpha), None)
        .unwrap();
    d.key(KeyCode::Enter);
    assert!(
        d.app.msg.contains("moved or lost this place"),
        "{}",
        d.app.msg
    );
    assert!(d.shows("Beta!"));
    d.key(KeyCode::Enter);
    assert_eq!(store(d).note(beta).unwrap().as_deref(), Some("Beta!"));

    // Deleted: Esc keeps editing, then Enter saves the words as a new note.
    select(d, "Gamma");
    d.key(KeyCode::Enter);
    d.typed(" kept");
    store(d).delete_everywhere(gamma).unwrap();
    d.key(KeyCode::Enter);
    assert!(
        d.app.msg.contains("deleted while you edited"),
        "{}",
        d.app.msg
    );
    d.key(KeyCode::Esc);
    assert_eq!(d.app.msg, "Still editing. Esc again discards the draft.");
    assert!(d.shows("Gamma kept"));
    d.key(KeyCode::Enter);
    assert!(d.app.msg.contains("deleted while you edited"));
    d.key(KeyCode::Enter);
    assert!(store(d).note(gamma).unwrap().is_none());
    let (kept, _) = child(d, today(), "Gamma kept");
    assert_ne!(kept, gamma);
    assert!(d.shows("Gamma kept"));
}

#[test]
fn a_new_note_whose_page_went_lands_in_today() {
    let mut o = outlined("page-gone", &["Alpha"]);
    let d = &mut o.d;
    let (alpha, _) = child(d, today(), "Alpha");
    d.key(KeyCode::Right);
    d.key(KeyCode::Char('n'));
    d.typed("Orphan words");
    store(d).delete_everywhere(alpha).unwrap();
    d.key(KeyCode::Enter);
    assert!(d.app.msg.contains("saves it in Today"), "{}", d.app.msg);
    d.key(KeyCode::Enter);
    child(d, today(), "Orphan words");
    // The route to the deleted page falls back to Today.
    assert!(d.info().contains("Outline · Today"), "{}", d.info());
    assert!(d.shows("Orphan words"));
}

#[test]
fn a_stale_route_falls_back_to_the_closest_page_still_there() {
    let mut o = outlined("stale", &["Alpha"]);
    let d = &mut o.d;
    d.key(KeyCode::Right);
    d.key(KeyCode::Char('n'));
    d.typed("Middle");
    d.key(KeyCode::Enter);
    d.key(KeyCode::Right);
    d.key(KeyCode::Char('n'));
    d.typed("Deep");
    d.key(KeyCode::Enter);
    assert!(d.info().contains("› Alpha › Middle"), "{}", d.info());
    let (alpha, _) = child(d, today(), "Alpha");
    let (_, middle) = child(d, alpha, "Middle");
    store(d).remove_placement(middle).unwrap();
    // Another pane changed the graph; coming back to Outline catches up.
    d.press(KeyEvent::new(KeyCode::Char('1'), KeyModifiers::SUPER));
    d.press(KeyEvent::new(KeyCode::Char('3'), KeyModifiers::SUPER));
    assert!(
        d.app.msg.contains("Showing the closest page"),
        "{}",
        d.app.msg
    );
    assert!(d.info().contains("› Alpha"), "{}", d.info());
    assert!(!d.info().contains("Middle"), "{}", d.info());
    assert!(d.shows("No notes here yet."));
}

#[test]
fn a_failed_save_keeps_the_draft_and_the_next_try_saves_it() {
    let mut o = outlined("failed-save", &["Alpha"]);
    let library = o.library.clone();
    let d = &mut o.d;
    let (alpha, _) = child(d, today(), "Alpha");
    d.key(KeyCode::Enter);
    d.typed(" more");
    let journal = library.join("store/journal");
    let away = library.join("store/journal-away");
    fs::rename(&journal, &away).unwrap();
    fs::write(&journal, "not a folder").unwrap();
    d.key(KeyCode::Enter);
    assert!(
        d.app.msg.starts_with("Could not save Outline note"),
        "{}",
        d.app.msg
    );
    assert!(d.shows("Alpha more"));
    assert!(d.shows("Enter Save"));
    // A trip to Write and back keeps it.
    d.press(KeyEvent::new(KeyCode::Char('1'), KeyModifiers::SUPER));
    d.press(KeyEvent::new(KeyCode::Char('3'), KeyModifiers::SUPER));
    assert!(d.shows("Alpha more"));

    fs::remove_file(&journal).unwrap();
    fs::rename(&away, &journal).unwrap();
    d.key(KeyCode::Enter);
    assert_eq!(d.app.msg, "Outline note saved");
    assert!(d.shows("› • Alpha more"));
    assert_eq!(store(d).note(alpha).unwrap().as_deref(), Some("Alpha more"));
}

#[test]
fn the_outline_rows_in_the_menu_and_find_anything_are_in_the_help() {
    let mut o = outlined("help", &["Alpha"]);
    let d = &mut o.d;
    let menu = crate::help::TOPICS[crate::help::index("menu")]
        .body
        .to_lowercase()
        .replace(['`', '*'], "");
    let words: String = crate::help::TOPICS
        .iter()
        .map(|t| format!("{}\n{}", t.name, t.body))
        .collect::<Vec<_>>()
        .join("\n")
        .to_lowercase()
        .replace(['`', '*'], "");
    let rows = d.app.bar_rows(crate::palette::Title::Edit);
    for action in crate::app::outline::OutlineAction::ALL {
        let label = action.label();
        assert!(
            rows.iter()
                .any(|row| row.action == crate::palette::Action::Outline(action)),
            "{label} is in the Edit menu"
        );
        let name = label.trim_end_matches('…').to_lowercase();
        assert!(menu.contains(&name), "the menu help names {name:?}");
        assert!(words.contains(&name), "the help explains {name:?}");
        assert!(
            crate::palette::entries(&d.app)
                .iter()
                .any(|entry| entry.action == crate::palette::Action::Outline(action)),
            "{label} is in Find anything"
        );
    }
    // F1 in the Outline opens its own topic.
    assert_eq!(d.app.help_context(), "outline-notes");
    // In Write, the rows stay out of the way.
    d.press(KeyEvent::new(KeyCode::Char('1'), KeyModifiers::SUPER));
    assert!(
        !crate::palette::entries(&d.app)
            .iter()
            .any(|entry| matches!(entry.action, crate::palette::Action::Outline(_)))
    );
}
