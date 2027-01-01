//! The details beside the Outline's list on a wide window, and in place of it on
//! a narrow one.

use super::*;
use grimoire_brain::model::NodeId;

struct Outlined {
    d: Desk,
    _data: tempfile::TempDir,
}

fn outlined(tag: &str, w: u16, h: u16, notes: &[&str]) -> Outlined {
    let data = tempfile::tempdir().unwrap();
    let mut d = Desk::open(book(&format!("inspector-{tag}"), true), w, h);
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

fn note(d: &mut Desk, title: &str) -> NodeId {
    let today = NodeId::Today(chrono::Local::now().date_naive());
    let store = d.app.outline_store_for_test().expect("the Outline's store");
    store
        .outline_children(Some(today), 0, 64)
        .unwrap()
        .into_iter()
        .find(|entry| entry.row.body.lines().next() == Some(title))
        .unwrap_or_else(|| panic!("no {title} today"))
        .row
        .id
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
    panic!("{title} isn't in the list:\n{}", d.rows().join("\n"));
}

/// What stands in the pane, row by row.
fn pane(d: &Desk) -> Vec<String> {
    let rows = d.rows();
    let top = rows.iter().position(|r| r.contains('┌')).expect("a pane");
    let left = rows[top].chars().position(|c| c == '┌').unwrap();
    let inside = rows[top..].iter().map(|r| r.chars().skip(left).collect());
    inside.collect()
}

fn said(d: &Desk, words: &str) -> bool {
    pane(d).iter().any(|row| row.contains(words))
}

#[test]
fn the_details_stand_beside_the_list_and_follow_the_chosen_note() {
    let mut o = outlined("beside", 150, 45, &["Alpha", "Beta", "Gamma"]);
    let d = &mut o.d;
    let (alpha, beta) = (note(d, "Alpha"), note(d, "Beta"));
    let store = d.app.outline_store_for_test().unwrap();
    store.add_link(alpha, beta).unwrap();
    select(d, "Beta");
    let before: Vec<Option<(u16, u16)>> =
        ["• Alpha", "• Beta", "• Gamma"].map(|n| d.place(n)).into();

    d.key(KeyCode::Char('i'));
    assert!(said(d, "Beta"), "{}", d.rows().join("\n"));
    assert!(said(d, "BACKLINKS  1") && said(d, "Alpha"));
    assert!(!said(d, "LINKS  0"), "nothing is said about nothing");
    let after: Vec<Option<(u16, u16)>> =
        ["• Alpha", "• Beta", "• Gamma"].map(|n| d.place(n)).into();
    assert_eq!(before, after, "the list stays where it is");
    assert!(d.shows("I Close details"));

    // It goes along with the list, and a number opens what it stands before.
    d.key(KeyCode::Up);
    assert!(said(d, "LINKS  1") && !said(d, "BACKLINKS"));
    let row = pane(d).into_iter().find(|r| r.contains("link")).unwrap();
    assert!(row.trim_start_matches(['│', ' ']).starts_with('1'), "{row}");
    d.key(KeyCode::Char('1'));
    assert!(d.info().contains("› Beta"), "{}", d.info());
    d.key(KeyCode::Left);

    // The rest of the keys do what they did: Tab still sets a note in.
    select(d, "Gamma");
    d.key(KeyCode::Tab);
    assert!(!d.rows().iter().any(|r| r.contains("› • Gamma")));

    d.key(KeyCode::Char('i'));
    assert!(!d.rows().iter().any(|r| r.contains('┌')));
    d.key(KeyCode::Char('i'));
    d.key(KeyCode::Esc);
    assert!(!d.rows().iter().any(|r| r.contains('┌')));
    assert_eq!(d.app.overlay, Overlay::None, "the first Esc only closes it");
}

#[test]
fn a_tag_added_to_the_note_shows_at_once_and_a_click_opens_a_link() {
    let mut o = outlined("click", 150, 45, &["Alpha", "Beta", "harbour"]);
    let d = &mut o.d;
    let (alpha, beta) = (note(d, "Alpha"), note(d, "Beta"));
    let store = d.app.outline_store_for_test().unwrap();
    store.add_link(alpha, beta).unwrap();
    select(d, "Alpha");
    d.key(KeyCode::Char('i'));
    d.key(KeyCode::Char('#'));
    d.typed("harbour");
    // The list gives way to the box, and the details stay.
    assert!(said(d, "LINKS  1"));
    d.key(KeyCode::Enter);
    d.draw();
    assert!(
        said(d, "TAGS") && said(d, "#harbour"),
        "{}",
        pane(d).join("\n")
    );

    let rows = d.rows();
    let y = rows.iter().position(|r| r.contains("link ")).unwrap();
    let at = rows[y].find("link ").unwrap();
    let x = rows[y][..at].chars().count() + 14;
    d.click(x as u16, y as u16);
    assert!(d.info().contains("› Beta"), "{}", d.info());
}

#[test]
fn a_narrow_window_has_the_details_in_place_of_the_list() {
    let mut o = outlined("narrow", 100, 30, &["Alpha"]);
    let d = &mut o.d;
    select(d, "Alpha");
    d.key(KeyCode::Char('i'));
    assert!(d.shows("Locations · 1 place"), "{}", d.rows().join("\n"));
    assert!(!d.rows().iter().any(|r| r.contains('┌')));
    d.key(KeyCode::Esc);
    assert!(d.shows("› • Alpha"));
}

/// The details couldn't be read once. They're tried again, also when nothing in
/// Commonplace has changed since.
#[test]
fn details_that_could_not_be_read_come_by_themselves() {
    let mut o = outlined("again", 150, 45, &["Alpha", "Beta"]);
    let d = &mut o.d;
    let (alpha, beta) = (note(d, "Alpha"), note(d, "Beta"));
    let store = d.app.outline_store_for_test().unwrap();
    store.add_link(alpha, beta).unwrap();
    select(d, "Beta");
    d.app.details_cant_be_read_for_test(true);
    d.key(KeyCode::Char('i'));
    assert!(said(d, "Couldn't read"), "{}", d.rows().join("\n"));
    d.app.details_cant_be_read_for_test(false);
    std::thread::sleep(std::time::Duration::from_millis(1100));
    d.draw();
    assert!(said(d, "BACKLINKS  1"), "{}", d.rows().join("\n"));
}

/// A note that couldn't be saved closes the notes' store until something wants
/// it again. Another row can be clicked meanwhile.
#[test]
fn another_notes_links_never_stand_under_this_ones_title() {
    let mut o = outlined("gone", 150, 45, &["Alpha", "Beta", "Gamma"]);
    let d = &mut o.d;
    let (alpha, beta) = (note(d, "Alpha"), note(d, "Beta"));
    let store = d.app.outline_store_for_test().unwrap();
    store.add_link(alpha, beta).unwrap();
    select(d, "Alpha");
    d.key(KeyCode::Char('i'));
    assert!(said(d, "LINKS  1"), "{}", d.rows().join("\n"));
    d.app.outline_store_is_gone_for_test();
    d.draw();
    assert!(said(d, "LINKS  1"), "they are still Alpha's");
    let rows = d.rows();
    let y = rows.iter().position(|r| r.contains("• Gamma")).unwrap();
    let at = rows[y].find("Gamma").unwrap();
    let x = rows[y][..at].chars().count();
    d.click(x as u16, y as u16);
    d.draw();
    assert!(said(d, "Gamma"), "{}", d.rows().join("\n"));
    assert!(!said(d, "LINKS  1"), "{}", d.rows().join("\n"));
}

/// A tall window shows more links than there are numbers, with nothing below
/// them. `Page Down` still gives each one a number.
#[test]
fn every_link_in_the_details_gets_a_number_on_some_page() {
    let ports: Vec<String> = ('A'..='L').map(|c| format!("Port {c}")).collect();
    let mut all = vec!["Alpha"];
    all.extend(ports.iter().map(String::as_str));
    let mut o = outlined("numbers", 150, 60, &all);
    let d = &mut o.d;
    let alpha = note(d, "Alpha");
    for port in &ports {
        let port = note(d, port);
        let store = d.app.outline_store_for_test().unwrap();
        store.add_link(alpha, port).unwrap();
    }
    for _ in 0..3 {
        select(d, "Alpha");
    }
    d.key(KeyCode::Char('i'));
    assert!(said(d, "LINKS  12"), "{}", d.rows().join("\n"));
    let numbered = |d: &Desk| -> Vec<(char, String)> {
        let rows = pane(d).into_iter().filter(|r| r.contains("link "));
        rows.filter_map(|r| {
            let r = r.trim_start_matches(['│', ' ']).to_string();
            let number = r.chars().next().filter(char::is_ascii_digit)?;
            let port = ports.iter().find(|p| r.contains(*p))?;
            Some((number, port.clone()))
        })
        .collect()
    };
    let mut seen: Vec<String> = numbered(d).into_iter().map(|(_, port)| port).collect();
    assert_eq!(seen.len(), 9);
    d.key(KeyCode::PageDown);
    let after = numbered(d);
    seen.extend(after.iter().map(|(_, port)| port.clone()));
    seen.sort();
    seen.dedup();
    assert_eq!(seen, ports, "{}", pane(d).join("\n"));

    let (number, port) = after.last().unwrap();
    d.key(KeyCode::Char(*number));
    assert!(d.info().contains(&format!("› {port}")), "{}", d.info());
}
