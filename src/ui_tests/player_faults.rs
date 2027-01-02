//! What the writer of `player.rs` found on the desk, each in its fewest steps.
//! Every test here fails until its fault is fixed.

use super::*;
use crate::palette::Action;

/// The rows of the manuscript, as the outline shows them.
pub(super) fn outline(d: &Desk) -> Vec<String> {
    let nodes = &d.app.project.nodes;
    let row =
        |&i: &usize| (nodes[i].in_manuscript && nodes[i].depth > 0).then(|| nodes[i].title.clone());
    d.app.visible.iter().filter_map(row).collect()
}

pub(super) fn open_all(d: &mut Desk) {
    let nodes = &mut d.app.project.nodes;
    nodes.iter_mut().for_each(|n| n.expanded = true);
    d.app.refresh_visible();
}

/// Select a row of the outline, the `n`th with that title.
pub(super) fn pick(d: &mut Desk, title: &str, n: usize) {
    d.app.focus = Focus::Tree;
    let nodes = &d.app.project.nodes;
    let rows = d.app.visible.iter().enumerate();
    let mut rows = rows.filter(|(_, i)| nodes[**i].title == title);
    d.app.sel = rows.nth(n).unwrap().0;
    d.draw();
}

/// A project with one part, one chapter and those scenes.
pub(super) fn small(tag: &str, scenes: &[(&str, &str)]) -> Desk {
    let root = book(tag, true);
    let part = root.join("manuscript");
    fs::remove_dir_all(&part).unwrap();
    let chapter = part.join("01-Part-One/01-Rain");
    fs::create_dir_all(&chapter).unwrap();
    for (i, (title, words)) in scenes.iter().enumerate() {
        let file = format!("0{}-{title}.md", i + 1);
        let words = format!("---\ntitle: \"{title}\"\n---\n\n{words}\n");
        fs::write(chapter.join(file), words).unwrap();
    }
    Desk::open(root, 100, 40)
}

/// The words of the open scene, and what the page shows of it.
fn shown(d: &Desk) -> String {
    let e = &d.app.editor;
    let line = |y| e.face(y).letters().into_iter().collect::<String>();
    (0..e.lines.len()).map(line).collect::<Vec<_>>().join("\n")
}

/// A scene goes to the Trash. Then its chapter moves, or gets another name.
/// Brought back, the scene isn't in its chapter: a new one is made for it, with
/// the old name and the old place.
#[test]
fn a_scene_comes_back_to_its_chapter_wherever_that_is() {
    let mut d = small(
        "back-home",
        &[("Lamp", "It burned."), ("Ferry", "It left.")],
    );
    pick(&mut d, "Ferry", 0);
    d.keys(&[KeyCode::Char('d'), KeyCode::Char('y')]);
    pick(&mut d, "Rain", 0);
    d.key(KeyCode::Char('r'));
    d.typed("Storm");
    d.key(KeyCode::Enter);
    open_all(&mut d);
    pick(&mut d, "Ferry", 0);
    d.key(KeyCode::Char('u'));
    assert_eq!(outline(&d), ["Part One", "Storm", "Lamp", "Ferry"]);
}

/// The last scene of a chapter goes to the Trash, a new one is written, and the
/// old one is brought back. Now both have the number 2, and stand by their
/// names. A new name for one of them moves it past the other.
#[test]
fn a_new_name_moves_nothing() {
    let mut d = small(
        "name-moves",
        &[("Lamp", "It burned."), ("Ferry", "It left.")],
    );
    pick(&mut d, "Ferry", 0);
    d.keys(&[KeyCode::Char('d'), KeyCode::Char('y')]);
    pick(&mut d, "Lamp", 0);
    d.key(KeyCode::Char('n'));
    d.typed("Storm");
    d.key(KeyCode::Enter);
    open_all(&mut d);
    pick(&mut d, "Ferry", 0);
    d.key(KeyCode::Char('u'));
    let was = outline(&d);
    assert_eq!(was, ["Part One", "Rain", "Lamp", "Ferry", "Storm"]);
    pick(&mut d, "Storm", 0);
    d.key(KeyCode::Char('r'));
    d.typed("Dawn");
    d.key(KeyCode::Enter);
    assert_eq!(outline(&d), ["Part One", "Rain", "Lamp", "Ferry", "Dawn"]);
}

/// The page shows a ship's name in italics, and the search doesn't find it
/// together with the word after it. Nor a word with its first letter in bold.
#[test]
fn the_search_finds_what_the_page_shows() {
    let words = "The *Kestrel* sailed at dawn. **O**nce more.";
    let mut d = small("italic-search", &[("Lamp", words)]);
    for said in ["Kestrel sailed", "Once"] {
        assert!(shown(&d).contains(said), "{}", shown(&d));
        d.run_find(said);
        let Overlay::FindBook { hits, .. } = &d.app.overlay else {
            panic!("{}", d.screen());
        };
        assert_eq!(hits.len(), 1, "{said}");
        d.app.overlay = Overlay::None;
    }
}

impl Desk {
    fn run_find(&mut self, words: &str) {
        self.app.open_find_book(String::new());
        self.typed(words);
    }
}

/// A heart, and a word right after it without a space.
#[test]
fn the_search_finds_a_word_after_a_sign() {
    let mut d = small("heart-search", &[("Lamp", "She wrote ❤️Kestrel on it.")]);
    d.run_find("Kestrel");
    let Overlay::FindBook { hits, .. } = &d.app.overlay else {
        panic!("{}", d.screen());
    };
    assert_eq!(hits.len(), 1);
}

/// A line begins with a number and is no item, like a date. The writer opens
/// Source and types a word before it. On the page the whole paragraph is a
/// piece of code now, with the signs of Typst in it.
#[test]
fn words_typed_before_a_date_in_source_stay_words() {
    let mut d = small("date-source", &[("Lamp", "24. December was cold.")]);
    d.key(KeyCode::Tab);
    assert_eq!(shown(&d).trim_end(), "24. December was cold.");
    d.app.run_action(Action::Source);
    d.press(KeyEvent::new(KeyCode::Home, KeyModifiers::CONTROL));
    d.typed("On ");
    d.key(KeyCode::Esc);
    assert_eq!(shown(&d).trim_end(), "On 24. December was cold.");
}

/// A paragraph was made a quotation and has no words yet. Any change in Source,
/// anywhere in the scene, turns it into a piece of code on the page.
#[test]
fn an_empty_quotation_stays_one() {
    let mut d = small("quote-source", &[("Lamp", "It burned.\n> \nIt went out.")]);
    d.key(KeyCode::Tab);
    d.app.run_action(Action::Source);
    d.press(KeyEvent::new(KeyCode::Home, KeyModifiers::CONTROL));
    d.typed("Then ");
    d.key(KeyCode::Esc);
    assert_eq!(shown(&d).trim_end(), "Then It burned.\n\nIt went out.");
    let block = d.app.editor.face(1).block;
    assert_eq!(block, grimoire_core::clean::Block::Quote);
}

/// The same as `a_poem_on_the_right_can_have_a_gap` in
/// `crates/grimoire-core/tests/play_exports_faults.rs`, from the Export box.
#[test]
fn exporting_a_poem_on_the_right_leaves_the_desk_open() {
    let poem = "{.right} > The lamp is out\n{.right} > \n{.right} > The sea is in";
    let mut d = small("poem-export", &[("Lamp", poem)]);
    d.app.run_action(Action::Export);
    d.draw();
    d.key(KeyCode::Char('x'));
    assert!(d.root.join("exports").is_dir(), "{}", d.screen());
}

/// Every chapter has a scene with the name Lamp. One is on the page, the one of
/// the next chapter in the second pane. The first is moved into that chapter:
/// both get the file name the other pane had. From then on nothing is saved.
#[test]
fn a_scene_that_is_moved_beside_an_open_one_is_still_saved() {
    let d = small("two-lamps", &[("Lamp", "It burned.")]);
    let root = d.app.project.root.clone();
    let next = root.join("manuscript/01-Part-One/02-Storm");
    fs::create_dir_all(&next).unwrap();
    let words = "---\ntitle: \"Lamp\"\n---\n\nIt blew.\n";
    fs::write(next.join("01-Lamp.md"), words).unwrap();
    let mut w = Desk::open(root.clone(), 100, 40);
    open_all(&mut w);
    w.run(Action::EditSecondary(next.join("01-Lamp.md")));
    pick(&mut w, "Lamp", 0);
    w.key(KeyCode::Enter);
    w.app.focus = Focus::Tree;
    w.key(KeyCode::Char('J'));
    assert_eq!(outline(&w), ["Part One", "Rain", "Storm", "Lamp", "Lamp"]);
    w.app.focus = Focus::Editor;
    w.typed("Suddenly ");
    assert!(w.app.commit_saves(), "{}", w.app.msg);
    let disk = fs::read_to_string(next.join("01-Lamp.md")).unwrap();
    assert!(disk.contains("Suddenly It burned."), "{disk}");
}

/// A word is replaced in the whole project, and Ctrl-Z takes that back. The
/// next Ctrl-Z puts the new word back, in the open scene only.
#[test]
fn undoing_on_after_a_replacement_never_brings_it_back() {
    let scenes = [("Lamp", "It burned."), ("Ferry", "The boat burned.")];
    let mut d = small("replace-twice", &scenes);
    pick(&mut d, "Lamp", 0);
    d.key(KeyCode::Enter);
    d.typed("Then ");
    d.run(Action::FindInBook);
    d.typed("burned");
    d.key(KeyCode::Tab);
    d.typed("sank");
    d.ctrl('r');
    d.key(KeyCode::Char('y'));
    d.key(KeyCode::Esc);
    d.key(KeyCode::Esc);
    assert_eq!(shown(&d).trim_end(), "Then It sank.");
    d.ctrl('z');
    assert_eq!(shown(&d).trim_end(), "Then It burned.");
    d.ctrl('z');
    assert_eq!(shown(&d).trim_end(), "It burned.");
}

/// A scene is brought back from the Trash, that is undone, and it's brought
/// back again. Now it stands outside every chapter.
#[test]
fn a_scene_that_is_brought_back_twice_is_in_its_chapter() {
    let mut d = small("twice", &[("Lamp", "It burned."), ("Ferry", "It left.")]);
    let home = d.root.join("manuscript/01-Part-One/01-Rain");
    pick(&mut d, "Ferry", 0);
    d.keys(&[KeyCode::Char('d'), KeyCode::Char('y')]);
    open_all(&mut d);
    pick(&mut d, "Ferry", 0);
    d.key(KeyCode::Char('u'));
    assert!(home.join("02-Ferry.md").is_file());
    d.ctrl('z');
    open_all(&mut d);
    pick(&mut d, "Ferry", 0);
    d.key(KeyCode::Char('u'));
    let nodes = &d.app.project.nodes;
    let ferry = nodes.iter().find(|n| n.title == "Ferry").unwrap();
    assert_eq!(ferry.path, home.join("02-Ferry.md"));
}

#[test]
fn a_whole_heading_or_quotation_can_be_cut_and_pasted() {
    use grimoire_core::clean::Block;

    for (sign, kind) in [("# ", Block::Heading(1)), ("> ", Block::Quote)] {
        let body = format!("{sign}Storm\nIt rained.\n");
        let mut d = small("cut-paragraph", &[("Lamp", &body)]);
        pick(&mut d, "Lamp", 0);
        d.key(KeyCode::Enter);
        d.app.focus = Focus::Editor;
        let face = d.app.editor.face(0);
        d.app.editor.select((0, face.place(0)), (0, face.end()));
        d.app.cut();
        d.app.editor.place(2, 0);
        let clip = d.app.clip.clone();
        d.app.paste(&clip);
        let pasted = d.app.editor.face(2);
        assert_eq!(pasted.block, kind);
        assert_eq!(pasted.letters().into_iter().collect::<String>(), "Storm");
    }
}

#[test]
fn one_line_pasted_on_a_blank_paragraph_keeps_its_kind_after_saving() {
    use grimoire_core::clean::Block;

    for (line, kind, words) in [
        ("# The Storm", Block::Heading(1), "The Storm"),
        ("- milk", Block::Bullet, "milk"),
        ("1. First", Block::Number(1), "First"),
        ("> words", Block::Quote, "words"),
        (
            "1984. That was the year",
            Block::Text,
            "1984. That was the year",
        ),
    ] {
        let mut d = small("paste-paragraph", &[("Lamp", "")]);
        pick(&mut d, "Lamp", 0);
        d.key(KeyCode::Enter);
        d.app.focus = Focus::Editor;
        d.app.paste(line);
        let face = d.app.editor.face(0);
        assert_eq!(face.block, kind, "{line}");
        assert_eq!(face.letters().into_iter().collect::<String>(), words);
        d.ctrl('z');
        assert!(shown(&d).trim().is_empty());
        d.ctrl('y');
        assert!(d.app.commit_saves(), "{}", d.app.msg);
        let mut reopened = Desk::open(d.root.clone(), 100, 40);
        pick(&mut reopened, "Lamp", 0);
        reopened.key(KeyCode::Enter);
        let face = reopened.app.editor.face(0);
        assert_eq!(face.block, kind, "{line}");
        assert_eq!(face.letters().into_iter().collect::<String>(), words);
    }
}

/// The cursor is above what was in view, and below it is nothing. The words
/// above it fill the page, or it would look empty.
#[test]
fn the_words_above_show_when_the_end_of_a_scene_is_cut() {
    let lines: Vec<_> = (0..90).map(|n| format!("Line {n}.")).collect();
    let mut d = small("cut-end", &[("Lamp", &lines.join("\n"))]);
    pick(&mut d, "Lamp", 0);
    d.key(KeyCode::Enter);
    let view = d.app.edit_height;
    assert!(view > 10);
    // From above the page, and from its first line.
    for above in [10, 0] {
        let end = d.app.editor.lines.len() - 1;
        d.app.editor.place(end, 0);
        d.draw();
        let first = d.app.editor.scroll - above;
        d.app.editor.select((first, 0), (end, 0));
        d.key(KeyCode::Backspace);
        let last = format!("Line {}.", first - 1);
        let high = format!("Line {}.", first - view / 2);
        assert!(d.shows(&last) && d.shows(&high), "{}", d.screen());
        assert!(d.app.editor.undo());
    }
    // Looking past the end and clicking there moves nothing.
    let end = d.app.editor.lines.len() - 1;
    d.app.editor.place(end, 0);
    d.draw();
    d.app.editor.scroll = end - 4;
    d.app.editor.place(end - 2, 0);
    d.draw();
    assert_eq!(d.app.editor.scroll, end - 4);
}

/// What is left of a scene fits on the page, so its first line shows again,
/// wherever the cursor is.
#[test]
fn a_scene_that_fits_again_is_shown_from_its_first_line() {
    let lines: Vec<_> = (0..90).map(|n| format!("Line {n}.")).collect();
    let mut d = small("fits-again", &[("Lamp", &lines.join("\n"))]);
    pick(&mut d, "Lamp", 0);
    d.key(KeyCode::Enter);
    let view = d.app.edit_height;
    assert!(view > 20);
    d.app.editor.set_text(&lines[..view + 3].join("\n"));
    d.app.editor.place(view + 2, 0);
    d.draw();
    assert!(!d.shows("Line 0."), "{}", d.screen());
    d.app.editor.select((view - 5, 0), (view + 2, 0));
    d.key(KeyCode::Backspace);
    assert!(d.shows("Line 0."), "{}", d.screen());
}

/// One of the scenes was saved by somebody else right before Ctrl-Z. Theirs is
/// the scene then, and the others are undone.
#[test]
fn a_scene_that_changed_elsewhere_isnt_called_undone() {
    let scenes = [("Lamp", "It burned."), ("Ferry", "The boat burned.")];
    let mut d = small("replace-elsewhere", &scenes);
    let home = d.root.join("manuscript/01-Part-One/01-Rain");
    pick(&mut d, "Lamp", 0);
    d.key(KeyCode::Enter);
    d.run(Action::FindInBook);
    d.typed("burned");
    d.key(KeyCode::Tab);
    d.typed("sank");
    d.ctrl('r');
    d.key(KeyCode::Char('y'));
    d.key(KeyCode::Esc);
    d.key(KeyCode::Esc);
    let ferry = home.join("02-Ferry.md");
    let theirs = fs::read_to_string(&ferry).unwrap() + "\nThey swam.\n";
    assert!(theirs.contains("The boat sank."), "{theirs}");
    fs::write(&ferry, &theirs).unwrap();
    d.ctrl('z');
    let lamp = fs::read_to_string(home.join("01-Lamp.md")).unwrap();
    assert!(lamp.contains("It burned."), "{lamp}");
    assert_eq!(fs::read_to_string(&ferry).unwrap(), theirs);
    assert!(d.app.msg.contains("1 scene changed since"), "{}", d.app.msg);
}

/// Deleting the open scene closes it. The menu's Undo is what a writer looks
/// for then, as Ctrl-Z would bring it back.
#[test]
fn the_menu_brings_back_the_open_scene_that_was_deleted() {
    use crate::palette::Title;

    let scenes = [("Lamp", "It burned."), ("Ferry", "The boat burned.")];
    let mut d = small("menu-undo", &scenes);
    let lamp = d.root.join("manuscript/01-Part-One/01-Rain/01-Lamp.md");
    let dim = |d: &Desk, action: Action| {
        let rows = d.app.bar_rows(Title::Edit);
        rows.iter().find(|r| r.action == action).unwrap().dim
    };
    pick(&mut d, "Lamp", 0);
    d.key(KeyCode::Enter);
    d.app.focus = Focus::Tree;
    d.keys(&[KeyCode::Char('d'), KeyCode::Char('y')]);
    assert!(!lamp.exists() && d.app.open.is_none());
    assert_eq!(dim(&d, Action::Undo), None);
    assert!(dim(&d, Action::Redo).is_some());
    assert!(dim(&d, Action::Cut).is_some());
    d.menu(&["Edit", "Undo"]);
    assert!(lamp.is_file(), "{}", d.app.msg);
    d.app.open = None;
    assert_eq!(dim(&d, Action::Redo), None);
    d.menu(&["Edit", "Redo"]);
    assert!(!lamp.exists(), "{}", d.app.msg);
}

/// Stars can't say every half of a word. The key says so then, and leaves
/// nothing to undo.
#[test]
fn a_look_that_cant_be_says_so() {
    let mut d = small("half-look", &[("Lamp", "three**won,** four")]);
    pick(&mut d, "Lamp", 0);
    d.key(KeyCode::Enter);
    d.app.focus = Focus::Editor;
    d.key(KeyCode::Home);
    for _ in 0.."threewon, four".len() {
        d.press(KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT));
    }
    d.ctrl('i');
    assert_eq!(d.app.editor.text().trim(), "three**won,** four");
    assert!(
        d.app.msg.contains("can't start or stop here"),
        "{}",
        d.app.msg
    );
    assert!(!d.app.editor.undo(), "nothing was done");
    d.ctrl('b');
    assert_eq!(d.app.editor.text().trim(), "**threewon, four**");
    assert!(
        !d.app.msg.contains("can't start or stop here"),
        "{}",
        d.app.msg
    );
}

/// In a note or a link it says that nothing begins there.
#[test]
fn a_look_that_cant_begin_in_a_note_says_so() {
    let mut d = small("note-look", &[("Lamp", "%%oil %%")]);
    pick(&mut d, "Lamp", 0);
    d.key(KeyCode::Enter);
    d.app.focus = Focus::Editor;
    d.app.editor.cx = "%%oil ".len();
    d.ctrl('i');
    assert!(!d.app.msg.contains("type next"), "{}", d.app.msg);
    assert!(
        d.app.msg.contains("can't start or stop here"),
        "{}",
        d.app.msg
    );
}

/// A word is replaced everywhere, and the chapter goes to the Trash. Both are
/// taken back. The files end with a line of their own, and that's no change.
#[test]
fn a_replacement_is_undone_after_its_chapter_was_in_the_trash() {
    let mut d = small("replace-trash", &[("Lamp", ""), ("Ferry", "It left.")]);
    pick(&mut d, "Lamp", 0);
    d.key(KeyCode::Enter);
    d.app.focus = Focus::Editor;
    d.typed("The oil lamp");
    let first = d.app.project.nodes[d.app.open.unwrap()].path.clone();
    d.run_find("oil");
    d.key(KeyCode::Tab);
    d.typed("gas");
    d.ctrl('r');
    d.key(KeyCode::Char('y'));
    d.keys(&[KeyCode::Esc, KeyCode::Esc]);
    let says = |words: &str| fs::read_to_string(&first).unwrap().contains(words);
    assert!(says("The gas lamp"), "{}", d.app.msg);
    pick(&mut d, "Rain", 0);
    d.keys(&[KeyCode::Char('d'), KeyCode::Char('y')]);
    assert!(!first.exists(), "{}", d.app.msg);
    d.app.focus = Focus::Tree;
    d.ctrl('z');
    assert!(says("The gas lamp"), "{}", d.app.msg);
    d.ctrl('z');
    assert!(says("The oil lamp"), "{}", d.app.msg);
    assert!(!d.app.msg.contains("changed since"), "{}", d.app.msg);
    d.ctrl('y');
    assert!(says("The gas lamp"), "{}", d.app.msg);
}

/// A word is replaced everywhere, and a scene is made. Both are taken back.
#[test]
fn a_replacement_is_undone_after_a_scene_was_made() {
    let mut d = small("replace-made", &[("Lamp", ""), ("Ferry", "It left.")]);
    pick(&mut d, "Lamp", 0);
    d.key(KeyCode::Enter);
    d.app.focus = Focus::Editor;
    d.typed("The oil lamp");
    let first = d.app.project.nodes[d.app.open.unwrap()].path.clone();
    d.run_find("oil");
    d.key(KeyCode::Tab);
    d.typed("gas");
    d.ctrl('r');
    d.key(KeyCode::Char('y'));
    d.keys(&[KeyCode::Esc, KeyCode::Esc]);
    let says = |words: &str| fs::read_to_string(&first).unwrap().contains(words);
    assert!(says("The gas lamp"), "{}", d.app.msg);
    pick(&mut d, "Lamp", 0);
    d.key(KeyCode::Char('n'));
    d.typed("Storm");
    d.key(KeyCode::Enter);
    assert!(d.app.msg.contains("made Storm"), "{}", d.app.msg);
    d.app.focus = Focus::Tree;
    d.ctrl('z');
    assert!(says("The gas lamp"), "{}", d.app.msg);
    d.app.focus = Focus::Tree;
    d.ctrl('z');
    assert!(says("The oil lamp"), "{}", d.app.msg);
    assert!(!d.app.msg.contains("changed since"), "{}", d.app.msg);
}

/// The outline changes while a scene is open. That's no step in the scene, so
/// `Ctrl-Z` there takes back the words.
#[test]
fn a_change_in_the_outline_is_no_step_in_the_open_scene() {
    let mut d = small("outline-no-step", &[("Lamp", ""), ("Ferry", "It left.")]);
    pick(&mut d, "Lamp", 0);
    d.key(KeyCode::Enter);
    d.app.focus = Focus::Editor;
    d.typed("The");
    d.ctrl('s');
    assert_eq!(d.app.editor.text(), "The");
    d.app.move_selected(false);
    assert!(d.app.msg.contains("moved"), "{}", d.app.msg);
    d.app.focus = Focus::Editor;
    d.ctrl('z');
    assert_eq!(d.app.editor.text().trim_end(), "");
}
