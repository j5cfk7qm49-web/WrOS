//! The terminal Outline's connections, types, fields, conflicts and queries
//! at 80x24: Connections both ways with details, Delete and Ctrl-Z, Add
//! type…, an essential field and Incomplete items, a permitted-values
//! preview, Conflicts, and Edit query… with its text kept.

use super::*;
use grimoire_brain::bounded_store::{Direction, PagedBrain};
use grimoire_brain::model::NodeId;

struct Outlined {
    d: Desk,
    _data: tempfile::TempDir,
}

/// Outline at 80x24 with `notes` added to Today in order.
fn outlined(tag: &str, notes: &[&str]) -> Outlined {
    let data = tempfile::tempdir().unwrap();
    let mut d = Desk::open(book(&format!("connecting-{tag}"), true), 80, 24);
    d.app
        .commonplace
        .set_paths(data.path().join("Commonplace"), data.path().join("cache"));
    d.press(KeyEvent::new(KeyCode::Char('3'), KeyModifiers::SUPER));
    for note in notes {
        d.key(KeyCode::Char('n'));
        d.typed(note);
        d.key(KeyCode::Enter);
    }
    Outlined { d, _data: data }
}

fn store(d: &mut Desk) -> &mut PagedBrain {
    d.app.outline_store_for_test().expect("the Outline's store")
}

fn note(d: &mut Desk, title: &str) -> NodeId {
    let today = NodeId::Today(chrono::Local::now().date_naive());
    store(d)
        .outline_children(Some(today), 0, 64)
        .unwrap()
        .into_iter()
        .find(|entry| entry.row.body.lines().next() == Some(title))
        .unwrap_or_else(|| panic!("no {title} today"))
        .row
        .id
}

/// Run a Ctrl-K action by its name.
fn palette(d: &mut Desk, name: &str) {
    d.ctrl('k');
    d.typed(name);
    d.key(KeyCode::Enter);
    assert!(matches!(d.app.overlay, Overlay::None), "{name} didn't run");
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

#[test]
fn a_relationship_shows_both_ways_with_details_and_comes_back_after_delete() {
    let Outlined { mut d, _data } = outlined("both", &["Claim", "Evidence"]);
    select(&mut d, "Evidence");
    d.menu(&["Edit", "Add relationship…"]);
    assert!(d.shows("Connections · Evidence"), "{}", d.rows().join("\n"));
    d.typed("supports > Claim | it shows the trend");
    d.key(KeyCode::Enter);
    assert!(d.app.msg.starts_with("Added supports"), "{}", d.app.msg);
    assert!(
        d.shows("→ supports Claim · it shows the trend"),
        "{}",
        d.rows().join("\n")
    );

    d.key(KeyCode::Char('i'));
    assert!(d.shows("Relationship details"));
    assert!(
        d.shows("Why: it shows the trend"),
        "{}",
        d.rows().join("\n")
    );
    d.key(KeyCode::Esc);
    assert!(d.shows("Connections · Evidence"));

    d.key(KeyCode::Delete);
    assert!(
        d.app.msg.starts_with("Removed supports Claim"),
        "{}",
        d.app.msg
    );
    assert!(d.shows("No connections yet"));
    d.ctrl('z');
    assert!(d.shows("→ supports Claim"), "{}", d.rows().join("\n"));

    // The other end sees it coming in.
    let (claim, evidence) = (note(&mut d, "Claim"), note(&mut d, "Evidence"));
    let incoming = store(&mut d)
        .connections(claim, Direction::Incoming)
        .unwrap();
    assert_eq!(incoming.len(), 1);
    assert_eq!(incoming[0].other, evidence);
    assert_eq!(incoming[0].kind, "supports");

    // Enter opens the other note and closes the panel.
    d.key(KeyCode::Enter);
    assert!(!d.app.outline_panel_open());
    assert!(d.shows("Claim"));
}

#[test]
fn c_lists_connections_and_a_deleted_end_offers_its_details() {
    let Outlined { mut d, _data } = outlined("gone", &["Claim", "Old source"]);
    let (claim, old) = (note(&mut d, "Claim"), note(&mut d, "Old source"));
    store(&mut d)
        .add_relationship(claim, old, Direction::Incoming, "cites", None)
        .unwrap();
    store(&mut d).delete_everywhere(old).unwrap();
    select(&mut d, "Claim");
    d.key(KeyCode::Char('c'));
    assert!(d.shows("Connections · Claim"));
    assert!(
        d.shows("← cites Old source · deleted"),
        "{}",
        d.rows().join("\n")
    );
    // A deleted end doesn't open; Enter shows the details instead.
    d.key(KeyCode::Enter);
    assert!(d.shows("Relationship details"), "{}", d.rows().join("\n"));
    d.key(KeyCode::Esc);
    d.key(KeyCode::Esc);
    assert!(!d.app.outline_panel_open());
}

#[test]
fn a_type_with_an_essential_field_lists_the_note_until_it_is_filled() {
    let Outlined { mut d, _data } = outlined("types", &["Talk with Ana"]);
    select(&mut d, "Talk with Ana");
    palette(&mut d, "add type");
    d.typed("Interview");
    d.key(KeyCode::Enter);
    assert!(d.shows("Types: Interview"), "{}", d.rows().join("\n"));

    d.key(KeyCode::Char('f'));
    d.typed("Source = text!");
    d.key(KeyCode::Enter);
    assert!(
        d.shows("Source: (empty) · needed"),
        "{}",
        d.rows().join("\n")
    );
    d.key(KeyCode::Esc);

    palette(&mut d, "incomplete items");
    assert!(
        d.shows("Talk with Ana · needs Source"),
        "{}",
        d.rows().join("\n")
    );
    d.key(KeyCode::Enter);
    assert!(d.shows("Types: Interview"));
    d.key(KeyCode::Down);
    d.key(KeyCode::Enter);
    d.typed("Ana's notebook");
    d.key(KeyCode::Enter);
    assert!(
        d.shows("Source: Ana's notebook · essential"),
        "{}",
        d.rows().join("\n")
    );
    d.key(KeyCode::Esc);

    palette(&mut d, "incomplete items");
    assert!(d.shows("Every note has its essential values."));
}

#[test]
fn permitted_values_show_what_they_touch_before_saving() {
    let Outlined { mut d, _data } = outlined("permitted", &["First claim", "Second claim"]);
    let (first, second) = (note(&mut d, "First claim"), note(&mut d, "Second claim"));
    let status = {
        let store = store(&mut d);
        store.add_type(first, "Claim").unwrap();
        store.add_type(second, "Claim").unwrap();
        let status = store
            .add_field_to_type(
                "Claim",
                "Status",
                grimoire_brain::graph::fields::ValueKind::Text,
                false,
                true,
            )
            .unwrap();
        store.set_field_text(first, status, "open").unwrap();
        store.set_field_text(second, status, "maybe").unwrap();
        status
    };
    let _ = status;
    select(&mut d, "First claim");
    palette(&mut d, "types and fields");
    d.key(KeyCode::Down);
    d.key(KeyCode::Char('p'));
    d.typed("open, closed");
    d.key(KeyCode::Enter);
    assert!(
        d.shows("Permitted values for Status"),
        "{}",
        d.rows().join("\n")
    );
    assert!(d.shows("1 value doesn't fit. It's kept and flagged."));
    assert!(
        d.shows("Second claim · maybe · flagged"),
        "{}",
        d.rows().join("\n")
    );
    assert!(d.shows("First claim · open · fits"));
    d.key(KeyCode::Enter);
    assert!(
        d.app.msg.starts_with("Saved. Status keeps its values"),
        "{}",
        d.app.msg
    );
    assert_eq!(
        store(&mut d).item_schema(second).unwrap().fields[0].values,
        vec!["maybe"]
    );
}

#[test]
fn conflicts_keep_the_version_chosen() {
    let Outlined { mut d, _data } = outlined("conflict", &["Claim one"]);
    let item = note(&mut d, "Claim one");
    {
        let store = store(&mut d);
        store.add_type(item, "Claim").unwrap();
        let status = store
            .add_field_to_type(
                "Claim",
                "Status",
                grimoire_brain::graph::fields::ValueKind::Text,
                false,
                true,
            )
            .unwrap();
        store.set_field_text(item, status, "open").unwrap();
        store
            .set_field_text_concurrently(item, status, "closed")
            .unwrap();
    }
    palette(&mut d, "conflicts");
    assert!(
        d.shows("Claim one · Status: open"),
        "{}",
        d.rows().join("\n")
    );
    assert!(d.shows("Claim one · Status: closed"));
    // Choose the row that says closed.
    if !d
        .rows()
        .iter()
        .any(|row| row.contains("› Claim one · Status: closed"))
    {
        d.key(KeyCode::Down);
    }
    d.key(KeyCode::Enter);
    assert_eq!(d.app.msg, "Kept closed for Status.");
    assert!(d.shows("No conflicts. Every value agrees."));
    assert_eq!(
        store(&mut d).item_schema(item).unwrap().fields[0].values,
        vec!["closed"]
    );
}

#[test]
fn edit_query_runs_opens_a_result_and_keeps_its_text() {
    let Outlined { mut d, _data } = outlined("query", &["Claim", "Evidence", "Aside"]);
    let (claim, evidence) = (note(&mut d, "Claim"), note(&mut d, "Evidence"));
    store(&mut d)
        .add_relationship(evidence, claim, Direction::Outgoing, "supports", None)
        .unwrap();
    palette(&mut d, "edit query");
    assert!(
        d.shows("For example: return (?i)"),
        "{}",
        d.rows().join("\n")
    );
    d.typed("return (?i) where edge(?e, ?i, @supports, @\"Claim\").");
    d.key(KeyCode::Enter);
    d.app.wait_outline_query_for_test();
    d.draw();
    assert_eq!(d.app.msg, "1 matching notes.");
    assert!(d.rows().iter().any(|row| row.contains("Evidence")));
    assert!(
        !d.rows()
            .iter()
            .any(|row| row.contains("Aside") && row.contains('›'))
    );

    d.key(KeyCode::Char('i'));
    assert!(d.shows("Show placements"), "{}", d.rows().join("\n"));
    d.key(KeyCode::Esc);
    d.key(KeyCode::Enter);
    assert!(!d.app.outline_panel_open());

    palette(&mut d, "edit query");
    assert!(d.shows("@supports"), "{}", d.rows().join("\n"));
}

#[test]
fn a_query_that_cannot_run_says_so_and_keeps_the_text() {
    let Outlined { mut d, _data } = outlined("broken", &["Claim"]);
    palette(&mut d, "edit query");
    d.typed("return nothing useful");
    d.key(KeyCode::Enter);
    assert!(
        d.app.msg.starts_with("This query can't run"),
        "{}",
        d.app.msg
    );
    assert!(d.shows("return nothing useful"));
    d.key(KeyCode::F(1));
    assert!(
        d.shows("Connections, types and queries"),
        "{}",
        d.rows().join("\n")
    );
}

#[test]
fn esc_closing_edit_query_keeps_its_text() {
    let Outlined { mut d, _data } = outlined("esc-keeps-query", &["Claim"]);
    palette(&mut d, "edit query");
    d.typed("return (?i) where item(?i).");
    d.key(KeyCode::Esc);
    assert!(!d.app.outline_panel_open());
    palette(&mut d, "edit query");
    assert!(
        d.shows("return (?i) where item(?i)."),
        "Esc says the query is kept:\n{}",
        d.rows().join("\n")
    );
}

#[test]
fn shift_i_in_query_results_shows_placements() {
    let Outlined { mut d, _data } = outlined("upper-i", &["Claim", "Evidence"]);
    let (claim, evidence) = (note(&mut d, "Claim"), note(&mut d, "Evidence"));
    store(&mut d)
        .add_relationship(evidence, claim, Direction::Outgoing, "supports", None)
        .unwrap();
    palette(&mut d, "edit query");
    d.typed("return (?i) where edge(?e, ?i, @supports, @\"Claim\").");
    d.key(KeyCode::Enter);
    d.app.wait_outline_query_for_test();
    d.draw();
    assert!(!d.shows("1-9 Open a location"));
    d.press(KeyEvent::new(KeyCode::Char('I'), KeyModifiers::SHIFT));
    assert!(
        d.shows("1-9 Open a location"),
        "the hint says I Show placements:\n{}",
        d.rows().join("\n")
    );
}

#[test]
fn the_permitted_values_preview_goes_back_to_types_and_fields() {
    let Outlined { mut d, _data } = outlined("permitted-back", &["First claim", "Second claim"]);
    let (first, second) = (note(&mut d, "First claim"), note(&mut d, "Second claim"));
    {
        let store = store(&mut d);
        store.add_type(first, "Claim").unwrap();
        store.add_type(second, "Claim").unwrap();
        let status = store
            .add_field_to_type(
                "Claim",
                "Status",
                grimoire_brain::graph::fields::ValueKind::Text,
                false,
                true,
            )
            .unwrap();
        store.set_field_text(first, status, "open").unwrap();
        store.set_field_text(second, status, "maybe").unwrap();
    }
    select(&mut d, "First claim");
    palette(&mut d, "types and fields");
    d.key(KeyCode::Down);
    d.key(KeyCode::Char('p'));
    d.typed("open, closed");
    d.key(KeyCode::Enter);
    assert!(d.shows("Permitted values for Status"));
    d.key(KeyCode::Esc);
    assert!(
        !d.shows("Permitted values, separated by commas"),
        "Esc from the preview left the input box open:\n{}",
        d.rows().join("\n")
    );
    assert!(d.shows("Types: Claim"), "{}", d.rows().join("\n"));

    d.key(KeyCode::Char('p'));
    d.typed("open, closed");
    d.key(KeyCode::Enter);
    assert!(d.shows("Permitted values for Status"));
    d.key(KeyCode::Enter);
    assert!(
        !d.shows("Permitted values, separated by commas"),
        "Enter in the preview left the input box open:\n{}",
        d.rows().join("\n")
    );
    assert!(d.shows("Types: Claim"), "{}", d.rows().join("\n"));
}

#[test]
fn relationship_details_ignore_earlier_location_numbers() {
    let Outlined { mut d, _data } = outlined("stale-routes", &["Claim", "Evidence"]);
    let (claim, evidence) = (note(&mut d, "Claim"), note(&mut d, "Evidence"));
    store(&mut d)
        .add_relationship(evidence, claim, Direction::Outgoing, "supports", None)
        .unwrap();
    select(&mut d, "Claim");
    d.key(KeyCode::Char('i'));
    d.key(KeyCode::Esc);

    select(&mut d, "Evidence");
    d.key(KeyCode::Char('c'));
    d.key(KeyCode::Char('i'));
    assert!(d.shows("Relationship details"), "{}", d.rows().join("\n"));
    assert!(!d.shows("1-9 Open a location"), "{}", d.rows().join("\n"));
    d.key(KeyCode::Char('1'));
    assert!(
        d.shows("Relationship details"),
        "1 must not jump to an earlier location:\n{}",
        d.rows().join("\n")
    );
}

#[test]
fn filling_a_value_from_incomplete_items_goes_back_there_on_esc() {
    let Outlined { mut d, _data } = outlined("incomplete-back", &["Talk with Ana"]);
    let ana = note(&mut d, "Talk with Ana");
    {
        let store = store(&mut d);
        store.add_type(ana, "Interview").unwrap();
        store
            .add_field_to_type(
                "Interview",
                "Source",
                grimoire_brain::graph::fields::ValueKind::Text,
                true,
                true,
            )
            .unwrap();
    }
    palette(&mut d, "incomplete items");
    assert!(
        d.shows("Talk with Ana · needs Source"),
        "{}",
        d.rows().join("\n")
    );
    d.key(KeyCode::Enter);
    assert!(d.shows("Types: Interview"));
    d.key(KeyCode::Down);
    d.key(KeyCode::Enter);
    d.typed("Ana's notebook");
    d.key(KeyCode::Enter);
    assert!(d.shows("Source: Ana's notebook · essential"));
    d.key(KeyCode::Esc);
    assert!(
        d.shows("Every note has its essential values."),
        "Esc goes back to a refreshed Incomplete items:\n{}",
        d.rows().join("\n")
    );
}
