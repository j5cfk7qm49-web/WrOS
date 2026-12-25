//! Words on the desk reach the disk, whatever else goes wrong around them,
//! and the desk never says they did when they didn't.

use super::*;
use grimoire_core::{history, search};

/// Words a desk couldn't save before it went, as a crash leaves them.
fn left_behind(root: &Path, scene: &Path, body: &str) {
    recovery::keep(root, scene, body).unwrap();
}

/// Something in the way of a folder in `.grimoire`: nothing can be put there.
/// One run with `sudo` does the same to a real book.
fn block(root: &Path, name: &str) -> PathBuf {
    let dir = root.join(".grimoire").join(name);
    if dir.is_dir() {
        fs::remove_dir_all(&dir).unwrap();
    }
    fs::write(&dir, "in the way").unwrap();
    dir
}

#[test]
fn words_are_saved_when_earlier_versions_cant_be_kept() {
    let root = book("no-history", true);
    let scene = first_scene(&root);
    let old = fs::read_to_string(&scene).unwrap();
    let mut d = Desk::open(root.clone(), 120, 35);
    let history = block(&root, "history");
    block(&root, "recovery");
    d.key(KeyCode::Tab);
    d.typed("new words ");
    assert!(d.app.commit_saves(), "{}", d.app.msg);
    let on_disk = |scene: &Path| fs::read_to_string(scene).unwrap();
    assert!(on_disk(&scene).contains("new words"));
    assert!(d.app.msg.contains("earlier versions"), "{}", d.app.msg);

    // Said once, not at every pause in the typing. A save asked for says it
    // again.
    d.app.msg.clear();
    d.typed("and more ");
    assert!(d.app.commit_saves());
    assert!(on_disk(&scene).contains("and more"));
    assert_eq!(d.app.msg, "");
    d.typed("and yet more ");
    d.ctrl('s');
    assert!(d.app.msg.contains("earlier versions"), "{}", d.app.msg);

    // Once there's room again, the scene as it was before the first of these
    // words is still kept.
    fs::remove_file(history).unwrap();
    d.typed("at last ");
    d.ctrl('s');
    assert_eq!(d.app.msg, "saved");
    let kept = history::versions(&root, &scene);
    assert!(kept.iter().any(|v| v.text == old), "{}", kept.len());
}

/// Fixing a name goes through the project like a replace does: it stops before
/// the first change when no version from before can be kept, and it says so
/// when a scene couldn't be saved.
#[test]
fn a_name_is_fixed_everywhere_or_the_desk_says_where_not() {
    let root = book("fix-name", true);
    let scene = first_scene(&root);
    fs::write(&scene, "Catelyn met Catelin.\n").unwrap();
    let mut d = Desk::open(root.clone(), 120, 35);
    let history = block(&root, "history");
    d.app.fix_name("Catelin", "Catelyn");
    assert!(d.app.msg.contains("replace cancelled"), "{}", d.app.msg);
    assert_eq!(
        fs::read_to_string(&scene).unwrap(),
        "Catelyn met Catelin.\n"
    );
    fs::remove_file(history).unwrap();

    let gone = scene.with_extension("away");
    fs::rename(&scene, &gone).unwrap();
    d.app.fix_name("Catelin", "Catelyn");
    assert!(d.app.msg.contains("0 saved"), "{}", d.app.msg);
    fs::rename(&gone, &scene).unwrap();
    d.app.commit_saves();
    assert_eq!(
        fs::read_to_string(&scene).unwrap(),
        "Catelyn met Catelyn.\n"
    );
}

#[test]
fn replacing_one_match_says_so_when_it_isnt_saved() {
    let root = book("replace-one", true);
    let scene = first_scene(&root);
    fs::write(&scene, "oldname and oldname\n").unwrap();
    let mut d = Desk::open(root.clone(), 120, 35);
    let p = &d.app.project;
    let hits = search::book(p, &p.parents(), "oldname", Default::default());
    fs::remove_file(&scene).unwrap();
    d.app.replace_hit(&hits[0], "oldname", "newname");
    assert!(d.app.msg.contains("0 saved"), "{}", d.app.msg);
}

/// A scene that can't be changed takes no words back. They aren't "restored",
/// and they aren't thrown away either.
#[test]
fn recovered_words_wait_for_a_scene_that_cant_take_them() {
    let root = book("recover-locked", true);
    let scene = first_scene(&root);
    left_behind(&root, &scene, "Words that must not go.\n");
    // Saved by an old program in an old encoding: Grimoire shows it, read-only.
    fs::write(&scene, b"caf\xe9\n").unwrap();
    let mut d = Desk::open(root.clone(), 120, 35);
    assert!(matches!(d.app.overlay, Overlay::Recover { .. }));
    d.key(KeyCode::Enter);
    assert!(d.app.msg.contains("nothing was restored"), "{}", d.app.msg);
    assert!(d.app.msg.contains("left in recovery"), "{}", d.app.msg);
    assert_eq!(fs::read(&scene).unwrap(), b"caf\xe9\n", "untouched");
    let p = Project::load(&root).unwrap();
    assert_eq!(recovery::pending(&p).len(), 1);
}

/// Every file of a book with its words, but for the app's own folder.
fn everything(root: &Path) -> Vec<(PathBuf, String)> {
    let mut out = Vec::new();
    let mut dirs = vec![root.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        for e in fs::read_dir(&dir).unwrap().flatten() {
            if e.file_name() == ".grimoire" {
            } else if e.path().is_dir() {
                dirs.push(e.path());
            } else {
                let words = fs::read(e.path()).unwrap();
                out.push((e.path(), String::from_utf8_lossy(&words).into_owned()));
            }
        }
    }
    out.sort();
    out
}

/// The same files with the same words, or what's different.
fn same_files(root: &Path, want: &[(PathBuf, String)], when: &str) {
    let now = everything(root);
    let only = |a: &[(PathBuf, String)], b: &[(PathBuf, String)]| {
        let odd = a.iter().filter(|f| !b.contains(f)).cloned();
        odd.collect::<Vec<_>>()
    };
    let (more, less) = (only(&now, want), only(want, &now));
    assert!(
        more.is_empty() && less.is_empty(),
        "{when}\n now: {more:#?}\nwant: {less:#?}"
    );
}

/// A file whose name says something else than its title, as a book from
/// another app or an older Grimoire has them.
#[test]
fn a_rename_taken_back_leaves_every_file_as_it_was() {
    for (file, front) in [
        ("01-Scene-One.md", "---\ntitle: Gravel\n---\n\n"),
        ("1-low tide.md", ""),
        (
            "Loose.md",
            "---\r\n# mine\r\ntitle: 'It''s low' # for now\r\npov: Wren\r\n---\r\n",
        ),
        ("07 Low.md", "\u{feff}---\ntitle: |-\n  Low\n  tide\n---\nx"),
    ] {
        let root = book("rename-back", true);
        let first = first_scene(&root);
        let dir = first.parent().unwrap().to_path_buf();
        fs::remove_file(&first).unwrap();
        let scene = dir.join(file);
        fs::write(&scene, format!("{front}The lot was empty.\n")).unwrap();
        fs::create_dir_all(root.join("characters")).unwrap();
        let link = format!("[[{}]]", file.trim_end_matches(".md"));
        fs::write(root.join("characters/Wren.md"), format!("In {link}.\n")).unwrap();
        let before = everything(&root);

        let mut d = Desk::open(root.clone(), 120, 35);
        d.app.focus = Focus::Tree;
        for path in [scene.clone(), dir.clone()] {
            let i = d.app.project.nodes.iter().position(|n| n.path == path);
            d.app.sel = d.app.visible.iter().position(|&v| Some(v) == i).unwrap();
            d.key(KeyCode::Char('r'));
            d.typed(" of Glass");
            d.key(KeyCode::Enter);
            assert!(d.app.msg.contains("renamed to"), "{file}: {}", d.app.msg);
        }
        let after = everything(&root);
        assert_ne!(after, before);
        for _ in 0..2 {
            d.ctrl('z');
            d.ctrl('z');
            same_files(&root, &before, &format!("undo, {file}: {}", d.app.msg));
            d.ctrl('y');
            d.ctrl('y');
            same_files(&root, &after, &format!("redo, {file}: {}", d.app.msg));
        }
    }
}

/// A sync service or another desk can put something in the Trash while the
/// question about emptying it is open. The question didn't name it, so it
/// stays.
#[test]
fn emptying_the_trash_leaves_what_came_in_after_the_question() {
    let root = book("empty-late", true);
    let named = project::trash(&root, &first_scene(&root)).unwrap();
    let mut d = Desk::open(root.clone(), 120, 35);
    d.app.start_empty_trash();
    let late = project::trash_dir(&root).join("1727380000-03-Late.md");
    fs::write(&late, "from the other computer").unwrap();
    d.key(KeyCode::Char('y'));
    assert!(!named.exists(), "what the question named is gone");
    assert_eq!(
        fs::read_to_string(&late).ok().as_deref(),
        Some("from the other computer"),
        "{}",
        d.app.msg
    );
    let said = "deleted the items named in the prompt · other items remain in the Trash";
    assert_eq!(d.app.msg, said);
    // Asked again, the question is about that one too.
    d.app.start_empty_trash();
    d.key(KeyCode::Char('y'));
    assert!(!late.exists());
    assert_eq!(d.app.msg, "the Trash is empty");
}

/// Nothing can be deleted from a drive that isn't there, and the desk doesn't
/// say that it was.
#[test]
fn emptying_the_trash_of_a_book_thats_away_deletes_nothing() {
    let root = book("empty-away", true);
    let named = project::trash(&root, &first_scene(&root)).unwrap();
    let mut d = Desk::open(root.clone(), 120, 35);
    d.app.start_empty_trash();
    let away = root.with_file_name("away");
    let _ = fs::remove_dir_all(&away);
    fs::rename(&root, &away).unwrap();
    d.key(KeyCode::Char('y'));
    assert!(d.app.msg.starts_with("couldn't delete it"), "{}", d.app.msg);
    fs::rename(&away, &root).unwrap();
    assert!(named.exists());
}

fn confirm_book_replace(d: &mut Desk) {
    d.app.open_find_book("oldname".into());
    if let Overlay::FindBook { confirm, with, .. } = &mut d.app.overlay {
        *confirm = true;
        *with = Some("newname".into());
    }
    d.key(KeyCode::Char('y'));
}

#[test]
fn review_bulk_replace_requires_every_before_copy() {
    let root = book("history-replace", true);
    let scene = first_scene(&root);
    fs::write(&scene, "oldname").unwrap();
    let other = scene.with_file_name("02-Other.md");
    fs::write(&other, "oldname").unwrap();
    let mut d = Desk::open(root.clone(), 120, 35);
    let h = grimoire_core::history::dir_for(&root, &other);
    fs::create_dir_all(h.parent().unwrap()).unwrap();
    fs::write(h, "blocked").unwrap();
    confirm_book_replace(&mut d);
    assert_eq!(d.app.project.dirty_count(), 0);
    assert_eq!(d.app.editor.text(), "oldname");
    assert!(d.app.msg.contains("history"));
}

#[test]
fn review_conflict_requires_the_displayed_revision() {
    let (root, scene, _) = conflicted("displayed");
    let mut d = Desk::open(root, 120, 35);
    d.app.open_conflicts();
    d.key(KeyCode::Enter);
    fs::write(&scene, "A third unseen revision.").unwrap();
    d.app.sync_tick();
    d.key(KeyCode::Enter);
    assert_eq!(
        fs::read_to_string(scene).unwrap(),
        "A third unseen revision."
    );
    assert!(matches!(d.app.overlay, Overlay::Settle { .. }));
}

#[test]
fn review_partial_settlement_can_be_undone() {
    let (root, scene, copy) = conflicted("partial-settle");
    let old = fs::read_to_string(&scene).unwrap();
    let mut d = Desk::open(root.clone(), 120, 35);
    d.app.open_conflicts();
    d.key(KeyCode::Enter);
    let bin = project::trash_dir(&root);
    if bin.is_dir() {
        fs::remove_dir_all(&bin).unwrap();
    }
    fs::write(bin, "blocked").unwrap();
    d.key(KeyCode::Enter);
    assert!(copy.exists());
    assert!(!d.app.msg.contains("left both as they were"));
    d.ctrl('z');
    assert_eq!(fs::read_to_string(scene).unwrap(), old);
}

#[cfg(unix)]
#[test]
fn review_partial_trash_preserves_survivor_origin() {
    use std::os::unix::fs::PermissionsExt;
    let root = book("partial-trash", true);
    let original = first_scene(&root).parent().unwrap().to_owned();
    let item = project::trash(&root, &original).unwrap();
    let mut d = Desk::open(root.clone(), 120, 35);
    fs::set_permissions(&item, fs::Permissions::from_mode(0o555)).unwrap();
    d.app.start_empty_trash();
    d.key(KeyCode::Char('y'));
    fs::set_permissions(&item, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(project::trashed_from(&root, &item), Some(original));
    assert!(d.app.msg.contains("couldn't"), "{}", d.app.msg);
}

#[test]
fn review_replace_counts_pending_scenes() {
    let root = book("pending-replace", true);
    let scene = first_scene(&root);
    fs::write(&scene, "oldname").unwrap();
    let mut d = Desk::open(root, 120, 35);
    fs::remove_file(&scene).unwrap();
    confirm_book_replace(&mut d);
    assert!(d.app.msg.contains("0 saved, 1 not saved"), "{}", d.app.msg);
}

#[test]
fn review_restoring_metadata_is_one_undo_step() {
    let root = book("restore-metadata", true);
    let scene = first_scene(&root);
    let old = fs::read_to_string(&scene).unwrap();
    let mut d = Desk::open(root.clone(), 120, 35);
    grimoire_core::history::snapshot(
        &root,
        &scene,
        "---\ntitle: Earlier\ncompile: false\n---\n\nEarlier draft.\n",
        None,
    )
    .unwrap();
    d.app.open_history();
    d.key(KeyCode::Enter);
    let n = &d.app.project.nodes[d.app.open.unwrap()];
    assert!(!n.compile);
    assert_eq!(n.title, "Earlier");
    d.ctrl('z');
    assert_eq!(fs::read_to_string(&scene).unwrap(), old);
    assert!(d.app.project.nodes[d.app.open.unwrap()].compile);
}

#[test]
fn review_later_history_failure_never_holds_back_the_new_draft() {
    let root = book("late-history", true);
    let scene = first_scene(&root);
    let mut d = Desk::open(root.clone(), 120, 35);
    d.key(KeyCode::Tab);
    d.typed("first");
    assert!(d.app.commit_saves());
    let h = root.join(".grimoire/history");
    fs::rename(&h, root.join(".grimoire/earlier-history")).unwrap();
    fs::write(&h, "unavailable").unwrap();
    d.typed(" second");
    assert!(d.app.commit_saves());
    assert!(fs::read_to_string(scene).unwrap().contains("second"));
    assert!(d.app.msg.contains("earlier versions"), "{}", d.app.msg);
}

#[test]
fn review_note_rename_keeps_a_distinctive_short_name() {
    let root = book("review-short-note", true);
    let note = root.join("characters/01-Courier.md");
    fs::write(&note, "---\ntitle: Mara Vess\n---\nA courier.").unwrap();
    let scene = first_scene(&root);
    fs::write(&scene, "[[Vess]] waited.").unwrap();
    let mut d = Desk::open(root, 120, 35);
    let i = d
        .app
        .project
        .nodes
        .iter()
        .position(|n| n.path == note)
        .unwrap();
    d.app.reveal(i);
    d.key(KeyCode::Char('r'));
    d.typed("Finch");
    d.key(KeyCode::Enter);
    assert_eq!(
        fs::read_to_string(scene).unwrap(),
        "[[characters/01-Finch|Vess]] waited."
    );
}

/// The end of a paragraph is where a writer presses it, and the word is in
/// that paragraph, behind the caret.
#[test]
fn f8_finds_a_misspelling_behind_the_caret() {
    let mut d = spelling_desk("f8-behind", "It was darkk outside.\nThe wnd was cold.");
    d.app.focus = Focus::Editor;
    d.app.editor.cy = d.app.editor.lines.len() - 1;
    d.app.editor.cx = d.app.editor.lines[d.app.editor.cy].chars().count();
    // Around the end of the scene, and again for as long as somebody asks.
    let mut found = Vec::new();
    for _ in 0..4 {
        d.key(KeyCode::F(8));
        let Overlay::Spelling { word, .. } = &d.app.overlay else {
            panic!("nothing offered, and it said {:?}", d.app.msg);
        };
        found.push(word.clone());
    }
    assert_eq!(found, ["darkk", "wnd", "darkk", "wnd"]);
    // The only one, in the paragraph the caret is in.
    let mut d = spelling_desk("f8-only", "It was darkk outside.");
    d.app.focus = Focus::Editor;
    d.app.editor.cx = "It was darkk outside.".chars().count();
    d.key(KeyCode::F(8));
    assert!(
        matches!(&d.app.overlay, Overlay::Spelling { word, .. } if word == "darkk"),
        "it said {:?}",
        d.app.msg
    );
}
