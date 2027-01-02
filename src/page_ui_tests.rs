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
    assert!(
        !style_of(&d, "tired")
            .add_modifier
            .intersects(Modifier::ITALIC | Modifier::BOLD)
    );
    assert!(has(&d, "The Harbour", Modifier::BOLD));
    assert_eq!(style_of(&d, "The Harbour").fg, Some(d.app.theme.accent));
    assert_eq!(d.app.editor.text(), body);

    // The other way shows what's in the file, and says so in Settings.
    d.app.run_action(palette::Action::Formatting);
    d.draw();
    assert!(d.shows("She *was* **very** tired."));
    assert!(d.shows("# The Harbour"));
    assert_eq!(d.app.editor.text(), body);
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
    d.typed("She *was* here ");
    assert!(d.shows("She was here"));
    assert!(has(&d, "was", Modifier::ITALIC) && !has(&d, "here", Modifier::ITALIC));
    assert_eq!(d.app.editor.text(), "She *was* here ");
    // Italics by the key, for what comes next.
    d.press(key_named("Ctrl-I"));
    d.typed("now");
    d.press(key_named("Ctrl-I"));
    d.typed(" too");
    assert_eq!(d.app.editor.text(), "She *was* here *now* too");
    // A word and the space after it are one step.
    for _ in 0..2 {
        d.press(key_named("Ctrl-Z"));
    }
    assert_eq!(d.app.editor.text(), "She *was* here ");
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
    assert!(d.app.editor.text().ends_with("Found\\\nthe next day"));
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
    let mut d = page_in(root, "It rained [@rao, p. 42].");
    assert!(d.shows("It rained (Rao 42)."), "{}", d.rows().join("\n"));
    d.key(KeyCode::End);
    d.key(KeyCode::Left);
    d.key(KeyCode::Backspace);
    assert!(d.app.editor.has_selection() && d.shows("(Rao 42)"));
    d.key(KeyCode::Backspace);
    assert_eq!(d.app.editor.text(), "It rained .");
}

#[test]
fn the_source_is_the_same_text_with_the_same_undo() {
    let mut d = page("page-source", "# One\n\nShe *was* tired.\n- Yes.\n");
    d.app.editor.place(2, 0);
    d.app.run_action(palette::Action::Source);
    d.draw();
    for shown in [
        "= One",
        "She _was_ tired.",
        "\\- Yes.",
        "What you change here",
    ] {
        assert!(d.shows(shown), "{shown}:\n{}", d.rows().join("\n"));
    }
    // The cursor stands in the paragraph it was in.
    d.key(KeyCode::End);
    for c in " Very.".chars() {
        d.key(KeyCode::Char(c));
    }
    assert_eq!(
        d.app.editor.text(),
        "# One\n\nShe *was* tired. Very.\n- Yes.\n"
    );
    d.ctrl('z');
    d.draw();
    assert!(d.shows("She _was_ tired."));
    assert!(!d.app.editor.text().contains("Very"));
    d.ctrl('y');
    assert!(d.app.editor.text().contains("tired. Very."));

    // Half a call can't be read. It is kept as it is and named, and the rest
    // of the scene stays what it was.
    d.key(KeyCode::Enter);
    d.key(KeyCode::Enter);
    for c in "#align(center)[Low".chars() {
        d.key(KeyCode::Char(c));
    }
    d.draw();
    assert!(d.shows("Line 6:"), "{}", d.rows().join("\n"));
    // The page waits for the rest, though not for long.
    assert!(!d.app.editor.text().contains("Low"));
    d.app.page_follows_source();
    assert!(d.app.editor.text().contains("```typst\n#align(center)[Low"));
    assert!(
        d.app
            .editor
            .text()
            .starts_with("# One\n\nShe *was* tired. Very.")
    );
    d.key(KeyCode::Char(']'));
    d.draw();
    assert!(d.shows("What you change here"));
    assert!(d.app.editor.text().contains("{.center} Low"));

    d.key(KeyCode::Esc);
    d.draw();
    assert_eq!(d.app.overlay, Overlay::None);
    assert!(!d.shows("#align"));
    let open = d.app.open.unwrap();
    assert_eq!(d.app.project.nodes[open].body, d.app.editor.text());
}

#[test]
fn r4_box_source_typing_starts_a_new_undo_step() {
    if !shelf_home("page_ui_tests::r4_box_source_typing_starts_a_new_undo_step") {
        return;
    }
    let mut d = page("source-undo-boundary", "A lamp.");
    let _ = on_key(&mut d.app, key_named("B"), &mut d.armed);
    assert_eq!(d.app.editor.text(), "BA lamp.");
    d.app.run_action(palette::Action::Source);
    let _ = on_key(&mut d.app, key_named("C"), &mut d.armed);
    d.app.page_follows_source();
    assert_eq!(d.app.editor.text(), "CBA lamp.");
    d.ctrl('z');
    assert_eq!(d.app.editor.text(), "BA lamp.");
    d.ctrl('y');
    assert_eq!(d.app.editor.text(), "CBA lamp.");
}

#[test]
fn a_click_and_a_paste_work_in_the_source() {
    let mut d = page("page-source-click", "One.\n\nTwo.\n");
    d.app.run_action(palette::Action::Source);
    d.draw();
    let rows = d.rows();
    let y = rows.iter().position(|r| r.contains("Two.")).unwrap();
    let x = rows[y].chars().collect::<Vec<_>>();
    let x = (0..x.len())
        .find(|&i| x[i..].starts_with(&['T', 'w', 'o']))
        .unwrap();
    d.app.on_click(x as u16 + 3, y as u16);
    d.app.paste(" and *a half*");
    assert_eq!(d.app.editor.text(), "One.\n\nTwo and **a half**.\n");
}

#[test]
fn the_chapter_can_have_the_screen_to_itself() {
    let mut d = page(
        "page-alone",
        "One.
",
    );
    assert!(!d.app.rect_tree.is_empty());
    d.app.run_action(palette::Action::TreeBeside);
    d.draw();
    assert!(d.app.rect_tree.is_empty(), "the outline is away");
    let title = d.app.project.meta.title.clone();
    let path = d.place(&format!("{title} ›")).expect("where you are");
    // Tab brings the outline, and opening a scene sends it away.
    d.key(KeyCode::Tab);
    assert_eq!(d.app.focus, Focus::Tree);
    assert!(!d.app.rect_tree.is_empty());
    d.key(KeyCode::Enter);
    assert!(d.app.focus.is_editor() && d.app.rect_tree.is_empty());
    d.click(path.0, path.1);
    assert_eq!(d.app.focus, Focus::Tree);
    let rows = d.app.setting_rows();
    let says = "Outline while writing · only when you go to it";
    assert!(rows.iter().any(|r| r.0 == says));
}

#[test]
#[cfg(target_os = "linux")]
fn big_headings_take_two_rows_and_the_cursor_knows_it() {
    let mut d = page(
        "page-big",
        "Before.
# The Harbour
After.
### Small
",
    );
    let after = d.place("After.").unwrap();
    d.app.run_action(palette::Action::Headings);
    d.draw();
    assert!(
        d.shows("T h e   H a r b o u r"),
        "{}",
        d.rows().join(
            "
"
        )
    );
    assert!(d.shows("Small"), "a small heading stays small");
    assert_eq!(d.place("After.").unwrap().1, after.1 + 1);
    // Down and Up go by lines, not by halves of one.
    d.app.editor.place(0, 0);
    d.draw();
    for line in [1, 2, 1, 0] {
        let key = if line > d.app.editor.cy {
            KeyCode::Down
        } else {
            KeyCode::Up
        };
        d.key(key);
        assert_eq!(d.app.editor.cy, line);
    }
    // A click on either half is on the letter.
    let at = d.place("H a r").unwrap();
    for y in [at.1, at.1 + 1] {
        d.click(at.0 + 2, y);
        assert_eq!((d.app.editor.cy, d.app.editor.cx), (1, 7));
    }
    d.typed("x");
    assert_eq!(d.app.editor.lines[1], "# The Hxarbour");
    d.app.run_action(palette::Action::Headings);
    d.app.run_action(palette::Action::Headings);
    d.draw();
    assert!(d.shows("The Hxarbour"));
}
