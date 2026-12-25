//! Writing with the formatting showing, and with its signs.
use super::*;
use crate::app::page::Format;

fn page(tag: &str, body: &str) -> Desk {
    page_in(book(tag, true), body)
}

fn page_in(root: PathBuf, body: &str) -> Desk {
    let scene = first_scene(&root);
    fs::write(&scene, body).unwrap();
    let mut d = Desk::open(root, 120, 40);
    let open = d.app.open.expect("a scene is open");
    assert_eq!(d.app.project.nodes[open].path, scene);
    d.app.focus = Focus::Editor;
    d.app.editor.place(0, 0);
    d.draw();
    d
}

/// The style of the first letter of `words` on the page.
fn style_of(d: &Desk, words: &str) -> ratatui::style::Style {
    let r = d.app.rect_editor;
    let buf = d.term.backend().buffer();
    for y in r.y..r.bottom() {
        let row: Vec<&str> = (r.x..r.right()).map(|x| buf[(x, y)].symbol()).collect();
        for x in 0..row.len() {
            if row[x..].concat().starts_with(words) {
                return buf[(r.x + x as u16, y)].style();
            }
        }
    }
    panic!("{words:?} isn't on the page:\n{}", d.rows().join("\n"));
}

fn has(d: &Desk, words: &str, what: Modifier) -> bool {
    style_of(d, words).add_modifier.contains(what)
}

#[test]
fn the_page_shows_formatting_and_the_file_keeps_its_signs() {
    let body = "# The Harbour\n\nShe *was* **very** tired.\n\n• salt\n• rope\n";
    let mut d = page("page-clean", body);
    for sign in ["# The", "*was*", "**"] {
        assert!(!d.shows(sign), "{sign}");
    }
    assert!(d.shows("She was very tired."));
    assert!(has(&d, "was", Modifier::ITALIC) && has(&d, "very", Modifier::BOLD));
    assert!(!has(&d, "tired", Modifier::ITALIC | Modifier::BOLD));
    assert!(has(&d, "The Harbour", Modifier::BOLD));
    assert_eq!(style_of(&d, "The Harbour").fg, Some(d.app.theme.accent));
    assert_eq!(d.app.editor.text(), body.trim_end());

    // The other way shows what's in the file, and says so in Settings.
    d.app.run_action(palette::Action::Formatting);
    d.draw();
    assert!(d.shows("She *was* **very** tired."));
    assert!(d.shows("# The Harbour"));
    assert_eq!(d.app.editor.text(), body.trim_end());
    let rows = d.app.setting_rows();
    assert!(
        rows.iter()
            .any(|r| r.0 == "Formatting while typing · signs")
    );
    d.app.run_action(palette::Action::Formatting);
    d.draw();
    assert!(d.shows("She was very tired."));
}

#[test]
fn stars_turn_into_italics_as_they_are_typed() {
    let mut d = page("page-typed", "");
    d.typed("She *was* here");
    assert!(d.shows("She was here"));
    assert!(has(&d, "was", Modifier::ITALIC) && !has(&d, "here", Modifier::ITALIC));
    assert_eq!(d.app.editor.text(), "She *was* here");
    // Italics by the key, for what comes next.
    d.press(key_named("Ctrl-I"));
    d.typed(" now");
    d.press(key_named("Ctrl-I"));
    d.typed(" too");
    assert_eq!(d.app.editor.text(), "She *was* here *now* too");
    for _ in 0..3 {
        d.press(key_named("Ctrl-Z"));
    }
    assert!(d.app.editor.text().starts_with("She *was* here"));
}

#[test]
fn the_cursor_stands_where_the_letters_are() {
    let mut d = page("page-cursor", "He said *no* twice");
    d.key(KeyCode::End);
    let end = d.term.get_cursor_position().unwrap();
    assert_eq!(end.x, d.app.rect_editor.x + "He said no twice".len() as u16);
    // One press for each letter, none for a star.
    for _ in 0.."no twice".len() {
        d.key(KeyCode::Left);
    }
    d.typed("so, ");
    assert_eq!(d.app.editor.text().replace('*', ""), "He said so, no twice");
    assert!(has(&d, "no", Modifier::ITALIC));
    // A click goes to the letter that was clicked.
    let r = d.app.rect_editor;
    d.app.on_click(r.x + "He said so, no".len() as u16, r.y);
    d.draw();
    d.typed("t");
    assert_eq!(
        d.app.editor.text().replace('*', ""),
        "He said so, not twice"
    );
}

#[test]
fn a_paragraph_becomes_what_the_menu_says_and_goes_back() {
    let mut d = page("page-format", "Lost at sea");
    d.menu(&["Edit", "Format", "Heading"]);
    assert_eq!(d.app.editor.text(), "## Lost at sea");
    assert!(has(&d, "Lost at sea", Modifier::BOLD) && !d.shows("## Lost"));
    d.press(key_named("Ctrl-Alt-0"));
    assert_eq!(d.app.editor.text(), "Lost at sea");
    d.menu(&["Edit", "Format", "In the middle"]);
    assert_eq!(d.app.editor.text(), "{.center} Lost at sea");
    let r = d.app.rect_editor;
    let row = &d.rows()[r.y as usize];
    let before = row
        .chars()
        .skip(r.x as usize)
        .take_while(|c| *c == ' ')
        .count();
    assert_eq!(before, (r.width as usize - "Lost at sea".len()) / 2);
    d.app.format(Format::Centre);
    d.app.format(Format::Bullets);
    d.key(KeyCode::End);
    d.key(KeyCode::Enter);
    d.typed("Found");
    d.draw();
    assert!(d.shows("• Lost at sea") && d.shows("• Found"));
    d.press(key_named("Shift-Enter"));
    d.typed("the next day");
    assert!(d.app.editor.text().ends_with("Found\\nthe next day"));
    assert!(!d.shows("\\"));
}

#[test]
fn a_citation_reads_as_one_and_goes_as_one() {
    let root = book("page-cite", true);
    fs::write(
        root.join("sources.json"),
        r#"[{"id":"rao","type":"book","title":"Rain","author":[{"family":"Rao","given":"A."}]}]"#,
    )
    .unwrap();
    let mut d = page_in(root, "It rained [@rao 42].");
    assert!(d.shows("It rained (Rao 42)."), "{}", d.rows().join("\n"));
    d.key(KeyCode::End);
    d.key(KeyCode::Left);
    d.key(KeyCode::Backspace);
    assert!(d.app.editor.has_selection() && d.shows("(Rao 42)"));
    d.key(KeyCode::Backspace);
    assert_eq!(d.app.editor.text(), "It rained .");
}
