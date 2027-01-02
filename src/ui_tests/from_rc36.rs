//! Projects that RC36's own app wrote, opened and moved to the new format
//! here. They are in `tests/fixtures/from-rc36`.

use super::*;

/// A copy of one of them, in a folder of its own.
fn made_by_rc36(name: &str) -> (tempfile::TempDir, PathBuf) {
    fn copy(from: &Path, to: &Path) {
        fs::create_dir_all(to).unwrap();
        for entry in fs::read_dir(from).unwrap() {
            let from = entry.unwrap().path();
            let to = to.join(from.file_name().unwrap());
            if from.is_dir() {
                copy(&from, &to);
            } else {
                fs::copy(&from, &to).unwrap();
            }
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("The Lamp");
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/from-rc36");
    copy(&from.join(name), &root);
    (dir, root)
}

/// The scene is a list from another program, with `•` in front of each line,
/// and the writer kept it as a milestone. RC36 counted the dots as words.
#[test]
fn a_milestone_from_rc36_with_a_list_in_it_opens() {
    let (_dir, root) = made_by_rc36("a-list-and-a-milestone");
    let mut d = Desk::open(root, 120, 40);
    d.app.run_action(palette::Action::Milestones);
    d.draw();
    assert!(d.shows("First draft"), "{}", d.screen());
    d.key(KeyCode::Esc);
    d.app.run_action(palette::Action::ReviewNotes);
    d.draw();
    assert!(d.shows("Who is Wren?"), "{}", d.screen());
    d.key(KeyCode::Esc);
    // And its scene can have another name.
    let scene = |d: &Desk| d.app.project.nodes.iter().any(|n| n.title == "Errands");
    d.app.focus = Focus::Tree;
    let nodes = &d.app.project.nodes;
    d.app.sel = (d.app.visible.iter())
        .position(|&i| nodes[i].title == "The list")
        .unwrap();
    d.key(KeyCode::Char('r'));
    d.typed("Errands");
    d.key(KeyCode::Enter);
    assert!(scene(&d), "{}", d.app.msg);
}

/// Moves the open project, with the keys of the box that offers it.
fn moved(d: &mut Desk) {
    d.app.open_new_format();
    d.draw();
    assert!(d.shows("make the new project"), "{}", d.screen());
    d.key(KeyCode::Enter);
    let end = std::time::Instant::now() + Duration::from_secs(60);
    while d.app.moving.is_some() {
        assert!(std::time::Instant::now() < end, "{}", d.app.msg);
        d.app.tick_book_file(std::time::Instant::now());
        std::thread::sleep(Duration::from_millis(3));
    }
    d.draw();
    assert!(d.app.msg.contains("moved to"), "{}", d.app.msg);
}

/// RC36 writes no `project.toml` for an empty project: its title is the name
/// of its folder. The new folder is called `The Lamp (new)`, and the book
/// still The Lamp, here and on the title page of every export.
#[test]
fn a_project_from_rc36_keeps_its_title_when_it_moves() {
    if !shelf_home("from_rc36::a_project_from_rc36_keeps_its_title_when_it_moves") {
        return;
    }
    let (_dir, root) = made_by_rc36("a-list-and-a-milestone");
    let mut d = Desk::open(root, 120, 40);
    assert_eq!(d.app.project.meta.title, "The Lamp");
    moved(&mut d);
    assert_eq!(d.app.project.meta.title, "The Lamp");
}

/// Scenes without a number in front are in the order a person puts them in, as
/// in RC36. The plain copy of their chapter has that order too.
#[test]
fn the_plain_copy_of_a_chapter_has_the_order_of_the_outline() {
    if !shelf_home("from_rc36::the_plain_copy_of_a_chapter_has_the_order_of_the_outline") {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("The Lamp");
    let chapter = root.join("manuscript/01-Harbour");
    fs::create_dir_all(&chapter).unwrap();
    for (name, words) in [
        ("1", "Wren came."),
        ("2", "Wren sat."),
        ("10", "Wren left."),
    ] {
        fs::write(chapter.join(format!("Scene {name}.md")), words).unwrap();
    }
    let mut d = Desk::open(root, 120, 40);
    moved(&mut d);
    let inside = |all: &str| -> Vec<usize> {
        let words = ["Wren came.", "Wren sat.", "Wren left."];
        words.map(|w| all.find(w).unwrap()).to_vec()
    };
    let nodes = d.app.project.nodes.iter().filter(|n| n.path.is_file());
    let outline: String = nodes
        .map(|n| fs::read_to_string(&n.path).unwrap())
        .collect();
    assert!(inside(&outline).is_sorted(), "{outline}");
    let copy = d.app.project.root.join("typst/manuscript/01-Harbour.typ");
    let copy = fs::read_to_string(copy).unwrap();
    assert!(inside(&copy).is_sorted(), "{copy}");
}

/// The file with the other versions of scenes can be up to 64 MB, here as in
/// RC36. Nobody can make it smaller to be allowed to move.
#[test]
fn a_project_with_many_scene_variants_can_move() {
    let root = book("many-variants", true);
    let words = "The lamp went out over the harbour. ".repeat(7_000);
    fs::write(first_scene(&root), words).unwrap();
    let mut d = Desk::open(root, 120, 40);
    for title in ["Wren stays", "Wren leaves", "No Wren", "Rain", "No rain"] {
        d.app.run_action(palette::Action::Milestones);
        d.key(KeyCode::Char('2'));
        d.key(KeyCode::Char('n'));
        d.app.paste(title);
        d.key(KeyCode::Enter);
        let said = &d.app.milestones.notice;
        assert!(said.contains("Saved scene variant"), "{said}");
        d.key(KeyCode::Esc);
    }
    d.app.open_new_format();
    d.draw();
    assert!(d.shows("make the new project"), "{}", d.screen());
}

/// Its editing notes can still be read, and the other versions come along.
#[test]
fn many_scene_variants_stop_neither_the_notes_nor_the_move() {
    if !shelf_home("from_rc36::many_scene_variants_stop_neither_the_notes_nor_the_move") {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("The Lamp");
    let chapter = root.join("manuscript/01-Harbour");
    fs::create_dir_all(&chapter).unwrap();
    let words = "The lamp went out over the harbour. ".repeat(7_000);
    fs::write(chapter.join("01-Rain.md"), words).unwrap();
    let mut d = Desk::open(root, 120, 40);
    for title in ["Wren stays", "Wren leaves", "No Wren", "Snow", "No snow"] {
        d.app.run_action(palette::Action::Milestones);
        d.key(KeyCode::Char('2'));
        d.key(KeyCode::Char('n'));
        d.app.paste(title);
        d.key(KeyCode::Enter);
        let said = &d.app.milestones.notice;
        assert!(said.contains("Saved scene variant"), "{said}");
        d.key(KeyCode::Esc);
    }
    d.app.focus = Focus::Tree;
    let nodes = &d.app.project.nodes;
    d.app.sel = (d.app.visible.iter())
        .position(|&i| nodes[i].title == "Rain")
        .unwrap();
    d.key(KeyCode::Char('r'));
    d.typed("Storm");
    d.key(KeyCode::Enter);
    let named = (d.app.project.nodes.iter()).any(|n| n.title.contains("Storm"));
    assert!(named, "{}", d.app.msg);
    let notes = grimoire_core::review_notes::ReviewNotes::load(&d.app.project.root);
    assert!(notes.is_ok(), "{:#}", notes.err().unwrap());
    moved(&mut d);
    let now = grimoire_core::milestones::VariantStore::load(&d.app.project.root).unwrap();
    assert_eq!(now.value.variants.len(), 5);
}

/// A milestone holds the whole manuscript, so a few of a novel are more than a
/// megabyte. The file they are in isn't allowed to be.
#[test]
fn a_novel_can_have_a_third_milestone() {
    let root = book("third-milestone", true);
    let words = "The lamp went out over the harbour. ".repeat(12_000);
    fs::write(first_scene(&root), words).unwrap();
    let mut d = Desk::open(root, 120, 40);
    for title in ["First draft", "Second draft", "Third draft"] {
        d.app.run_action(palette::Action::Milestones);
        d.key(KeyCode::Char('n'));
        d.app.paste(title);
        d.key(KeyCode::Enter);
        let said = &d.app.milestones.notice;
        assert!(said.contains("Saved named milestone"), "{title}: {said}");
        d.key(KeyCode::Esc);
    }
}

/// "Keep the saved versions" puts the recovered words in the Trash, "not
/// away". Once they are "restored" from there, they are somewhere to be seen.
#[test]
fn recovered_words_restored_from_the_trash_can_be_seen() {
    fn seen(d: &Desk) -> bool {
        let project = &d.app.project;
        d.app
            .visible
            .iter()
            .any(|&i| !project.in_trash(i) && project.nodes[i].body.contains("Wren lit the lamp."))
    }

    let root = book("recovered-and-back", true);
    let scene = first_scene(&root);
    let kept = recovery::dir(&root).join(scene.strip_prefix(&root).unwrap());
    fs::create_dir_all(kept.parent().unwrap()).unwrap();
    fs::write(&kept, "Wren lit the lamp.\n").unwrap();
    let mut d = Desk::open(root, 120, 40);
    assert!(matches!(d.app.overlay, Overlay::Recover { .. }));
    d.keys(&[KeyCode::Down, KeyCode::Enter]);
    assert!(d.app.msg.contains("are in the trash"), "{}", d.app.msg);
    for n in &mut d.app.project.nodes {
        n.expanded = true;
    }
    d.app.refresh_visible();
    let nodes = &d.app.project.nodes;
    let lamp = |i: &usize| nodes[*i].body.contains("Wren lit the lamp.");
    d.app.sel = d.app.visible.iter().position(lamp).unwrap();
    d.app.focus = Focus::Tree;
    assert!(!seen(&d), "the words are still in the Trash");
    d.key(KeyCode::Char('u'));
    assert!(d.app.msg.contains("restored"), "{}", d.app.msg);
    let asked = matches!(&d.app.overlay, Overlay::Recover { items, .. }
        if items.iter().any(|item| item.scene == scene && item.text.contains("Wren lit the lamp.")));
    assert!(seen(&d) || asked, "{}", d.screen());
}

/// A scene came from Drive in two versions, and the writer deleted the one
/// without "from Drive" in its name. The box still offers to keep both.
#[test]
fn a_copy_whose_scene_was_deleted_can_be_kept() {
    let root = book("copy-alone", true);
    let scene = first_scene(&root);
    let copy = scene.with_file_name("01-Scene-One (from Drive, 2026-12-24 1010).md");
    fs::write(&copy, "Wren lit the lamp.\n").unwrap();
    project::trash(&root, &scene).unwrap();
    let mut d = Desk::open(root, 120, 40);
    d.app.run_action(palette::Action::Conflicts);
    d.key(KeyCode::Enter);
    assert!(d.shows("3  Keep both"), "{}", d.screen());
    d.key(KeyCode::Char('3'));
    assert!(!d.app.msg.contains("couldn't"), "{}", d.app.msg);
    assert!(d.app.conflicts().is_empty());
}
