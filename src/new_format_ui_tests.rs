//! Moving an old project to the new format, and the plain copies that were
//! changed outside.
use super::*;
use crate::book_file::BookFile;
use grimoire_book::convert;
use grimoire_book::store::is_there;
use std::time::Instant;

fn until(d: &mut Desk, what: &str, mut done: impl FnMut(&App) -> bool) {
    let end = Instant::now() + Duration::from_secs(60);
    while !done(&d.app) {
        assert!(Instant::now() < end, "{what}: {}", d.app.msg);
        d.app
            .tick_book_file(Instant::now() + Duration::from_secs(60));
        std::thread::sleep(Duration::from_millis(5));
    }
    d.draw();
}

fn kept_box(d: &mut Desk) {
    d.menu(&["Project", "This project", "Where this project is kept…"]);
}

#[test]
fn an_old_project_moves_once_and_the_new_one_opens() {
    let mut d = Desk::open(book("format-move", true), 120, 40);
    d.key(KeyCode::Tab);
    d.typed("A line from today. ");
    let old = d.app.project.root.clone();
    fs::create_dir_all(old.join(".grimoire")).unwrap();
    fs::write(old.join(".grimoire/sync.json"), "{}").unwrap();
    assert!(d.app.sync_enabled());
    kept_box(&mut d);
    assert!(d.shows("Move it to the new format"));
    d.key(KeyCode::Char('n'));
    assert!(d.shows("MOVE TO THE NEW FORMAT"));
    d.key(KeyCode::Enter);
    until(&mut d, "the move", |app| app.moving.is_none());
    let new = d.app.project.root.clone();
    assert_ne!(new, old, "{}", d.app.msg);
    assert!(is_there(&new) && !is_there(&old));
    assert!(
        d.app.msg.contains("turn on Google Drive sync"),
        "{}",
        d.app.msg
    );
    assert!(!d.app.sync_enabled());
    assert!(
        d.app
            .project
            .nodes
            .iter()
            .any(|n| n.body.contains("A line from today."))
    );
    // The new one has nothing left to move, and the old one can't go twice.
    kept_box(&mut d);
    assert!(!d.shows("Move it to the new format"));
    d.key(KeyCode::Esc);
    assert!(d.app.open_book(&old), "{}", d.app.msg);
    assert!(!d.app.sync_enabled());
    d.app.note_format();
    let said = d.app.deck.shell.notices.latest().unwrap_or_default();
    assert!(said.contains("This is the old project"), "{said}");
    kept_box(&mut d);
    assert!(!d.shows("Move it to the new format"));
}

#[cfg(target_os = "linux")]
#[test]
fn r6_a_waiting_save_names_the_old_project_after_a_move() {
    if !shelf_home_exact(
        "ui_tests::new_format_ui_tests::r6_a_waiting_save_names_the_old_project_after_a_move",
    ) {
        return;
    }
    own_data();
    let dir = tempfile::tempdir().unwrap();
    let mut d = Desk::open(scaffold_book(dir.path().join("Lantern"), true), 120, 40);
    let root = d.app.project.root.clone();
    let scene = first_scene(&root);
    let i = d
        .app
        .project
        .nodes
        .iter()
        .position(|n| n.path == scene)
        .unwrap();
    let words = "These words belong to the earlier window.";
    d.key(KeyCode::Tab);
    d.typed(words);
    d.app.flush();
    assert!(d.app.project.nodes[i].dirty);
    let new = grimoire_book::convert::convert(
        &root,
        &std::sync::atomic::AtomicBool::new(false),
        &mut |step| {
            if step == grimoire_book::convert::Step::Checking {
                assert_eq!(d.app.project.save_dirty().waiting, [i]);
            }
        },
    )
    .unwrap();
    assert!(d.app.commit_saves());
    assert!(fs::read_to_string(&scene).unwrap().contains(words));
    let new_scene = new.join(scene.strip_prefix(&root).unwrap());
    assert!(!fs::read_to_string(new_scene).unwrap().contains(words));
    let said = d.app.deck.shell.notices.latest().unwrap_or_default();
    assert!(
        said.contains("saved in the old project") && said.contains(&books::pretty(&new)),
        "{said:?}"
    );
}

#[test]
fn what_isnt_settled_is_named_and_nothing_moves() {
    let mut d = Desk::open(book("format-unsettled", true), 120, 40);
    let root = d.app.project.root.clone();
    fs::create_dir_all(root.join("notes")).unwrap();
    fs::write(root.join("notes/Old.md"), b"caf\xe9").unwrap();
    d.app.open_new_format();
    d.draw();
    assert!(d.shows("Old.md"));
    d.key(KeyCode::Enter);
    assert_eq!(d.app.overlay, Overlay::None);
    assert!(d.app.moving.is_none());
    assert_eq!(d.app.project.root, root);
}

#[test]
fn a_move_can_be_stopped() {
    let mut d = Desk::open(book("format-stop", true), 120, 40);
    let root = d.app.project.root.clone();
    let place = convert::place_for(&root).unwrap();
    d.app.open_new_format();
    d.key(KeyCode::Enter);
    assert!(d.app.moving.is_some());
    d.key(KeyCode::Esc);
    until(&mut d, "the answer", |app| app.moving.is_none());
    assert_eq!(d.app.overlay, Overlay::None);
    // It may have been done already.
    let done = d.app.project.root != root;
    assert_eq!(done, d.app.msg.contains("moved to"), "{}", d.app.msg);
    assert_eq!(place.exists(), done);
    assert_eq!(convert::moved_to(&root), done.then_some(place));
}

/// Help is open over the move when it ends. Closing it must not lead back to a
/// box that no key closes.
#[test]
fn help_doesnt_bring_a_finished_move_back() {
    let mut d = Desk::open(book("format-help", true), 120, 40);
    d.app.completed_move_for_test(d.root.join("not/there"));
    d.key(KeyCode::F(1));
    assert!(matches!(d.app.overlay, Overlay::Help { .. }));
    until(&mut d, "the answer", |app| app.moving.is_none());
    assert!(matches!(d.app.overlay, Overlay::Help { .. }));
    d.key(KeyCode::Esc);
    assert_eq!(d.app.overlay, Overlay::None, "{}", d.screen());
}

/// Nothing can be written while the project is copied, whatever is pressed.
#[test]
fn no_key_leads_past_a_move_or_a_forget() {
    use crate::app::overlays::forget::Forget;
    let mut d = Desk::open(book("format-keys", true), 120, 40);
    d.key(KeyCode::Tab);
    d.typed("Before. ");
    assert!(d.app.commit_saves());
    let words = d.app.editor.text();
    let mut keys: Vec<KeyEvent> = (1..=12)
        .map(|n| KeyEvent::new(KeyCode::F(n), KeyModifiers::NONE))
        .collect();
    for c in ('a'..='z').filter(|c| *c != 'q') {
        for with in [KeyModifiers::CONTROL, KeyModifiers::ALT] {
            keys.push(KeyEvent::new(KeyCode::Char(c), with));
        }
    }
    for code in [
        KeyCode::Char('?'),
        KeyCode::Esc,
        KeyCode::Tab,
        KeyCode::Enter,
    ] {
        keys.push(KeyEvent::new(code, KeyModifiers::NONE));
    }
    let (_says, said) = std::sync::mpsc::channel::<()>();
    let work = move |_: &_, _| {
        let _ = said.recv();
        Ok(())
    };
    d.app.forgetting = Some(crate::backup_service::spawn_work("forget", work).unwrap());
    for key in keys {
        d.app.overlay = Overlay::Forget(Forget::Working);
        d.press(key);
        d.key(KeyCode::Esc);
        d.key(KeyCode::Esc);
        d.typed("x");
        let there = matches!(d.app.overlay, Overlay::Forget(Forget::Working));
        assert!(there, "{key:?}: {:?}", d.app.overlay);
        assert_eq!(d.app.editor.text(), words, "{key:?}");
    }
}

/// Sync is off, so that isn't what leaving waits for.
#[test]
fn leaving_says_what_it_waits_for() {
    let mut d = Desk::open(book("format-leave", false), 120, 40);
    let (says, said) = std::sync::mpsc::channel::<()>();
    let work = move |_: &_, _| {
        let _ = said.recv();
        Ok(())
    };
    d.app.forgetting = Some(crate::backup_service::spawn_work("forget", work).unwrap());
    assert!(!d.app.sync_enabled());
    assert!(!d.app.sync_before_leave());
    assert!(d.app.msg.contains("history"), "{}", d.app.msg);
    assert!(!d.app.msg.contains("Syncing"), "{}", d.app.msg);
    drop(says);
    d.app.forgetting = None;
    assert!(d.app.sync_before_leave(), "{}", d.app.msg);
}

#[test]
fn a_copy_changed_outside_is_asked_about() {
    let mut d = Desk::open(book("format-copy", true), 120, 40);
    let root = d.app.project.root.clone();
    crate::book_file::give(&root).unwrap();
    let mut copies = vec![root.join("typst/manuscript")];
    let copy = loop {
        let at = copies.pop().expect("a chapter's copy");
        if at.is_dir() {
            copies.extend(fs::read_dir(at).unwrap().map(|e| e.unwrap().path()));
        } else {
            break at;
        }
    };
    let mut text = fs::read_to_string(&copy).unwrap();
    text.push_str("\n\nWritten in another program.\n");
    fs::write(&copy, text).unwrap();
    d.app.book_file = BookFile::start(&root);
    until(&mut d, "the question", |app| app.changed_copies() == 1);
    let scenes = |app: &App| -> String {
        let all = app.project.nodes.iter();
        all.filter_map(|n| fs::read_to_string(&n.path).ok())
            .collect()
    };
    assert!(!scenes(&d.app).contains("another program"));
    kept_box(&mut d);
    d.key(KeyCode::Char('p'));
    assert!(d.shows("CHANGED COPIES"));
    d.key(KeyCode::Enter);
    assert_eq!(d.app.overlay, Overlay::None);
    until(&mut d, "the words", |app| {
        scenes(app).contains("another program")
    });
}

#[test]
fn a_change_from_drive_waits_until_the_move_is_over() {
    let mut d = Desk::open(book("format-merge", true), 120, 40);
    let root = d.app.project.root.clone();
    d.app.open_new_format();
    // A sync that was still running brings a change while the box is open.
    let page = |text: &str| format!("---\ntitle: Scene One\n---\n\n{text}\n");
    let scene = first_scene(&root);
    let copy = scene.with_file_name("01-Scene-One (from Drive, 2026-11-02 09-30).md");
    let base = root.join(".sync-merge-base.md");
    fs::write(&scene, page("First, mine.\n\nSecond.")).unwrap();
    fs::write(&copy, page("First.\n\nSecond, theirs.")).unwrap();
    fs::write(&base, page("First.\n\nSecond.")).unwrap();
    d.app.reload_tree().unwrap();
    let at = |p: &Path| p.strip_prefix(&root).unwrap().display().to_string();
    d.app.deck.shell.backup.sync.pending = vec![crate::sync_service::Pending {
        path: at(&scene),
        parked: at(&copy),
        merge_base: Some(base.to_string_lossy().into_owned()),
    }];
    d.key(KeyCode::Enter);
    assert!(d.app.moving.is_some(), "{}", d.app.msg);
    d.app.tick_sync();
    assert!(copy.exists(), "it was merged while the project was copied");
    // It's merged once nothing copies the project any more.
    d.app.moving = None;
    d.app.tick_sync();
    assert!(!copy.exists(), "{}", d.app.msg);
    let text = fs::read_to_string(&scene).unwrap();
    assert_eq!(text, page("First, mine.\n\nSecond, theirs."));
}
