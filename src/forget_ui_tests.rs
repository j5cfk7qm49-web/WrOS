//! Forgetting what a project said before.
use super::*;
use grimoire_book::forget;
use std::time::Instant;

const RARE: &str = "zanzibar";

/// A project that said a rare word once, and has a dated copy and Trash of it.
fn talkative(tag: &str) -> Desk {
    let root = book(tag, true);
    crate::book_file::give(&root).unwrap();
    for at in [
        ".grimoire/history/x/2026-12-24_080000.md",
        ".grimoire/trash/Cut.md",
    ] {
        let path = root.join(at);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, RARE).unwrap();
    }
    Desk::open(root, 120, 40)
}

fn until(d: &mut Desk, what: &str, mut done: impl FnMut(&App) -> bool) {
    let end = Instant::now() + Duration::from_secs(60);
    while !done(&d.app) {
        assert!(Instant::now() < end, "{what}: {}", d.app.msg);
        d.app.tick_forget();
        std::thread::sleep(Duration::from_millis(5));
    }
    d.draw();
}

fn rare(root: &Path) -> usize {
    let mut left = vec![root.to_path_buf()];
    let mut n = 0;
    while let Some(at) = left.pop() {
        if at.is_dir() {
            left.extend(fs::read_dir(at).unwrap().map(|e| e.unwrap().path()));
        } else {
            let bytes = fs::read(at).unwrap();
            n += usize::from(bytes.windows(RARE.len()).any(|w| w == RARE.as_bytes()));
        }
    }
    n
}

#[cfg(target_os = "linux")]
#[test]
fn r5_forget_confirmation_takes_a_question_mark() {
    if !shelf_home_exact("ui_tests::forget_ui_tests::r5_forget_confirmation_takes_a_question_mark")
    {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let root = scaffold_book(dir.path().join("Where is the lantern?"), true);
    crate::book_file::give(&root).unwrap();
    let mut d = Desk::open(root.clone(), 120, 40);
    d.menu(&["Project", "This project", "Forget history…"]);
    d.typed(&crate::books::title_of_folder(&root));
    d.key(KeyCode::Enter);
    assert!(d.app.forgetting.is_some(), "{}", d.screen());
    until(&mut d, "forgetting", |app| app.forgetting.is_none());
    assert_eq!(forget::count(&root), 1);
}

/// On a small screen the name and the keys stay, and the arrows bring up the
/// rest of what goes and what stays.
#[test]
fn all_of_the_forget_box_can_be_read_on_a_small_screen() {
    let mut d = talkative("forget-small");
    fs::write(d.app.project.root.join(".grimoire/sync.json"), "{}").unwrap();
    d.resize(50, 16);
    d.app.open_forget();
    d.typed(&"a long name ".repeat(8));
    d.typed("zebra");
    d.draw();
    let mut seen = String::new();
    for _ in 0..40 {
        let screen = d.screen();
        assert!(screen.contains("zebra"), "{screen}");
        assert!(screen.contains("esc keep it"), "{screen}");
        seen += &screen;
        d.key(KeyCode::Down);
    }
    for words in ["undone", "Goes: ", "Stays: ", "30", "longer"] {
        assert!(seen.contains(words), "{words}\n{seen}");
    }
    // One step up moves at once.
    let end = d.screen();
    d.key(KeyCode::Up);
    assert_ne!(d.screen(), end);
}

/// What has to be typed is the folder's name, so all of it has to be there.
#[test]
fn a_long_folder_name_can_be_read_before_it_is_typed() {
    let mut d = Desk::open(book("delete-long", true), 80, 24);
    let name = format!("{}Zebra", "A Title That Goes On ".repeat(5));
    d.app.overlay = Overlay::DeleteBook {
        root: PathBuf::from("/tmp").join(&name),
        yes: true,
        typed: name.replace("Zebra", "Zeb"),
        back: 0,
    };
    d.draw();
    let screen = d.screen();
    assert!(screen.contains("Zebra"), "{screen}");
    assert!(screen.contains("On Zeb█"), "{screen}");
}

/// The way out always shows, and that there is more.
#[test]
fn a_long_list_of_what_comes_first_leaves_room_for_the_keys() {
    use crate::app::overlays::new_format::NewFormat;
    let mut d = Desk::open(book("first-long", true), 80, 24);
    let one = |n| grimoire_book::convert::Unsettled {
        what: format!(
            "manuscript/01-Part One/{n:02}-A Long Chapter Name/01-A Scene With A Name That Goes On Much Longer Than The Names Most Writers Give.md"
        ),
        why: "was changed here and on Google Drive".into(),
    };
    let all: Vec<_> = (0..12).map(one).collect();
    for overlay in [
        Overlay::Forget(crate::app::overlays::forget::Forget::First(all.clone())),
        Overlay::NewFormat(NewFormat::Ask(all)),
    ] {
        d.app.overlay = overlay;
        d.draw();
        let screen = d.screen();
        assert!(screen.contains("esc close"), "{screen}");
        assert!(screen.contains("and more"), "{screen}");
    }
}

#[test]
fn history_is_forgotten_only_after_the_name_is_typed() {
    let mut d = talkative("forget");
    let root = d.app.project.root.clone();
    let name = crate::books::title_of_folder(&root);
    let scene = fs::read(first_scene(&root)).unwrap();
    d.menu(&["Project", "This project", "Forget history…"]);
    assert!(d.shows("FORGET HISTORY"));
    assert!(d.shows("1 dated copy") && d.shows("the Trash (1)"));
    assert!(d.shows("Stays: "));
    // Without a word typed, `Enter` never begins, even for a project with no title.
    d.app.project.meta.title.clear();
    d.key(KeyCode::Enter);
    assert!(d.app.forgetting.is_none(), "it began with no name");
    d.typed("Another name");
    d.key(KeyCode::Enter);
    assert!(d.app.forgetting.is_none(), "it began with a wrong name");
    assert!(d.app.msg.contains("exactly"), "{}", d.app.msg);
    d.key(KeyCode::Esc);
    assert_eq!(rare(&root), 2);
    d.menu(&["Project", "This project", "Forget history…"]);
    d.typed(&name);
    d.key(KeyCode::Enter);
    assert!(d.app.forgetting.is_some(), "{}", d.app.msg);
    until(&mut d, "forgetting", |app| app.forgetting.is_none());
    assert!(d.app.msg.contains("begins here"), "{}", d.app.msg);
    assert_eq!(d.app.overlay, Overlay::None);
    assert_eq!(rare(&root), 0);
    assert_eq!(d.app.project.root, root);
    assert_eq!(fs::read(first_scene(&root)).unwrap(), scene);
    // The outline doesn't show what was in the Trash.
    let trash = root.join(".grimoire/trash");
    assert!(
        d.app
            .project
            .nodes
            .iter()
            .all(|n| !n.path.starts_with(&trash) || n.path == trash)
    );
    assert_eq!(forget::count(&root), 1);
}

#[test]
fn forgetting_distinguishes_drive_versions_from_the_bin() {
    let mut d = talkative("forget-drive-versions");
    fs::write(d.app.project.root.join(".grimoire/sync.json"), "{}").unwrap();
    d.app.open_forget();
    d.draw();
    let screen = d.screen();
    let (left, first) = d.place("Stays:").unwrap_or_else(|| panic!("{screen}"));
    let buf = d.term.backend().buffer();
    let stays = (first..buf.area.height)
        .map(|y| {
            (left..buf.area.width)
                .map(|x| buf[(x, y)].symbol())
                .take_while(|&cell| cell != "│")
                .collect::<String>()
        })
        .take_while(|row| !row.trim_start().starts_with("Type "))
        .collect::<Vec<_>>()
        .join(" ");
    let stays = stays.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        stays.contains(
            "Drive keeps deleted files in its bin for 30 days. Earlier versions can stay longer."
        ),
        "{screen}"
    );
}

#[test]
fn the_trash_stays_if_the_writer_says_so() {
    let mut d = talkative("forget-keep");
    let root = d.app.project.root.clone();
    d.app.open_forget();
    d.draw();
    assert!(d.shows("[x] Clear the Trash (1) too"));
    d.key(KeyCode::Tab);
    d.draw();
    assert!(d.shows("[ ] Clear the Trash (1) too"));
    d.typed(&crate::books::title_of_folder(&root));
    d.key(KeyCode::Enter);
    until(&mut d, "forgetting", |app| app.forgetting.is_none());
    assert!(root.join(".grimoire/trash/Cut.md").is_file());
    assert_eq!(rare(&root), 1);
}

#[test]
fn nothing_is_forgotten_while_words_wait_for_a_decision() {
    let mut d = talkative("forget-first");
    let root = d.app.project.root.clone();
    d.app.deck.shell.backup.sync.pending = vec![crate::sync_service::Pending {
        path: "notes/Map.md".into(),
        ..Default::default()
    }];
    d.app.open_forget();
    d.draw();
    assert!(d.shows("notes/Map.md was changed here and on Google Drive"));
    d.key(KeyCode::Enter);
    assert_eq!(d.app.overlay, Overlay::None);
    assert!(d.app.forgetting.is_none());
    assert_eq!(rare(&root), 2);
}

#[cfg(unix)]
#[test]
fn r5_forget_with_sync_off_waits_for_drive_confirmation() {
    if !shelf_home_exact(
        "ui_tests::forget_ui_tests::r5_forget_with_sync_off_waits_for_drive_confirmation",
    ) {
        return;
    }
    let mut d = talkative("forget-sync-off");
    let root = d.app.project.root.clone();
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("wros-sync");
    let log = dir.path().join("asked");
    fs::write(
        &script,
        format!(
            "import sys\nopen({log:?}, 'w').write(sys.stdin.read())\nprint('{{\"ok\": true, \"data\": {{\"cleared\": true}}}}')\n"
        ),
    )
    .unwrap();
    d.app.deck.shell.backup.sync.script = Some(script);
    d.app.deck.shell.backup.status.google_connected = true;

    crate::book_file::forget(&root, false).unwrap();
    assert!(!d.app.sync_enabled());
    d.app.tick_forget();
    assert!(!log.exists());
    assert!(forget::drive_has_the_past(&root), "Drive never answered");

    fs::write(root.join(".grimoire/sync.json"), "{}").unwrap();
    until(&mut d, "the Drive reply after enabling sync", |_| {
        !forget::drive_has_the_past(&root)
    });
    assert!(
        fs::read_to_string(log)
            .unwrap()
            .contains(r#""op":"forget""#)
    );
}

#[cfg(unix)]
#[test]
fn google_drive_is_cleared_once_it_answers() {
    let mut d = talkative("forget-drive");
    let root = d.app.project.root.clone();
    fs::write(root.join(".grimoire/sync.json"), "{}").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("wros-sync");
    let answer = |text: &str| {
        let text = format!(
            "import json, sys\nopen({:?}, 'a').write(sys.stdin.read() + '\\n')\nprint('{text}')\n",
            dir.path().join("log")
        );
        fs::write(&script, text).unwrap();
    };
    answer(r#"{"ok": false, "error": "offline"}"#);
    let set = |app: &mut App| {
        app.deck.shell.backup.sync.script = Some(script.clone());
        app.deck.shell.backup.status.google_connected = true;
        app.deck.shell.backup.forget = Default::default();
    };
    set(&mut d.app);
    crate::book_file::forget(&root, false).unwrap();
    let asked = || fs::read_to_string(dir.path().join("log")).map_or(0, |l| l.lines().count());
    until(&mut d, "the first try", |app| {
        asked() == 1 && !app.deck.shell.backup.forget.is_running()
    });
    assert!(forget::drive_has_the_past(&root), "it was never cleared");
    answer(r#"{"ok": true, "data": {"cleared": true}}"#);
    set(&mut d.app);
    until(&mut d, "the second try", |_| {
        !forget::drive_has_the_past(&root)
    });
    let log = fs::read_to_string(dir.path().join("log")).unwrap();
    assert!(log.contains(r#""op":"forget""#), "{log}");
    assert_eq!(asked(), 2);
    let said = d.app.deck.shell.notices.latest().unwrap_or_default();
    assert!(said.contains("none of this project's old words"), "{said}");
}

/// A second Forget ends while Google Drive is still cleared for the first.
#[cfg(unix)]
#[test]
fn an_answer_from_google_drive_counts_only_for_the_forget_it_was_asked_for() {
    let mut d = talkative("forget-drive-twice");
    let root = d.app.project.root.clone();
    fs::write(root.join(".grimoire/sync.json"), "{}").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let (script, log, go) = (
        dir.path().join("wros-sync"),
        dir.path().join("log"),
        dir.path().join("go"),
    );
    let text = format!(
        "import os, sys, time\nopen({log:?}, 'a').write(sys.stdin.read() + '\\n')\nfor _ in range(3000):\n    if os.path.exists({go:?}):\n        break\n    time.sleep(0.01)\nprint('{}')\n",
        r#"{"ok": true, "data": {"cleared": true}}"#
    );
    fs::write(&script, text).unwrap();
    let backup = &mut d.app.deck.shell.backup;
    backup.sync.script = Some(script);
    backup.status.google_connected = true;
    backup.forget = Default::default();
    let asked = || fs::read_to_string(&log).map_or(0, |l| l.lines().count());
    crate::book_file::forget(&root, false).unwrap();
    until(&mut d, "the first question", |_| asked() == 1);
    crate::book_file::forget(&root, false).unwrap();
    assert_eq!(forget::count(&root), 2);
    fs::write(&go, "").unwrap();
    until(&mut d, "the first answer", |app| {
        !app.deck.shell.backup.forget.is_running()
    });
    assert!(
        forget::drive_has_the_past(&root),
        "nobody would clear what the second one forgot"
    );
    until(&mut d, "the second answer", |_| {
        !forget::drive_has_the_past(&root)
    });
    assert_eq!(asked(), 2);
}

/// Both work in the project's folder, and Forget doesn't begin while a sync runs.
#[test]
fn no_sync_begins_while_a_project_forgets() {
    let mut d = talkative("forget-no-sync");
    fs::write(d.root.join(".grimoire/sync.json"), "{}").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("wros-sync");
    fs::write(&script, r#"print('{"ok": true, "data": {}}')"#).unwrap();
    let backup = &mut d.app.deck.shell.backup;
    backup.sync.script = Some(script);
    backup.status.google_connected = true;
    let (go, wait) = std::sync::mpsc::channel::<()>();
    let work = move |_: &_, _| {
        let _ = wait.recv();
        Ok(())
    };
    d.app.forgetting = Some(crate::backup_service::spawn_work("forget", work).unwrap());
    let begins = |d: &mut Desk| {
        (0..3).any(|_| {
            d.app.tick_sync();
            d.app.deck.shell.backup.sync.has_work()
        })
    };
    let early = begins(&mut d);
    go.send(()).unwrap();
    until(&mut d, "the end of it", |app| app.forgetting.is_none());
    assert!(!early, "a sync began in the middle of it");
    assert!(begins(&mut d), "it comes afterwards");
}

/// Nobody ticks a closed desk, and its last sync waits for this.
#[test]
fn closing_the_display_waits_for_a_forget_or_a_move_only_as_long_as_it_takes() {
    for moves in [false, true] {
        let mut d = if moves {
            Desk::open(book("close-moving", true), 120, 40)
        } else {
            talkative("close-forgetting")
        };
        fs::write(d.root.join(".grimoire/sync.json"), "{}").unwrap();
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("wros-sync");
        let runs = dir.path().join("runs");
        let stub = format!(
            "import sys\nopen({:?}, 'a').write(sys.stdin.read() + '\\n')\nprint('{{\"ok\": true, \"data\": {{\"status\": \"synced\"}}}}')",
            runs.to_str().unwrap()
        );
        fs::write(&script, stub).unwrap();
        let backup = &mut d.app.deck.shell.backup;
        backup.sync.script = Some(script);
        backup.status.google_connected = true;
        if moves {
            d.app.open_new_format();
            d.key(KeyCode::Enter);
            assert!(d.app.moving.is_some(), "{}", d.app.msg);
        } else {
            let name = crate::books::title_of_folder(&d.root);
            d.menu(&["Project", "This project", "Forget history…"]);
            d.typed(&name);
            d.key(KeyCode::Enter);
            assert!(d.app.forgetting.is_some(), "{}", d.app.msg);
        }
        assert!(d.app.prepare_sync_after_close());
        let began = Instant::now();
        d.app
            .finish_sync_after_close(began + Duration::from_secs(40));
        assert!(
            began.elapsed() < Duration::from_secs(39),
            "moves: {moves}, {}",
            d.app.msg
        );
        assert!(d.app.moving.is_none() && d.app.forgetting.is_none());
        let ran = fs::read_to_string(&runs).unwrap_or_default();
        // The old project doesn't sync any more once it moved.
        assert!(moves || ran.contains("\"sync\""), "{ran}");
    }
}

/// The history of the project may be on its way to Google Drive at that moment.
#[test]
fn clearing_google_drive_waits_for_its_turn() {
    let mut d = talkative("forget-drive-turn");
    let root = d.app.project.root.clone();
    fs::write(root.join(".grimoire/sync.json"), "{}").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("wros-sync");
    let asked = dir.path().join("asked");
    fs::write(
        &script,
        format!(
            "open({:?}, 'a').write('.')\nprint('{{\"ok\": true, \"data\": {{\"cleared\": true}}}}')",
            asked.to_str().unwrap()
        ),
    )
    .unwrap();
    let backup = &mut d.app.deck.shell.backup;
    backup.sync.script = Some(script);
    backup.status.google_connected = true;
    backup.forget = Default::default();
    let held = crate::sync_service::hold_helper();
    crate::book_file::forget(&root, false).unwrap();
    until(&mut d, "the question", |app| {
        app.deck.shell.backup.forget.is_running()
    });
    // Long enough for one that doesn't wait to give up.
    std::thread::sleep(Duration::from_millis(300));
    d.app.tick_forget();
    assert!(d.app.deck.shell.backup.forget.is_running());
    assert!(!asked.exists(), "it asked while a sync had its turn");
    assert!(forget::drive_has_the_past(&root));
    drop(held);
    until(&mut d, "the answer", |_| !forget::drive_has_the_past(&root));
    assert!(asked.exists());
}

#[cfg(target_os = "linux")]
#[test]
fn r4_drive_confirmation_includes_complete_copies() {
    if !shelf_home("forget_ui_tests::r4_drive_confirmation_includes_complete_copies") {
        return;
    }
    let mut d = talkative("forget-complete");
    let root = d.app.project.root.clone();
    let dir = tempfile::tempdir().unwrap();
    let (script, env) = crate::drive_shelf::tests::drive(dir.path());
    let stub = fs::read_to_string(&script).unwrap().replace(
        "at = here / 'drive'",
        "if request['op'] == 'forget':\n    print(json.dumps(dict(ok=True, data=dict(cleared=True))))\n    sys.exit()\nat = here / 'drive'",
    );
    fs::write(&script, stub).unwrap();
    let backup = &mut d.app.deck.shell.backup;
    backup.copies = crate::copies::Copier::new(&dir.path().join("state"));
    backup.copies.agree(true).unwrap();
    let others = crate::copies::Others {
        documents: dir.path().join("empty"),
        known: vec![root.clone()],
    };
    backup
        .copies
        .start(script.clone(), env.clone(), Vec::new(), Some(others));
    while backup.copies.is_running() {
        backup.copies.tick();
        std::thread::yield_now();
    }
    let shelf =
        crate::drive_shelf::DriveShelf::new(script.clone(), env.clone(), Default::default());
    assert_eq!(grimoire_copy::look(&shelf).unwrap().found.len(), 1);
    backup.copies.agree(false).unwrap();
    fs::write(root.join(".grimoire/sync.json"), "{}").unwrap();
    backup.sync.script = Some(script);
    backup.sync.env = env;
    backup.status.google_connected = true;
    backup.forget = Default::default();
    crate::book_file::forget(&root, false).unwrap();
    until(&mut d, "the answer", |_| !forget::drive_has_the_past(&root));
    assert!(grimoire_copy::look(&shelf).unwrap().found.is_empty());
}

#[test]
fn the_longest_folder_name_can_be_typed_to_forget_or_delete() {
    use crate::app::overlays::forget::Forget;
    let mut d = Desk::open(book("forget-long", true), 120, 40);
    let name = "Lamp ".repeat(48) + "End";
    d.app.project.root = d.root.with_file_name(&name);
    d.app.overlay = Overlay::Forget(Forget::Ask {
        past: Default::default(),
        keep_drafts: false,
        typed: String::new(),
        top: Default::default(),
    });
    d.typed(&name);
    let Overlay::Forget(Forget::Ask { typed, .. }) = &d.app.overlay else {
        panic!("the box closed");
    };
    assert_eq!(*typed, name);
    d.app.overlay = Overlay::DeleteBook {
        root: d.app.project.root.clone(),
        yes: true,
        typed: String::new(),
        back: 0,
    };
    d.typed(&name);
    let Overlay::DeleteBook { typed, .. } = &d.app.overlay else {
        panic!("the box closed");
    };
    assert_eq!(*typed, name);
}
