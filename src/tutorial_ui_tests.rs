use super::*;
use crate::{
    app::{backup::Finished, shell::Route, wros::Page},
    backup_service::{self, Status},
};

fn wait_system(desk: &mut Desk) {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while desk.app.deck.busy && std::time::Instant::now() < end {
        desk.app.tick_deck();
        std::thread::yield_now();
    }
    assert!(!desk.app.deck.busy);
    desk.draw();
}

/// Start lesson `id` the way the writer does: its page, then Enter.
fn launch(desk: &mut Desk, id: u8) {
    assert!(
        grimoire_core::tutorial::lessons()
            .iter()
            .any(|lesson| lesson.id == id),
        "lesson {id} is missing"
    );
    desk.app.overlay = Overlay::Deck(Page::Lesson { id });
    desk.draw();
    desk.key(KeyCode::Enter);
    assert_eq!(
        desk.app.deck.progress.active,
        Some(id),
        "lesson {id} did not start"
    );
}

fn done(desk: &Desk, id: u8) -> bool {
    desk.app.deck.progress.completed.contains(&id)
        && grimoire_core::tutorial::Store::load(&desk.root)
            .unwrap()
            .progress
            .completed
            .contains(&id)
}

/// A backup operation that has already finished with `result`.
fn finished_backup(desk: &mut Desk, kind: Finished, result: Result<Status, String>) {
    let backup = &mut desk.app.deck.shell.backup;
    backup.job = Some(backup_service::spawn_work("test", move |_, _| result).unwrap());
    backup.running = Some(kind);
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while desk.app.deck.shell.backup.job.is_some() && std::time::Instant::now() < end {
        desk.app.tick_deck();
        std::thread::yield_now();
    }
    desk.draw();
}

#[test]
fn backup_and_phone_lessons_complete_only_when_the_operation_finishes() {
    let mut desk = Desk::open(book("tutorial-backup-lessons", true), 100, 30);
    launch(&mut desk, 36);
    assert_eq!(desk.app.deck.shell.nav.current(), Route::Backups);
    finished_backup(
        &mut desk,
        Finished::Restore,
        Err("Drive unreachable".into()),
    );
    assert!(!done(&desk, 36), "a failed restore completed the lesson");
    // Another finished operation, such as linking, is not a restore.
    let linked = || Status {
        google_connected: true,
        ..Status::default()
    };
    finished_backup(&mut desk, Finished::LinkPhone, Ok(linked()));
    assert!(!done(&desk, 36));
    finished_backup(&mut desk, Finished::Restore, Ok(Status::default()));
    assert!(done(&desk, 36));

    launch(&mut desk, 41);
    assert_eq!(desk.app.deck.shell.nav.current(), Route::GoogleAccount);
    // The helper answered, but Drive is still not connected.
    finished_backup(&mut desk, Finished::LinkPhone, Ok(Status::default()));
    assert!(!done(&desk, 41));
    finished_backup(&mut desk, Finished::LinkPhone, Ok(linked()));
    assert!(done(&desk, 41));
}

#[test]
fn sync_lesson_completes_on_a_finished_sync_not_on_a_stopped_one() {
    use crate::sync_service::{Reply, Request as Sync};
    let mut desk = Desk::open(book("tutorial-sync-lesson", true), 100, 30);
    launch(&mut desk, 37);
    // Sync is turned on in Backups since the Synchronization page folded into it (#90).
    assert_eq!(desk.app.deck.shell.nav.current(), Route::Backups);
    let project = desk.root.to_string_lossy().into_owned();
    for (status, completes) in [("confirm", false), ("offline", false), ("synced", true)] {
        let sync = &mut desk.app.deck.shell.backup.sync;
        let reply = Reply {
            status: status.into(),
            ..Reply::default()
        };
        sync.job = Some(backup_service::spawn_work("test", move |_, _| Ok(reply)).unwrap());
        sync.running = Some(Sync::Sync {
            project: project.clone(),
            allow_deletes: false,
        });
        let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while desk.app.deck.shell.backup.sync.job.is_some() && std::time::Instant::now() < end {
            desk.app.tick_deck();
            std::thread::yield_now();
        }
        assert_eq!(done(&desk, 37), completes, "sync status {status}");
    }
}

#[test]
fn warm_screen_lesson_needs_a_kept_setting_not_a_cancelled_preview() {
    let mut desk = Desk::open(book("tutorial-warm-lesson", true), 100, 30);
    desk.app.deck.simulate();
    launch(&mut desk, 42);
    wait_system(&mut desk);
    assert_eq!(desk.app.deck.shell.nav.current(), Route::WarmScreen);
    desk.choose("Temperature: cooler +100 K");
    desk.choose("Preview choice");
    wait_system(&mut desk);
    assert_eq!(desk.app.deck.shell.nav.current(), Route::WarmPreview);
    desk.key(KeyCode::Esc);
    wait_system(&mut desk);
    assert!(!done(&desk, 42), "a cancelled preview completed the lesson");
    desk.choose("Preview choice");
    wait_system(&mut desk);
    desk.choose("Keep these display settings");
    wait_system(&mut desk);
    assert!(done(&desk, 42));
}

#[test]
fn wifi_lesson_completes_on_a_finished_scan() {
    let mut desk = Desk::open(book("tutorial-wifi-lesson", true), 100, 30);
    desk.app.deck.simulate();
    launch(&mut desk, 44);
    wait_system(&mut desk);
    assert_eq!(
        desk.app.deck.shell.nav.current(),
        Route::Panel(crate::app::shell::Panel::Network)
    );
    assert!(!done(&desk, 44), "opening the page completed the lesson");
    desk.choose("Scan Wi-Fi networks");
    wait_system(&mut desk);
    assert!(done(&desk, 44));
}

#[test]
fn go_back_lesson_needs_a_kept_version_on_the_go_back_screen() {
    let mut desk = Desk::open(book("tutorial-go-back-lesson", true), 100, 30);
    let mut sim = wros_sys::Simulated::laptop();
    sim.recovery.previous_version = Some("0.1.0~rc7".into());
    desk.app.deck.use_test_backend(Box::new(sim));
    launch(&mut desk, 43);
    wait_system(&mut desk);
    assert_eq!(
        desk.app.deck.shell.nav.current(),
        Route::Panel(crate::app::shell::Panel::Updates)
    );
    desk.app.refresh_recovery();
    wait_system(&mut desk);
    assert!(!done(&desk, 43));
    desk.choose("Go back to 0.1.0~rc7");
    assert_eq!(desk.app.deck.shell.nav.current(), Route::GoBackConfirm);
    assert!(done(&desk, 43));
    // Seeing the screen changes nothing: the default row stays on this version.
    desk.key(KeyCode::Enter);
    desk.app.refresh_recovery();
    wait_system(&mut desk);
    let kept = desk.app.deck.shell.recovery.as_ref().unwrap();
    assert_eq!(kept.previous_version.as_deref(), Some("0.1.0~rc7"));
}

#[test]
fn lock_lesson_completes_when_the_writer_unlocks() {
    let mut desk = Desk::open(book("tutorial-lock-lesson", true), 100, 30);
    launch(&mut desk, 45);
    assert_eq!(
        desk.app.deck.shell.nav.current(),
        Route::Panel(crate::app::shell::Panel::Power)
    );
    assert!(!done(&desk, 45));
    desk.app.on_unlocked(0);
    assert_eq!(
        desk.app.deck.shell.notices.latest(),
        Some("Writing session unlocked.")
    );
    assert!(done(&desk, 45));
}

#[test]
fn lid_lesson_needs_a_saved_choice() {
    let mut desk = Desk::open(book("tutorial-lid", true), 100, 30);
    desk.app.deck.lock_available = true;
    let blocked = desk.root.join("blocked");
    fs::write(&blocked, "not a directory").unwrap();
    desk.app.deck.lid_settings = Some(blocked.join("lid.json"));
    launch(&mut desk, 46);
    assert_eq!(
        desk.app.deck.shell.nav.current(),
        Route::Panel(crate::app::shell::Panel::Power)
    );
    desk.choose("When the lid closes:");
    assert!(!done(&desk, 46));
    let settings = desk.root.join("settings/lid.json");
    desk.app.deck.lid_settings = Some(settings.clone());
    desk.choose("When the lid closes:");
    assert_eq!(crate::lid::load(&settings), crate::lid::LidClose::Lock);
    assert!(done(&desk, 46));
}

#[test]
fn battery_lesson_needs_a_warning_during_discharge() {
    let mut desk = Desk::open(book("tutorial-battery", true), 100, 30);
    launch(&mut desk, 47);
    let now = std::time::Instant::now();
    for (percent, discharging) in [(20, false), (21, true)] {
        desk.app.power_event(
            false,
            crate::battery::Reading {
                percent: Some(percent),
                discharging,
                critical: false,
            },
            now,
        );
        assert!(!done(&desk, 47));
    }
    desk.app.power_event(
        false,
        crate::battery::Reading {
            percent: Some(20),
            discharging: true,
            critical: false,
        },
        now,
    );
    desk.draw();
    assert!(desk.shows("Plug in soon"));
    assert!(done(&desk, 47));
}

#[test]
fn drive_files_lesson_starts_at_the_real_account_page() {
    let mut desk = Desk::open(book("tutorial-drive-files", true), 100, 30);
    launch(&mut desk, 48);
    assert_eq!(desk.app.deck.shell.nav.current(), Route::GoogleAccount);
    finished_backup(
        &mut desk,
        Finished::LinkPhone,
        Ok(Status {
            google_connected: true,
            ..Status::default()
        }),
    );
    assert!(!done(&desk, 48), "linking Drive did not list a folder");
    desk.app.deck.shell.nav.open(Route::GoogleDrive);
    finished_backup(
        &mut desk,
        Finished::DriveList,
        Err("Drive unreachable".into()),
    );
    assert!(!done(&desk, 48));
    finished_backup(
        &mut desk,
        Finished::DriveList,
        Ok(Status {
            google_connected: true,
            drive_folder: "drive:".into(),
            ..Status::default()
        }),
    );
    assert!(desk.shows("This folder is empty."));
    assert!(done(&desk, 48));
}

#[test]
fn the_merge_lesson_uses_real_choices_on_a_disposable_sample() {
    let root = book("tutorial-merge", true);
    let scene = first_scene(&root);
    let before = fs::read(&scene).unwrap();
    fs::write(root.join(".wros-demo"), "WrOS safe tutorial project v1\n").unwrap();
    let mut desk = Desk::open(root, 100, 30);
    launch(&mut desk, 49);
    assert!(desk.shows("MERGE PRACTICE"));
    assert!(!done(&desk, 49));
    desk.key(KeyCode::Esc);
    assert!(!done(&desk, 49));
    assert_eq!(desk.app.overlay, Overlay::Deck(Page::Lesson { id: 49 }));
    desk.key(KeyCode::Enter);
    desk.key(KeyCode::Char('3'));
    assert!(done(&desk, 49));
    assert!(
        desk.app
            .msg
            .contains("Mara opened the gate. Mara locked the gate.")
    );
    assert_eq!(fs::read(&scene).unwrap(), before);
}

#[test]
fn start_screen_lesson_needs_a_saved_choice() {
    let mut desk = Desk::open(book("tutorial-start-screen", true), 100, 30);
    desk.app.deck.boot_settings_available = true;
    desk.app.deck.simulate();
    launch(&mut desk, 50);
    wait_system(&mut desk);
    assert_eq!(
        desk.app.deck.shell.nav.current(),
        Route::Panel(crate::app::shell::Panel::Display)
    );
    assert!(
        !done(&desk, 50),
        "reading the current choice completed the lesson"
    );
    let before = desk.app.deck.boot_status.as_ref().unwrap().enabled;
    desk.choose("Start screen:");
    wait_system(&mut desk);
    assert_ne!(desk.app.deck.boot_status.as_ref().unwrap().enabled, before);
    assert!(done(&desk, 50));
}

/// #11: the lessons no feature test completed yet, each by doing what its instructions say.
#[test]
fn the_remaining_lessons_complete_by_doing_what_they_teach() {
    // Lessons whose page opens the very thing they teach finish as they start.
    let start = |desk: &mut Desk, id: u8| {
        desk.app.overlay = Overlay::Deck(Page::Lesson { id });
        desk.draw();
        desk.key(KeyCode::Enter);
    };
    // Each lesson in its own safe demo book, as the tutorial's `d` makes it.
    let fresh = |tag: &str| {
        let root = std::env::temp_dir().join(format!(
            "grimoire-ui-tutorial-complete-{tag}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        grimoire_core::tutorial::create_demo(&root).unwrap();
        let mut desk = Desk::open(root, 100, 30);
        desk.app.deck.simulate();
        desk
    };

    // 1 · open the menu bar.
    let mut desk = fresh("menu-bar");
    start(&mut desk, 1);
    assert!(done(&desk, 1), "lesson 1");
    assert!(desk.menu_open(), "the menu bar is open");
    desk.key(KeyCode::Esc);
    assert_eq!(desk.app.overlay, Overlay::None);

    // 2 · preview a console layout, type in it, keep it.
    let mut desk = fresh("keyboard");
    start(&mut desk, 2);
    assert!(!done(&desk, 2));
    desk.key(KeyCode::Enter);
    wait_system(&mut desk);
    desk.typed("qwfp");
    desk.key(KeyCode::Enter);
    wait_system(&mut desk);
    assert!(done(&desk, 2), "lesson 2: {}", desk.app.deck.note);

    // 5 · the outline opens the other scene (the safe demo has two).
    let mut desk = fresh("scene");
    launch(&mut desk, 5);
    assert_eq!(desk.app.overlay, Overlay::None, "the outline is in front");
    let before = desk.app.open;
    let rows = desk.app.visible.len();
    for _ in 0..rows {
        desk.key(KeyCode::Down);
        let item = desk.app.visible[desk.app.sel];
        let node = &desk.app.project.nodes[item];
        if Some(item) != before
            && node.kind == grimoire_core::project::Kind::Scene
            && node.in_manuscript
        {
            desk.key(KeyCode::Enter);
            break;
        }
    }
    assert_ne!(
        desk.app.open, before,
        "overlay {:?} focus {:?} sel {:?} visible {:?}",
        desk.app.overlay, desk.app.focus, desk.app.sel, desk.app.visible
    );
    assert!(done(&desk, 5), "lesson 5");

    // 6 · the corkboard, then back without touching prose.
    let mut desk = fresh("cork");
    let text = desk.app.editor.text();
    start(&mut desk, 6);
    desk.key(KeyCode::Right);
    desk.key(KeyCode::Esc);
    assert!(done(&desk, 6), "lesson 6");
    assert_eq!(desk.app.editor.text(), text);

    // 7 · choose another saved workspace.
    let mut desk = fresh("workspace");
    start(&mut desk, 7);
    desk.key(KeyCode::Down);
    desk.key(KeyCode::Enter);
    assert!(done(&desk, 7), "lesson 7");

    // 8 · strict focus, and Ctrl-D back out.
    let mut desk = fresh("focus");
    start(&mut desk, 8);
    assert!(desk.app.focus_mode);
    desk.ctrl('d');
    assert!(!desk.app.focus_mode);
    assert!(done(&desk, 8), "lesson 8");

    // 9 · the outline shows and hides on its own (Find anything › outline).
    let mut desk = fresh("outline");
    start(&mut desk, 9);
    let shown = desk.app.deck.state.current().outline;
    desk.ctrl('k');
    desk.typed("toggle outline");
    desk.key(KeyCode::Enter);
    assert_ne!(desk.app.deck.state.current().outline, shown);
    assert!(done(&desk, 9), "lesson 9");

    // 10 · a Ctrl+Alt alias for a shortcut.
    let mut desk = fresh("shortcut");
    start(&mut desk, 10);
    assert!(!done(&desk, 10));
    desk.key(KeyCode::Enter);
    desk.press(KeyEvent::new(
        KeyCode::Char('j'),
        KeyModifiers::CONTROL | KeyModifiers::ALT,
    ));
    assert!(done(&desk, 10), "lesson 10: {}", desk.app.deck.note);

    // 17 · a saved goal change.
    let mut desk = fresh("goals");
    start(&mut desk, 17);
    let goals = (
        desk.app.project.meta.target_words,
        desk.app.project.meta.daily_target,
    );
    desk.typed("1234");
    desk.key(KeyCode::Enter);
    assert_ne!(
        (
            desk.app.project.meta.target_words,
            desk.app.project.meta.daily_target
        ),
        goals
    );
    assert!(done(&desk, 17), "lesson 17");

    // 19 · a running sprint.
    let mut desk = fresh("sprint");
    start(&mut desk, 19);
    desk.key(KeyCode::Enter);
    assert!(desk.app.sprint.is_some());
    assert!(done(&desk, 19), "lesson 19");

    // 33 · write, then open the scene's history from the outline (H).
    let mut desk = fresh("history");
    launch(&mut desk, 33);
    desk.typed("A changed opening line. ");
    for _ in 0..4 {
        if desk.app.focus == Focus::Tree {
            break;
        }
        desk.key(KeyCode::Tab);
    }
    if let Some(at) = desk
        .app
        .visible
        .iter()
        .position(|&i| Some(i) == desk.app.open)
    {
        desk.app.sel = at;
    }
    desk.key(KeyCode::Char('H'));
    assert!(
        matches!(desk.app.overlay, Overlay::History { .. }),
        "{}",
        desk.app.msg
    );
    assert!(done(&desk, 33), "lesson 33");

    // 38 · System settings, and 39 · the recovery manual, are what they open.
    let mut desk = fresh("system");
    start(&mut desk, 38);
    wait_system(&mut desk);
    assert!(done(&desk, 38), "lesson 38");
    let mut desk = fresh("recovery-help");
    start(&mut desk, 39);
    assert!(done(&desk, 39), "lesson 39");
    assert!(desk.shows("recovery") || desk.shows("Recovery"));
}

/// A book in its own new folder, so the demo books made beside it are this test's alone.
fn book_alone(tag: &str) -> PathBuf {
    let shelf = std::env::temp_dir().join(format!("grimoire-shelf-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&shelf);
    fs::create_dir_all(&shelf).unwrap();
    let root = shelf.join("Novel");
    fs::create_dir_all(&root).unwrap();
    grimoire_core::project::scaffold(&root).unwrap();
    fs::create_dir_all(root.join(".grimoire")).unwrap();
    fs::write(root.join(".grimoire/progress.toml"), "").unwrap();
    fs::canonicalize(&root).unwrap()
}

#[test]
fn d_opens_one_demo_book_names_it_and_keeps_lessons_done() {
    let novel = book_alone("demo-book");
    let shelf = novel.parent().unwrap().to_path_buf();
    let mut desk = Desk::open(novel.clone(), 80, 24);
    // A lesson done in the novel already.
    desk.app.deck.progress.completed.insert(2);
    desk.app.overlay = Overlay::Deck(Page::Tutorial { sel: 0 });
    desk.draw();
    let screen = |desk: &Desk| desk.rows().join("\n");
    assert!(
        desk.shows("d opens the safe demo project"),
        "{}",
        screen(&desk)
    );

    desk.key(KeyCode::Char('d'));
    let demo = shelf.join("Tutorial-1");
    assert_eq!(desk.app.project.root, demo);
    assert!(desk.shows("demo project Tutorial-1"), "{}", screen(&desk));
    assert!(
        desk.shows("Made and opened the demo project Tutorial-1"),
        "{}",
        screen(&desk)
    );
    assert!(
        desk.shows("1 / 50 completed"),
        "the lesson done carried over: {}",
        screen(&desk)
    );
    assert!(
        grimoire_core::tutorial::Store::load(&demo)
            .unwrap()
            .progress
            .completed
            .contains(&2)
    );

    // Again, inside the demo: no second book.
    desk.key(KeyCode::Char('d'));
    assert!(
        desk.shows("You're in the demo project Tutorial-1"),
        "{}",
        screen(&desk)
    );
    assert!(!shelf.join("Tutorial-2").exists());

    // From the novel again: the same demo book opens.
    assert!(desk.app.open_book(&novel));
    desk.app.overlay = Overlay::Deck(Page::Tutorial { sel: 0 });
    desk.draw();
    desk.key(KeyCode::Char('d'));
    assert_eq!(desk.app.project.root, demo);
    assert!(
        desk.shows("Opened the demo project Tutorial-1"),
        "{}",
        screen(&desk)
    );
    assert!(!shelf.join("Tutorial-2").exists());
    let _ = fs::remove_dir_all(&shelf);
}

#[test]
fn only_linked_drive_books_offer_import() {
    use crate::backup_service::DriveEntry;
    let novel = book_alone("drive-book");
    let shelf = novel.parent().unwrap().to_path_buf();
    let mut desk = Desk::open(novel, 100, 30);
    desk.app.open_settings();
    desk.app.deck.shell.nav.open(Route::GoogleDrive);
    let entry = |name: &str, is_dir: bool| DriveEntry {
        path: format!("drive:Novels/Salt/{name}"),
        name: name.into(),
        size: 0,
        modified: String::new(),
        is_dir,
        cached: false,
        local: String::new(),
        google_doc: false,
    };
    finished_backup(
        &mut desk,
        Finished::DriveList,
        Ok(Status {
            google_connected: true,
            drive_folder: "drive:Novels/Salt".into(),
            drive_entries: vec![entry("manuscript", true), entry("novel.toml", false)],
            ..Status::default()
        }),
    );
    assert!(
        desk.shows("Import this project…"),
        "{}",
        desk.rows().join("\n")
    );
    // A folder that is not a book does not offer it.
    finished_backup(
        &mut desk,
        Finished::DriveList,
        Ok(Status {
            google_connected: true,
            drive_folder: "drive:Novels".into(),
            drive_entries: vec![entry("Salt", true)],
            ..Status::default()
        }),
    );
    assert!(!desk.shows("Import this project…"));
    assert!(desk.shows("Copy this whole folder to this laptop"));

    // A stale book listing cannot offer Import after Google is unlinked.
    finished_backup(
        &mut desk,
        Finished::DriveList,
        Ok(Status {
            drive_folder: "drive:Novels/Salt".into(),
            drive_entries: vec![entry("manuscript", true)],
            ..Status::default()
        }),
    );
    assert!(!desk.shows("Import this project…"));
    assert!(desk.shows("Link Google Drive first"));
    let _ = fs::remove_dir_all(&shelf);
}
