//! Words on the desk reach the disk, whatever else goes wrong around them,
//! and the desk never says they did when they didn't.

use super::*;
use grimoire_core::{history, search};

#[test]
fn r7_quit_cannot_discard_project_options_after_the_folder_goes_away() {
    if !shelf_home("keeping::r7_quit_cannot_discard_project_options_after_the_folder_goes_away") {
        return;
    }
    let root = book("away-options", true);
    let away = root.with_extension("away");
    let mut d = Desk::open(root.clone(), 120, 35);
    d.app.run_action(palette::Action::ManuscriptLook);
    d.key(KeyCode::Right);
    fs::rename(&root, &away).unwrap();
    d.key(KeyCode::Esc);
    assert!(matches!(d.app.overlay, Overlay::Look { .. }));
    let closed = d.app.try_quit();
    let mut armed = false;
    let first_quit = crate::quit_or_arm(&mut d.app, &mut armed);
    let second_quit = crate::quit_or_arm(&mut d.app, &mut armed);
    fs::rename(&away, &root).unwrap();
    assert!(
        !closed,
        "a failed options save must be resolved before leaving"
    );
    assert!(!first_quit && !second_quit && !armed);
    d.key(KeyCode::Esc);
    assert!(d.app.try_quit(), "{}", d.app.msg);
}

#[test]
fn r7_reloading_an_unreadable_replacement_keeps_unsaved_words() {
    if !shelf_home("keeping::r7_reloading_an_unreadable_replacement_keeps_unsaved_words") {
        return;
    }
    let root = book("unreadable-reload", true);
    let scene = first_scene(&root);
    let mut d = Desk::open(root.clone(), 120, 35);
    d.key(KeyCode::Tab);
    d.typed("Words about a lantern.");
    let expected = d.app.editor.text();
    assert!(expected.contains("Words about a lantern."));
    let replacement = root.join("replacement");
    fs::write(&replacement, [0xff, 0xfe]).unwrap();
    fs::rename(replacement, &scene).unwrap();
    d.app.reload_tree().unwrap();
    let pending = recovery::pending(&d.app.project);
    assert!(
        pending
            .iter()
            .any(|p| p.scene == scene && p.text.contains(&expected)),
        "{expected}"
    );
    assert_eq!(fs::read(scene).unwrap(), [0xff, 0xfe]);
    assert!(d.app.try_quit(), "{}", d.app.msg);
}

/// Words a desk couldn't save before it went, as a crash leaves them.
fn left_behind(root: &Path, scene: &Path, body: &str) {
    recovery::keep(root, scene, body).unwrap();
}

/// Nothing can be kept for this project, neither in it nor on this computer.
fn no_recovery(root: &Path) {
    fs::write(root.join(".grimoire/recovery"), "blocked").unwrap();
    let here = recovery::away::folder(root);
    fs::create_dir_all(here.parent().unwrap()).unwrap();
    let _ = fs::remove_dir_all(&here);
    fs::write(here, "blocked").unwrap();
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

/// The words typed here are a copy beside the scene, on disk as well.
fn beside(d: &Desk) {
    let project = Project::load(&d.root).unwrap();
    let kept = |n: &&grimoire_core::project::Node| n.body.contains("Words about a lantern.");
    let files: Vec<_> = project.nodes.iter().filter(kept).collect();
    let all: Vec<_> = project.nodes.iter().map(|n| (&n.path, &n.body)).collect();
    assert_eq!(files.len(), 1, "{all:#?}");
    assert_ne!(files[0].path, first_scene(&d.root));
}

/// Another program saved the scene a moment ago. Its version is the scene now,
/// and the words typed here are beside it.
#[test]
fn ctrl_s_doesnt_say_saved_when_the_words_went_beside_the_scene() {
    let root = book("saved-beside", true);
    let scene = first_scene(&root);
    let mut d = Desk::open(root.clone(), 120, 35);
    d.key(KeyCode::Tab);
    d.typed("Words about a lantern.");
    fs::write(&scene, "Written on the other laptop.\n").unwrap();
    d.app.save();
    let words = d.app.editor.text();
    assert!(words.contains("Written on the other laptop."), "{words}");
    let said = d.app.msg.clone();
    assert!(said.contains("changed elsewhere"), "it says {said:?}");
    beside(&d);
}

/// The same when the scene is opened again before its words were saved.
#[test]
fn opening_a_scene_says_that_its_words_went_beside_it() {
    let root = book("opened-beside", true);
    let mut d = Desk::open(root.clone(), 120, 35);
    let open = |d: &mut Desk, nth: usize| {
        let app = &mut d.app;
        let scene = |&row: &usize| {
            let node = &app.project.nodes[app.visible[row]];
            node.kind == grimoire_core::project::Kind::Scene
        };
        app.sel = (0..app.visible.len()).filter(scene).nth(nth).unwrap();
        app.focus = Focus::Tree;
        d.key(KeyCode::Enter);
        d.app.open.unwrap()
    };
    let first = open(&mut d, 0);
    d.app.focus = Focus::Editor;
    d.typed("Words about a lantern.");
    assert_ne!(open(&mut d, 1), first);
    let scene = d.app.project.nodes[first].path.clone();
    fs::write(&scene, "Written on the other laptop.\n").unwrap();
    assert_eq!(open(&mut d, 0), first);
    let words = d.app.editor.text();
    assert!(words.contains("Written on the other laptop."), "{words}");
    let said = d.app.msg.clone();
    assert!(said.contains("changed elsewhere"), "it says {said:?}");
    beside(&d);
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

/// Look at the disk now, as the desk does every couple of seconds. Twice, for
/// a file that's missing gets a second look.
fn looks(d: &mut Desk) {
    for _ in 0..3 {
        d.app.look_at_the_disk();
    }
}

#[test]
fn r4_app_rename_waits_for_its_own_project() {
    if !shelf_home("keeping::r4_app_rename_waits_for_its_own_project") {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("Draft");
    let path = root.join("manuscript/01-Tide.md");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(root.join("novel.toml"), "title = 'Draft'").unwrap();
    fs::write(&path, "The tide turned.\n").unwrap();
    let old = dir.path().join("Unplugged");
    let mut d = Desk::open(root.clone(), 120, 35);
    d.app.focus = Focus::Tree;
    d.app.sel = d
        .app
        .visible
        .iter()
        .position(|&i| d.app.project.nodes[i].path == path)
        .unwrap();
    d.app.start_rename();
    assert!(matches!(d.app.overlay, app::Overlay::Rename { .. }));
    d.typed("Towpath");
    fs::rename(&root, &old).unwrap();
    looks(&mut d);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(root.join("novel.toml"), "title = 'A different draft'").unwrap();
    fs::write(&path, "The other project's words.\n").unwrap();
    d.key(KeyCode::Enter);
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "The other project's words.\n"
    );
    assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
    assert!(d.app.msg.contains("folder isn't there"), "{}", d.app.msg);
}

/// A USB stick pulled out, a network drive that drops, a folder moved in the
/// file manager: the project isn't there, but none of it was deleted.
#[test]
fn a_project_that_goes_away_waits_on_the_desk_until_its_back() {
    // An empty folder can be left where a drive was.
    for empty in [false, true] {
        let root = book(if empty { "away-empty" } else { "away" }, true);
        let scene = first_scene(&root);
        let gone = root.with_extension("gone");
        let _ = fs::remove_dir_all(&gone);
        let mut d = Desk::open(root.clone(), 120, 35);
        let scenes = d.app.project.nodes.len();
        d.key(KeyCode::Tab);
        d.typed("the last words ");
        fs::rename(&root, &gone).unwrap();
        if empty {
            fs::create_dir(&root).unwrap();
        }
        looks(&mut d);
        assert!(d.app.msg.contains("folder isn't there"), "{}", d.app.msg);
        assert!(d.app.msg.contains("kept on this computer"), "{}", d.app.msg);
        d.typed("and a few more ");
        d.ctrl('s');
        looks(&mut d);
        assert!(matches!(d.app.save_state, app::SaveState::Waiting(_)));
        assert_eq!(d.app.project.nodes.len(), scenes, "nothing was deleted");
        let words = "the last words and a few more";
        assert!(d.app.editor.text().contains(words));
        assert!(d.app.words_are_safe(), "the laptop can lock and shut down");

        // Nothing is made where the project was: it would hide under the drive.
        d.app.tick_today_at("2031-01-01".into());
        d.app.save_resume(true);
        d.app.note_day(true);
        d.app.deck.dirty = true;
        d.app.save_deck();
        d.app.tick_productivity();
        d.app.tick_deck();
        d.app.pins.flush();
        let left = fs::read_dir(&root).map(|r| r.count());
        assert_eq!(left.ok(), empty.then_some(0));

        if empty {
            fs::remove_dir(&root).unwrap();
        }
        // Another stick in its place is not this project.
        fs::create_dir_all(root.join("manuscript")).unwrap();
        fs::write(root.join("manuscript/01-Theirs.md"), "Theirs.\n").unwrap();
        looks(&mut d);
        assert!(matches!(d.app.save_state, app::SaveState::Waiting(_)));
        assert_eq!(fs::read_dir(root.join("manuscript")).unwrap().count(), 1);
        fs::remove_dir_all(&root).unwrap();

        fs::rename(&gone, &root).unwrap();
        looks(&mut d);
        assert!(d.app.msg.contains("is back"), "{}", d.app.msg);
        let saved = fs::read_to_string(&scene).unwrap();
        assert!(saved.contains(words), "{saved}");
        // And the copy on this computer is no longer needed.
        assert!(!recovery::away::folder(&root).exists());
        let p = Project::load(&root).unwrap();
        assert!(recovery::pending(&p).is_empty());
    }
}

#[test]
fn words_kept_while_a_project_was_away_are_offered_when_it_opens_again() {
    // The same place, and another: a stick can get a new letter or name.
    for elsewhere in [false, true] {
        let root = book(if elsewhere { "away-new" } else { "away-shut" }, true);
        let scene = first_scene(&root);
        let page = "She drove all night, and the road drove with her. ".repeat(20);
        fs::write(&scene, &page).unwrap();
        let gone = root.with_extension("gone");
        let _ = fs::remove_dir_all(&gone);
        let mut d = Desk::open(root.clone(), 120, 35);
        d.key(KeyCode::Tab);
        d.typed("typed on the train ");
        fs::rename(&root, &gone).unwrap();
        looks(&mut d);
        assert!(d.app.try_quit(), "{}", d.app.msg);
        let said = d.app.parting_words().unwrap();
        let kept = recovery::away::folder(&root);
        assert!(said.contains(&kept.display().to_string()), "{said}");
        assert!(kept.is_dir());
        d.root = PathBuf::new();
        drop(d);
        assert!(!root.exists());

        let back = if elsewhere { gone } else { root.clone() };
        if !elsewhere {
            fs::rename(root.with_extension("gone"), &root).unwrap();
        }
        let scene = back.join(scene.strip_prefix(&root).unwrap());
        let on_disk = || fs::read_to_string(&scene).unwrap();
        assert!(!on_disk().contains("on the train"), "not saved yet");
        let mut d = Desk::open(back.clone(), 120, 35);
        assert!(d.shows("RECOVERED WORDS"), "{}", d.rows().join("\n"));
        d.key(KeyCode::Enter);
        assert!(on_disk().contains("typed on the train"));
        assert_eq!(d.app.parting_words(), None);
        assert!(
            !recovery::away::folder(&root).exists(),
            "nothing left behind"
        );
        let p = Project::load(&back).unwrap();
        assert!(recovery::pending(&p).is_empty());
    }
}

/// "Decide later" means later: writing on in that scene first must not take
/// the words that are waiting.
#[test]
fn words_left_for_later_are_offered_again_after_a_day_of_writing() {
    let root = book("later-still", true);
    let scene = first_scene(&root);
    left_behind(&root, &scene, "The words from before the crash.\n");
    let mut d = Desk::open(root.clone(), 120, 35);
    d.key(KeyCode::Esc);
    d.key(KeyCode::Tab);
    d.typed("Another day. ");
    d.ctrl('s');
    assert!(fs::read_to_string(&scene).unwrap().contains("Another day."));
    let waiting = || recovery::pending(&Project::load(&root).unwrap());
    assert_eq!(waiting().len(), 1, "a save took them");
    // Nor may a save that fails put its own copy over them.
    let mut p = Project::load(&root).unwrap();
    let i = p.nodes.iter().position(|n| n.path == scene).unwrap();
    p.nodes[i].body = "Words of the new day.\n".into();
    recovery::keep(&root, &scene, &p.nodes[i].file_text()).unwrap();
    assert_eq!(waiting().len(), 2);

    // The newest goes back into the scene, the older copy into its history.
    let mut d = Desk::open(root.clone(), 120, 35);
    assert!(matches!(d.app.overlay, Overlay::Recover { .. }));
    d.key(KeyCode::Enter);
    assert!(d.app.msg.contains("restored 1 scene"), "{}", d.app.msg);
    let now = fs::read_to_string(&scene).unwrap();
    assert!(now.contains("Words of the new day."), "{now}");
    let kept = fs::read_dir(history::dir_for(&root, &scene)).unwrap();
    let kept: Vec<String> = kept
        .filter_map(|e| fs::read_to_string(e.unwrap().path()).ok())
        .collect();
    assert!(
        kept.iter()
            .any(|t| t.contains("The words from before the crash.")),
        "{kept:?}"
    );
    assert!(waiting().is_empty());
}

/// Another program cuts a scene to nothing: a full disk, a crash, a service
/// that has the file only online. The words are on the desk and nowhere else.
/// They stay there, and if the file never fills again, the next start offers
/// them back.
#[test]
fn words_of_a_scene_that_was_emptied_come_back() {
    for back in [false, true] {
        let root = book(if back { "emptied-back" } else { "emptied" }, true);
        let scene = first_scene(&root);
        let was = "---\ntitle: \"Scene One\"\n---\n\nThe lamp went out.\n";
        fs::write(&scene, was).unwrap();
        let mut d = Desk::open(root.clone(), 120, 35);
        fs::write(&scene, "").unwrap();
        looks(&mut d);
        // A new file from elsewhere: the whole book is read again.
        fs::write(scene.with_file_name("09-New.md"), "New.\n").unwrap();
        looks(&mut d);
        let nodes = &d.app.project.nodes;
        assert!(nodes.iter().any(|n| n.path.ends_with("09-New.md")));
        let n = nodes.iter().find(|n| n.path == scene).unwrap();
        assert_eq!(n.file_text(), was, "still on the desk");
        assert_eq!(fs::read_to_string(&scene).unwrap(), "", "not written over");
        if back {
            fs::write(&scene, was).unwrap();
            looks(&mut d);
        }
        // No goodbye.
        d.root = PathBuf::new();
        drop(d);

        let mut d = Desk::open(root.clone(), 120, 35);
        assert_eq!(matches!(d.app.overlay, Overlay::Recover { .. }), !back);
        if !back {
            d.key(KeyCode::Enter);
            assert!(d.app.msg.contains("restored 1 scene"), "{}", d.app.msg);
        }
        assert_eq!(fs::read_to_string(&scene).unwrap(), was);
        let p = Project::load(&root).unwrap();
        assert!(recovery::pending(&p).is_empty());
    }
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

/// Obsidian renames the open scene, and the next thing done here reads the
/// book again before the regular look at the disk does.
#[test]
fn an_open_scene_that_moved_away_is_followed_or_closed_whoever_looks_first() {
    for gone in [false, true] {
        let root = book("moved-away", true);
        let scene = first_scene(&root);
        let mut d = Desk::open(root.clone(), 120, 35);
        d.key(KeyCode::Tab);
        d.typed("mine ");
        assert!(d.app.commit_saves(), "{}", d.app.msg);
        let words = fs::read_to_string(&scene).unwrap();
        let elsewhere = scene.with_file_name("01-Somewhere Else.md");
        if gone {
            fs::remove_file(&scene).unwrap();
        } else {
            fs::rename(&scene, &elsewhere).unwrap();
        }
        // A new chapter: the project is read again, and no scene opens.
        d.app.focus = Focus::Tree;
        d.key(KeyCode::Char('c'));
        d.typed("Another");
        d.key(KeyCode::Enter);
        assert!(d.app.msg.contains("Another"), "{}", d.app.msg);
        d.app.focus = Focus::Editor;
        d.typed("later ");
        d.app.commit_saves();
        if gone {
            assert!(!d.app.editor.text().contains("later"), "typed into nothing");
            assert_eq!(d.app.editor.text(), "");
            assert!(d.app.msg.contains("no scene is open"), "{}", d.app.msg);
        } else {
            let now = fs::read_to_string(&elsewhere).unwrap();
            assert!(now.contains("later "), "{}", d.app.msg);
            assert_eq!(now.replace("later ", ""), words);
        }
    }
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

/// "couldn't rename it: renaming /home/..." doesn't tell a writer why.
#[cfg(unix)]
#[test]
fn a_chapter_that_cant_change_says_why() {
    use std::os::unix::fs::PermissionsExt;
    let root = book("says-why", true);
    let scene = first_scene(&root);
    let chapter = scene.parent().unwrap().to_path_buf();
    let above = chapter.parent().unwrap().to_path_buf();
    let mut d = Desk::open(root.clone(), 120, 35);
    d.app.focus = Focus::Tree;
    let i = d.app.project.nodes.iter().position(|n| n.path == chapter);
    d.app.sel = d.app.visible.iter().position(|&v| Some(v) == i).unwrap();
    let set = |mode| fs::set_permissions(&above, fs::Permissions::from_mode(mode)).unwrap();
    set(0o555);
    if fs::write(above.join("probe"), "").is_ok() {
        // Running as root: nothing is read-only.
        set(0o755);
        return;
    }
    let mut said = Vec::new();
    d.key(KeyCode::Char('r'));
    d.typed(" of Glass");
    d.key(KeyCode::Enter);
    said.push(d.app.msg.clone());
    d.app.start_delete();
    d.key(KeyCode::Char('y'));
    said.push(d.app.msg.clone());
    set(0o755);
    for msg in said {
        assert!(msg.ends_with(": Permission denied"), "{msg}");
    }
    assert!(scene.is_file());
}

/// "Letter 2" is not a copy of "Letter" when it says something else: a delete
/// of the one leaves the other where it is, and the box says so before.
#[test]
fn a_second_letter_stays_when_the_first_is_deleted() {
    let root = book("second-letter", false);
    let dir = first_scene(&root).parent().unwrap().to_path_buf();
    fs::write(dir.join("Letter.md"), "The harbor froze last night.\n").unwrap();
    fs::write(
        dir.join("Letter 2.md"),
        "I sold the piano, not the stool.\n",
    )
    .unwrap();
    let mut d = Desk::open(root, 120, 35);
    let path = dir.join("Letter.md");
    let row = |a: &App| {
        let is = |&v: &usize| a.project.nodes[v].path == path;
        a.visible.iter().position(is)
    };
    assert!(row(&d.app).is_some(), "{}", d.rows().join("\n"));
    d.app.sel = row(&d.app).unwrap();
    d.app.focus = Focus::Tree;
    d.key(KeyCode::Char('d'));
    assert!(d.shows("5 words go with it"), "{}", d.rows().join("\n"));
    d.key(KeyCode::Char('y'));
    assert!(!path.exists());
    assert!(dir.join("Letter 2.md").exists(), "{}", d.status());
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
    let aside = tempfile::tempdir().unwrap();
    let away = aside.path().join("project");
    fs::rename(&root, &away).unwrap();
    d.key(KeyCode::Char('y'));
    fs::rename(&away, &root).unwrap();
    assert_eq!(
        d.app.msg,
        "The project's folder isn't there. Try again when it is back."
    );
    assert!(named.exists());
}

#[test]
fn undo_does_not_cross_a_scene_that_disappeared_and_was_replaced() {
    if !shelf_home("keeping::undo_does_not_cross_a_scene_that_disappeared_and_was_replaced") {
        return;
    }
    let mut d = reused_scene();
    let now = d.app.editor.text();
    d.ctrl('z');
    assert_eq!(d.app.editor.text(), now);
}

#[test]
fn first_edit_of_a_reused_scene_keeps_its_original_version() {
    if !shelf_home("keeping::first_edit_of_a_reused_scene_keeps_its_original_version") {
        return;
    }
    let mut d = reused_scene();
    d.typed("New ");
    assert!(d.app.commit_saves());
    let kept = history::versions(&d.root, &first_scene(&d.root));
    assert!(kept.iter().any(|v| v.text == "Fresh snow."));
}

fn reused_scene() -> Desk {
    let root = book("reused-scene", true);
    let scene = first_scene(&root);
    fs::write(&scene, "The old lantern.").unwrap();
    let mut d = Desk::open(root, 120, 35);
    d.key(KeyCode::Tab);
    d.typed("Cold ");
    assert!(d.app.commit_saves());
    let open = |d: &mut Desk, path: &Path| {
        let i = d
            .app
            .project
            .nodes
            .iter()
            .position(|n| n.path == path)
            .unwrap();
        d.app.reveal(i);
        d.app.focus = Focus::Tree;
        d.key(KeyCode::Enter);
        assert_eq!(d.app.open, Some(i));
    };
    let other = d
        .app
        .project
        .nodes
        .iter()
        .find(|n| n.kind == grimoire_core::project::Kind::Scene && n.path != scene)
        .unwrap()
        .path
        .clone();
    open(&mut d, &other);
    fs::remove_file(&scene).unwrap();
    d.app.reload_tree().unwrap();
    assert!(!d.app.project.nodes.iter().any(|n| n.path == scene));
    fs::write(&scene, "Fresh snow.").unwrap();
    d.app.reload_tree().unwrap();
    open(&mut d, &scene);
    assert!(d.app.editor.text().contains("Fresh snow."));
    d
}

/// A new book's first scenes are all alike, and none is another one moved: when
/// the open one is deleted elsewhere, its words don't land in the next chapter.
#[test]
fn a_scene_deleted_elsewhere_is_not_taken_for_another_empty_one() {
    let root = book("alike", true);
    let scene = first_scene(&root);
    let old = scene.with_file_name("09-Old.md");
    fs::write(&old, "old").unwrap();
    project::trash(&root, &old).unwrap();
    let mut d = Desk::open(root.clone(), 120, 35);
    d.key(KeyCode::Tab);
    d.typed("words nobody else has ");
    let before = everything(&root);
    fs::remove_file(&scene).unwrap();
    // Anything that reads the outline again: here, emptying the Trash.
    d.app.start_empty_trash();
    d.key(KeyCode::Char('y'));
    assert_eq!(d.app.editor.text(), "", "it closed");
    let said = "isn't in the project any more · its unsaved words are kept";
    let notice = d.app.deck.shell.notices.latest().unwrap_or_default();
    assert!(notice.contains(said), "{notice} / {}", d.app.msg);
    d.app.commit_saves();
    let after = everything(&root);
    let left = before.into_iter().filter(|(p, _)| *p != scene);
    assert_eq!(after, left.collect::<Vec<_>>(), "no other scene changed");
    let e = Desk::open(root.clone(), 120, 35);
    let Overlay::Recover { items, .. } = &e.app.overlay else {
        panic!("nothing is offered: {}", e.rows().join("\n"));
    };
    assert!(items[0].text.contains("words nobody else has"));
}

/// An act renamed elsewhere takes all its chapters along, and in a new book
/// their first scenes are all alike: the open one is the one in its place.
#[test]
fn a_scene_that_moved_with_others_like_it_is_followed_by_its_place() {
    let root = book("moved-alike", true);
    let act = root.join("manuscript/01-Part-One");
    let scene = act.join("02-Chapter-Two/01-Scene-One.md");
    let mut d = Desk::open(root.clone(), 120, 35);
    let i = d.app.project.nodes.iter().position(|n| n.path == scene);
    d.app.reveal(i.unwrap());
    d.app.focus = Focus::Tree;
    d.key(KeyCode::Enter);
    let renamed = act.with_file_name("01-The-Coast");
    fs::rename(&act, &renamed).unwrap();
    looks(&mut d);
    assert!(d.app.msg.contains("followed it"), "{}", d.app.msg);
    d.app.focus = Focus::Editor;
    d.typed("thunder ");
    d.app.commit_saves();
    let holds: Vec<PathBuf> = everything(&root)
        .into_iter()
        .filter(|(_, text)| text.contains("thunder"))
        .map(|(path, _)| path)
        .collect();
    assert_eq!(holds, [renamed.join("02-Chapter-Two/01-Scene-One.md")]);
}

fn confirm_book_replace(d: &mut Desk) {
    d.app.open_find_book("oldname".into());
    if let Overlay::FindBook { confirm, with, .. } = &mut d.app.overlay {
        *confirm = true;
        *with = Some("newname".into());
    }
    d.key(KeyCode::Char('y'));
}

/// The history couldn't be written when the words were saved. It can now, and
/// nothing has been typed since.
#[test]
fn the_words_of_before_go_into_the_history_as_soon_as_it_has_room() {
    let root = book("history-later", true);
    let scene = first_scene(&root);
    fs::write(&scene, "as it was this morning").unwrap();
    let mut d = Desk::open(root.clone(), 120, 35);
    let h = grimoire_core::history::dir_for(&root, &scene);
    fs::create_dir_all(h.parent().unwrap()).unwrap();
    fs::write(&h, "blocked").unwrap();
    d.key(KeyCode::Tab);
    d.ctrl('a');
    d.typed("other words");
    assert!(d.app.commit_saves(), "{}", d.app.msg);
    assert!(d.app.msg.contains("earlier versions"), "{}", d.app.msg);
    assert!(fs::read_to_string(&scene).unwrap().contains("other words"));
    fs::remove_file(&h).unwrap();
    assert!(d.app.commit_saves(), "{}", d.app.msg);
    let kept = fs::read_dir(&h).into_iter().flatten().flatten();
    let kept: Vec<_> = kept
        .filter_map(|e| fs::read_to_string(e.path()).ok())
        .collect();
    assert!(
        kept.iter().any(|t| t.contains("as it was this morning")),
        "{kept:?}"
    );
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
    for path in [&scene, &other] {
        assert_eq!(fs::read_to_string(path).unwrap(), "oldname");
    }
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
    let theirs = fs::read_to_string(&copy).unwrap();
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
    assert_ne!(theirs, old);
    assert_eq!(fs::read_to_string(&scene).unwrap(), theirs);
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
fn review_refresh_keeps_unrecoverable_node() {
    let root = book("refresh-failed", true);
    let scene = first_scene(&root);
    let mut d = Desk::open(root.clone(), 120, 35);
    d.key(KeyCode::Tab);
    d.typed("My only words");
    fs::remove_file(scene).unwrap();
    no_recovery(&root);
    d.app.reload_for_shots();
    assert!(d.app.open.is_some());
    assert_eq!(d.app.project.dirty_count(), 1);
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
fn review_storage_location_never_claims_a_completed_sync() {
    let mut d = Desk::open(book("sync-location", true), 100, 32);
    d.app.open_kept();
    d.draw();
    assert!(d.shows("Local to this laptop."), "{}", d.rows().join("\n"));
    d.app.cloud = Some(grimoire_core::cloud::Client::Dropbox);
    d.draw();
    assert!(d.shows("In a Dropbox folder"), "{}", d.rows().join("\n"));
    assert!(d.shows("Only Dropbox knows if it's up to date"));
    assert!(!d.shows("Synced"));
}

#[test]
fn review_waiting_quit_needs_a_durable_copy() {
    let root = book("undurable", true);
    let scene = first_scene(&root);
    let mut d = Desk::open(root.clone(), 120, 35);
    d.key(KeyCode::Tab);
    d.typed("My only words");
    fs::remove_file(scene).unwrap();
    no_recovery(&root);
    d.ctrl('q');
    assert!(!d.left);
    d.ctrl('q');
    assert!(!d.left);
    assert!(d.app.editor.text().contains("My only words"));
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

/// How a scene was before this session couldn't be kept. Saving another scene
/// says nothing about it, and it's tried again then.
#[test]
fn an_earlier_version_that_waits_is_not_forgotten_by_the_next_save() {
    let root = book("waiting-history", true);
    let scene = first_scene(&root);
    let other = scene.with_file_name("09-Other.md");
    fs::write(&scene, "How it was.\n").unwrap();
    fs::write(&other, "Another.\n").unwrap();
    let mut d = Desk::open(root.clone(), 120, 35);
    let open = |d: &mut Desk, path: &Path| {
        let i = d.app.project.nodes.iter().position(|n| n.path == path);
        d.app.reveal(i.unwrap());
        d.app.focus = Focus::Tree;
        d.key(KeyCode::Enter);
        assert_eq!(d.app.focus, Focus::Editor);
    };
    let versions = grimoire_core::history::dir_for(&root, &scene);
    let _ = fs::remove_dir_all(&versions);
    fs::create_dir_all(versions.parent().unwrap()).unwrap();
    fs::write(&versions, "in the way").unwrap();
    open(&mut d, &scene);
    d.typed("First. ");
    assert!(d.app.commit_saves());
    assert!(d.app.msg.contains("earlier versions"), "{}", d.app.msg);

    open(&mut d, &other);
    d.typed("Second. ");
    d.ctrl('s');
    assert!(d.app.msg.contains("earlier versions"), "{}", d.app.msg);

    fs::remove_file(&versions).unwrap();
    d.typed("Third. ");
    d.ctrl('s');
    assert!(!d.app.msg.contains("earlier versions"), "{}", d.app.msg);
    let kept = grimoire_core::history::versions(&root, &scene);
    assert!(kept.iter().any(|v| v.text.contains("How it was.")));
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

/// Moved, but it won't open from there, and something else is at its old place
/// by now: both folders stay, and the words typed meanwhile go home.
#[test]
fn a_move_that_cant_be_undone_loses_nothing() {
    let root = book("move-stuck", true);
    let scene = first_scene(&root);
    fs::write(&scene, "She drove all night. ".repeat(40)).unwrap();
    let mut d = Desk::open(root.clone(), 120, 35);
    let state = root.with_extension("state");
    d.app.state_file = Some(state.clone());
    let dest = root.with_extension("moved");
    let _ = fs::remove_dir_all(&dest);
    fs::rename(&root, &dest).unwrap();
    fs::create_dir(&root).unwrap();
    fs::write(root.join("arrival"), "keep").unwrap();
    d.app.move_reopen_failed(&root, &dest, "it won't open");
    assert!(d.app.msg.contains(dest.to_str().unwrap()), "{}", d.app.msg);
    assert!(
        fs::read_to_string(&state)
            .unwrap()
            .contains(dest.to_str().unwrap())
    );

    d.key(KeyCode::Tab);
    d.typed("typed after the move ");
    looks(&mut d);
    assert!(d.app.words_are_safe(), "{}", d.app.msg);
    let there: Vec<_> = fs::read_dir(&root).unwrap().flatten().collect();
    assert_eq!(there.len(), 1, "nothing is put there: {there:?}");

    d.app.load_book(&dest).unwrap();
    d.draw();
    assert!(d.shows("RECOVERED WORDS"), "{}", d.rows().join("\n"));
    d.key(KeyCode::Enter);
    let moved = dest.join(scene.strip_prefix(&root).unwrap());
    let now = fs::read_to_string(moved).unwrap();
    assert!(now.contains("typed after the move"), "{now}");
    assert!(root.join("arrival").is_file());
    fs::remove_dir_all(dest).unwrap();
}

#[test]
fn r15_away_retry_says_when_the_words_are_safe() {
    if !shelf_home("keeping::r15_away_retry_says_when_the_words_are_safe") {
        return;
    }
    let root = book("away-retry", true);
    let mut d = Desk::open(root.clone(), 120, 35);
    d.key(KeyCode::Tab);
    d.typed("A second chance.");
    let here = recovery::away::folder(&root);
    fs::create_dir_all(here.parent().unwrap()).unwrap();
    fs::write(&here, "blocked").unwrap();
    let gone = root.with_extension("gone");
    fs::rename(&root, &gone).unwrap();
    assert!(!d.app.commit_saves());
    assert!(d.app.msg.contains("Keep it open"), "{}", d.app.msg);
    fs::remove_file(here).unwrap();
    assert!(d.app.commit_saves());
    assert!(d.app.msg.contains("kept on this computer"), "{}", d.app.msg);
    fs::rename(gone, root).unwrap();
}

#[test]
fn r15_returning_folder_keeps_save_warnings() {
    if !shelf_home("keeping::r15_returning_folder_keeps_save_warnings") {
        return;
    }
    for conflict in [true, false] {
        let tag = if conflict {
            "back-conflict"
        } else {
            "back-history"
        };
        let root = book(tag, true);
        let scene = first_scene(&root);
        let mut d = Desk::open(root.clone(), 120, 35);
        d.key(KeyCode::Tab);
        d.typed("Words about a lantern.");
        let gone = root.with_extension("gone");
        fs::rename(&root, &gone).unwrap();
        assert!(d.app.commit_saves());
        fs::rename(&gone, &root).unwrap();
        if conflict {
            fs::write(&scene, "Written elsewhere.").unwrap();
        } else {
            block(&root, "history");
        }
        looks(&mut d);
        if conflict {
            beside(&d);
            assert!(d.app.msg.contains("changed elsewhere"), "{}", d.app.msg);
        } else {
            assert!(d.app.msg.contains("earlier versions"), "{}", d.app.msg);
        }
    }
}
