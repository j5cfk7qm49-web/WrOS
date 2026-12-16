//! Round 112 checks for PR #250 review findings in the terminal Outline:
//! Save anyway holds only for the state it warned about, Ctrl+Enter never
//! confirms Delete everywhere, a failed placement write recovers without a
//! restart, and Ctrl-Z undoes a move in a library still on v1.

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

fn outlined(tag: &str, notes: &[&str]) -> Outlined {
    let data = tempfile::tempdir().unwrap();
    let library = data.path().join("Commonplace");
    let mut d = Desk::open(book(&format!("r112-{tag}"), true), 80, 24);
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

fn today() -> NodeId {
    NodeId::Today(chrono::Local::now().date_naive())
}

fn store(d: &mut Desk) -> &mut PagedBrain {
    d.app.outline_store_for_test().expect("the Outline's store")
}

fn child(d: &mut Desk, parent: NodeId, title: &str) -> (NodeId, PlacementId) {
    let entry = store(d)
        .outline_children(Some(parent), 0, 64)
        .unwrap()
        .into_iter()
        .find(|entry| entry.row.body.lines().next() == Some(title))
        .unwrap_or_else(|| panic!("no {title} under {parent:?}"));
    (entry.row.id, entry.placement)
}

fn titles(d: &mut Desk, parent: NodeId) -> Vec<String> {
    store(d)
        .outline_children(Some(parent), 0, 64)
        .unwrap()
        .into_iter()
        .map(|entry| entry.row.body)
        .collect()
}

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

/// Alpha in Today and placed again under Beta, so the library uses the graph.
fn shared(tag: &str) -> Outlined {
    let mut o = outlined(tag, &["Alpha", "Beta"]);
    let d = &mut o.d;
    select(d, "Alpha");
    d.menu(&["Edit", "Place existing item…"]);
    d.key(KeyCode::Enter);
    select(d, "Beta");
    d.key(KeyCode::Right);
    d.key(KeyCode::Enter);
    assert!(d.app.msg.contains("It's in 2 places"), "{}", d.app.msg);
    d.key(KeyCode::Left);
    o
}

/// 4906668866: a note that changes again after the warning asks again, so
/// the second Enter never writes over words the writer has not seen.
#[test]
fn save_anyway_asks_again_when_the_note_changes_again_r112() {
    let mut o = outlined("changed-twice", &["Alpha"]);
    let d = &mut o.d;
    let (alpha, _) = child(d, today(), "Alpha");
    select(d, "Alpha");
    d.key(KeyCode::Enter);
    d.typed(" mine");
    store(d)
        .set_note_with_links(alpha, "Alpha theirs", BTreeSet::new())
        .unwrap();
    d.key(KeyCode::Enter);
    assert!(
        d.app.msg.contains("changed while you edited"),
        "{}",
        d.app.msg
    );
    store(d)
        .set_note_with_links(alpha, "Alpha newer", BTreeSet::new())
        .unwrap();
    d.key(KeyCode::Enter);
    assert_eq!(
        store(d).note(alpha).unwrap().as_deref(),
        Some("Alpha newer"),
        "the second Enter wrote over a change the writer never saw"
    );
    assert!(
        d.app.msg.contains("changed while you edited"),
        "{}",
        d.app.msg
    );
    // The state shown now is the state saved over.
    d.key(KeyCode::Enter);
    assert_eq!(store(d).note(alpha).unwrap().as_deref(), Some("Alpha mine"));
}

/// 4906668866: a deleted note restored before the second Enter is saved in
/// place, not copied to a second note.
#[test]
fn save_anyway_after_the_note_comes_back_saves_in_place_r112() {
    let mut o = outlined("restored", &["Gamma"]);
    let d = &mut o.d;
    let (gamma, _) = child(d, today(), "Gamma");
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
    store(d).restore_item(gamma).unwrap();
    d.key(KeyCode::Enter);
    assert_eq!(store(d).note(gamma).unwrap().as_deref(), Some("Gamma kept"));
    assert_eq!(titles(d, today()), ["Gamma kept"], "no second copy");
}

/// 4906668879: Ctrl+Enter or Alt+Enter in Delete item everywhere… deletes
/// nothing; plain Enter still does.
#[test]
fn ctrl_enter_does_not_confirm_delete_everywhere_r112() {
    let mut o = shared("ctrl-enter");
    let d = &mut o.d;
    let (alpha, _) = child(d, today(), "Alpha");
    select(d, "Alpha");
    d.press(KeyEvent::new(KeyCode::Delete, KeyModifiers::SHIFT));
    assert!(d.shows("Delete item everywhere?"));
    d.press(KeyEvent::new(KeyCode::Enter, KeyModifiers::CONTROL));
    d.press(KeyEvent::new(KeyCode::Enter, KeyModifiers::ALT));
    d.press(KeyEvent::new(KeyCode::Char('y'), KeyModifiers::CONTROL));
    assert!(
        store(d).note(alpha).unwrap().is_some(),
        "a chord deleted it"
    );
    assert!(d.shows("Delete item everywhere?"));
    d.key(KeyCode::Enter);
    assert!(
        d.app.msg.starts_with("Deleted Alpha everywhere."),
        "{}",
        d.app.msg
    );
    assert!(store(d).note(alpha).unwrap().is_none());
}

/// 4906668889: after a placement write fails, fixing the folder and trying
/// again works without a restart.
#[test]
fn a_failed_placement_write_recovers_on_the_next_try_r112() {
    let mut o = shared("failed-place");
    let library = o.library.clone();
    let d = &mut o.d;
    let journal = library.join("store/journal");
    let away = library.join("store/journal-away");
    fs::rename(&journal, &away).unwrap();
    fs::write(&journal, "not a folder").unwrap();
    select(d, "Alpha");
    d.key(KeyCode::Delete);
    assert!(d.app.msg.contains("Not a directory"), "{}", d.app.msg);
    fs::remove_file(&journal).unwrap();
    fs::rename(&away, &journal).unwrap();
    select(d, "Alpha");
    d.key(KeyCode::Delete);
    assert!(
        d.app.msg.starts_with("Removed Alpha from Today"),
        "{}",
        d.app.msg
    );
    let (beta, _) = child(d, today(), "Beta");
    assert_eq!(titles(d, beta), ["Alpha"]);
}

/// 4906668900: Tab in a library still on v1, then Ctrl-Z, puts the note back.
#[test]
fn ctrl_z_undoes_a_move_in_a_v1_library_r112() {
    let mut o = outlined("v1-undo", &["First", "Second"]);
    let d = &mut o.d;
    assert!(!store(d).graph_active());
    select(d, "Second");
    d.key(KeyCode::Tab);
    assert_eq!(titles(d, today()), ["First"]);
    d.ctrl('z');
    assert_eq!(d.app.msg, "Undid moving Second.");
    assert_eq!(titles(d, today()), ["First", "Second"]);
    assert!(!store(d).graph_active());
}

/// 4906668879: while Delete item everywhere… asks, Ctrl-Z and Ctrl-Y change
/// nothing, so Enter deletes exactly what the question showed.
#[test]
fn undo_waits_while_delete_everywhere_asks_r124() {
    let mut o = shared("undo-confirm");
    let d = &mut o.d;
    let (alpha, _) = child(d, today(), "Alpha");
    d.key(KeyCode::Char('n'));
    d.typed("Gamma");
    d.key(KeyCode::Enter);
    select(d, "Gamma");
    d.key(KeyCode::Tab);
    let before = titles(d, today());
    assert!(!before.iter().any(|title| title == "Gamma"), "{before:?}");
    select(d, "Alpha");
    d.press(KeyEvent::new(KeyCode::Delete, KeyModifiers::SHIFT));
    assert!(d.shows("Delete item everywhere?"));
    d.press(KeyEvent::new(KeyCode::Char('z'), KeyModifiers::CONTROL));
    d.press(KeyEvent::new(KeyCode::Char('y'), KeyModifiers::CONTROL));
    assert_eq!(titles(d, today()), before, "Ctrl-Z ran under the question");
    assert!(d.shows("Delete item everywhere?"));
    d.key(KeyCode::Esc);
    assert!(store(d).note(alpha).unwrap().is_some());
    assert_eq!(titles(d, today()), before);
}
