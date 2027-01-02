//! The boxes that ask for a project's details, and what an export says.

use super::*;

/// What the project's settings file says.
fn settings(d: &Desk) -> String {
    fs::read_to_string(d.root.join("project.toml")).unwrap()
}

/// The last export has an editor's comments in it. It stays, and the box
/// says where.
#[test]
fn an_export_somebody_wrote_in_is_kept_and_the_box_says_so() {
    let mut d = export_desk("wrote-in", "She took the lamp.");
    d.typed("x");
    assert!(d.shows("Done.") && !d.shows("it's kept"), "{}", d.screen());
    let words = || -> Vec<PathBuf> {
        let mut all: Vec<_> = fs::read_dir(d.root.join("exports"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|f| f.extension().is_some_and(|x| x == "docx"))
            .collect();
        all.sort();
        all
    };
    let docx = words().remove(0);
    fs::write(&docx, "Cut the lamp.").unwrap();
    let before = words().len();
    d.key(KeyCode::Esc);
    d.app.open_export();
    d.term = Terminal::new(TestBackend::new(80, 24)).unwrap();
    d.typed("x");
    assert!(d.shows("it's kept"), "{}", d.rows().join("\n"));
    assert!(d.shows("(changed "), "{}", d.rows().join("\n"));
    let all: Vec<_> = fs::read_dir(d.root.join("exports"))
        .unwrap()
        .map(|e| fs::read(e.unwrap().path()).unwrap())
        .collect();
    assert_eq!(all.iter().filter(|b| *b == b"Cut the lamp.").count(), 1);
    assert_eq!(before, 1);
}

/// A long address and a third line about the agent have rows of their own:
/// they used to go when the box was saved.
#[test]
fn every_line_of_an_address_and_an_agent_is_kept() {
    let root = book("long-address", true);
    let file = root.join("project.toml");
    let mut text = fs::read_to_string(&file).unwrap();
    text.push_str(
        "\n[contact]\nlegal_name = \"Jane Q Smith\"\n\
         address = [\"Flat 4\", \"The Old Mill\", \"12 Weir Lane\", \"Little Haven\", \"Wales\"]\n\
         agent = [\"Sam Vane\", \"Vane & Co\", \"sam@example.com\"]\n",
    );
    fs::write(&file, text).unwrap();
    let mut d = Desk::open(root, 120, 40);
    d.app.open_author(None);
    d.draw();
    assert!(d.shows("Little Haven") && d.shows("sam@example.com"));
    // Byline, legal name, five lines and an empty one, and then the phone.
    d.keys(&[KeyCode::Down; 8]);
    d.typed("01234 567890");
    d.key(KeyCode::Esc);
    let c = Project::load(&d.root).unwrap().meta.contact;
    assert_eq!(c.address.len(), 5, "{:?}", c.address);
    assert_eq!(c.address[4], "Wales");
    assert_eq!(c.agent, ["Sam Vane", "Vane & Co", "sam@example.com"]);
    assert_eq!(c.phone, "01234 567890");
}

/// project.toml has a mistake in it, so nothing can be saved there. The box
/// stays, with everything in it; and nobody is shut in.
#[test]
fn a_box_that_cant_save_says_so_and_a_second_esc_leaves_it() {
    let mut d = export_desk("cant-save", "Words.");
    let broken = "title = \"The Lamplighters\nauthor = \"\"\n";
    fs::write(d.root.join("project.toml"), broken).unwrap();
    d.app.open_author(None);
    d.draw();
    d.typed("Jane");
    d.key(KeyCode::Esc);
    assert!(d.shows("AUTHOR DETAILS") && d.shows("Jane"));
    assert!(d.app.msg.contains("Esc again closes"), "{}", d.app.msg);
    // Something else is typed: that's one more try.
    d.typed("t");
    d.key(KeyCode::Esc);
    assert!(d.shows("Janet"));
    d.key(KeyCode::Esc);
    assert_eq!(d.app.overlay, Overlay::None);
    assert_eq!(settings(&d), broken, "left the way it was");
}

/// A box has one line for each thing: lines that are pasted become one, and
/// the words on both sides of a break stay apart.
#[test]
fn pasted_lines_stay_apart_in_a_box() {
    let mut d = export_desk("paste-lines", "Words.");
    d.app.open_author(None);
    dispatch_event(
        &mut d.app,
        Event::Paste("Jane\tQ\r\nSmith\n\n".into()),
        &mut d.armed,
    );
    d.draw();
    assert!(d.shows("Jane Q Smith"), "{}", d.rows().join("\n"));
    d.key(KeyCode::Esc);
    assert!(
        settings(&d).contains("author = \"Jane Q Smith\""),
        "{}",
        settings(&d)
    );
}

#[cfg(unix)]
#[test]
fn review_cleanup_releases_frame_keyboard_and_cursor() {
    let mut out = Vec::new();
    reset_terminal_modes(&mut out, true);
    let s = String::from_utf8(out).unwrap();
    for mode in ["\x1b[?2026l", "\x1b[<1u", "\x1b[?25h", "\x1b[?2004l"] {
        assert!(s.contains(mode), "missing {mode:?}");
    }
    let mut plain = Vec::new();
    reset_terminal_modes(&mut plain, false);
    assert!(!String::from_utf8(plain).unwrap().contains("\x1b[<1u"));
}

/// Opening the look or the author's details to read them changes nothing.
#[test]
fn a_look_into_the_boxes_leaves_the_settings_alone() {
    let mut d = export_desk("only-looking-boxes", "Words.");
    let was = settings(&d);
    d.app.open_author(None);
    d.keys(&[KeyCode::Down, KeyCode::Up, KeyCode::Esc]);
    assert_eq!(d.app.overlay, Overlay::None);
    d.app.open_look(None);
    d.keys(&[KeyCode::Down, KeyCode::Up, KeyCode::Esc]);
    assert_eq!(d.app.overlay, Overlay::None);
    assert_eq!(settings(&d), was);
}

fn box_desk() -> Desk {
    let root = grimoire_core::paths::home().join("Draft");
    fs::create_dir_all(&root).unwrap();
    project::scaffold(&root).unwrap();
    fs::create_dir_all(root.join(".grimoire")).unwrap();
    fs::write(root.join(".grimoire/progress.toml"), "").unwrap();
    let mut d = Desk::open(root, 120, 40);
    d.app.focus = Focus::Editor;
    d
}

#[test]
fn box_read_only_source_cannot_change_the_draft() {
    if !shelf_home("boxes::box_read_only_source_cannot_change_the_draft") {
        return;
    }
    let mut d = box_desk();
    let i = d.app.open.unwrap();
    d.app.project.nodes[i].read_only = true;
    let old = d.app.editor.text();
    d.app.open_source();
    if d.app.overlay == Overlay::Source {
        // A readable replacement on disk must not unlock the open viewer.
        d.app.paste("Ink. ");
        d.app.paste("More ink. ");
        d.key(KeyCode::Esc);
    }
    assert_eq!(d.app.editor.text(), old);
    assert!(d.app.project.nodes[i].read_only);
}

#[test]
fn box_source_keeps_a_newer_page() {
    if !shelf_home("boxes::box_source_keeps_a_newer_page") {
        return;
    }
    let mut d = box_desk();
    d.app.open_source();
    d.app.paste("*Unfinished");
    d.app.editor.follow("Newer.");
    d.app.page_follows_source();
    assert_eq!(d.app.editor.text(), "Newer.");
    assert!(d.app.clip.contains("Unfinished"));
}

#[test]
fn box_source_stays_with_the_original_scene() {
    if !shelf_home("boxes::box_source_stays_with_the_original_scene") {
        return;
    }
    let mut d = box_desk();
    let old = d.app.editor.text();
    d.app.open_source();
    d.app.paste("*Unfinished");
    let i = d.app.open.unwrap();
    d.app.project.nodes[i].path = d.root.join("other.md");
    d.app.page_follows_source();
    assert_eq!(d.app.editor.text(), old);
    assert!(d.app.clip.contains("Unfinished"));
}

#[test]
fn box_forget_undo_stays_empty_after_failed_reopen() {
    if !shelf_home("boxes::box_forget_undo_stays_empty_after_failed_reopen") {
        return;
    }
    let mut d = box_desk();
    d.typed("Earlier. ");
    let current = d.app.editor.text();
    let away = d.root.with_extension("away");
    fs::rename(&d.root, &away).unwrap();
    assert!(d.app.load_book(&d.root).is_err());
    d.app.forgetting = Some(crate::backup_service::spawn_work("finished", |_, _| Ok(())).unwrap());
    while d.app.forgetting.is_some() {
        d.app.tick_forget();
        std::thread::yield_now();
    }
    fs::rename(away, &d.root).unwrap();
    d.app.undo();
    assert_eq!(d.app.editor.text(), current);
}

#[test]
fn box_sessions_wait_for_a_save() {
    if !shelf_home("boxes::box_sessions_wait_for_a_save") {
        return;
    }
    let mut d = box_desk();
    d.typed("Pending. ");
    let path = d.app.project.nodes[d.app.open.unwrap()].path.clone();
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    d.app.overlay = Overlay::SessionsOff;
    d.key(KeyCode::Enter);
    assert!(!d.app.sessions_on, "{}", d.app.msg);
    assert!(d.app.msg.contains("saving paused"), "{}", d.app.msg);
    // With the save out of the way, the same key begins one.
    fs::remove_dir(&path).unwrap();
    fs::write(&path, "").unwrap();
    d.app.overlay = Overlay::SessionsOff;
    d.key(KeyCode::Enter);
    assert!(d.app.sessions_on, "{}", d.app.msg);
}

#[test]
fn box_discard_preserves_the_export_size() {
    if !shelf_home("boxes::box_discard_preserves_the_export_size") {
        return;
    }
    let mut d = box_desk();
    d.app.open_export();
    d.keys(&[KeyCode::Down, KeyCode::Down, KeyCode::Left]);
    let rows = export_rows(&d);
    go_to(&mut d, rows.paperback);
    d.key(KeyCode::Enter);
    fs::write(d.root.join("project.toml"), "[").unwrap();
    d.keys(&[KeyCode::Esc, KeyCode::Esc]);
    assert!(d.shows("◂ 5.5 × 8.5 in ▸"), "{}", d.screen());
}

#[test]
fn box_pdf_reply_belongs_to_the_waiting_export() {
    if !shelf_home("boxes::box_pdf_reply_belongs_to_the_waiting_export") {
        return;
    }
    let mut d = box_desk();
    let send = d.app.pending_test_pdf();
    d.app.open_export();
    let rows = export_rows(&d);
    go_to(&mut d, rows.button);
    d.key(KeyCode::Enter);
    let earlier = grimoire_core::pdf::Made {
        file: d.root.join("earlier.pdf"),
        kept: None,
    };
    send.send(("PDF", Ok(earlier))).unwrap();
    d.app.tick_pdf();
    let Overlay::Export {
        done: Some(lines), ..
    } = &d.app.overlay
    else {
        panic!()
    };
    assert!(lines.iter().any(|l| l.contains("last PDF")));
    assert!(!lines.iter().any(|l| l.contains("earlier.pdf")));
}

/// The PDF is ready while the writer reads the help.
#[test]
fn box_pdf_is_in_the_list_after_the_help() {
    if !shelf_home("boxes::box_pdf_is_in_the_list_after_the_help") {
        return;
    }
    let mut d = box_desk();
    let send = d.app.pending_test_pdf();
    d.app.open_export();
    let Overlay::Export { done, .. } = &mut d.app.overlay else {
        panic!()
    };
    *done = Some(vec!["… the PDF is being made by Typst".into()]);
    d.key(KeyCode::F(1));
    let made = grimoire_core::pdf::Made {
        file: d.root.join("the-lamp.pdf"),
        kept: None,
    };
    send.send(("PDF", Ok(made))).unwrap();
    d.app.tick_pdf();
    assert!(matches!(d.app.overlay, Overlay::Help { .. }));
    d.key(KeyCode::Esc);
    let Overlay::Export {
        done: Some(lines), ..
    } = &d.app.overlay
    else {
        panic!()
    };
    assert!(
        lines.iter().any(|l| l.contains("the-lamp.pdf")),
        "{lines:?}"
    );
    assert!(!lines.iter().any(|l| l.contains("being made")), "{lines:?}");
}

/// Somebody writes on the last PDF while the new one is being laid out. Theirs is
/// kept, and the box says where.
#[cfg(target_os = "linux")]
#[test]
fn box_pdf_names_the_one_it_kept_while_it_was_made() {
    use std::os::unix::fs::PermissionsExt as _;
    if std::env::var_os("WRITTEN_ON").is_none() {
        let home = tempfile::tempdir().unwrap();
        let bin = home.path().join("typst-fixture");
        fs::write(home.path().join("LiberationSerif-Regular.ttf"), []).unwrap();
        let script = r#"#!/bin/sh
for last do :; done
for word in "$WRITTEN_ON"/exports/*.docx; do echo written on > "${word%.docx}.pdf"; done
printf '%%PDF-new' > "$last"
"#;
        fs::write(&bin, script).unwrap();
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o700)).unwrap();
        let name = "ui_tests::boxes::box_pdf_names_the_one_it_kept_while_it_was_made";
        let run = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name])
            .env("HOME", home.path())
            .env("XDG_CONFIG_HOME", home.path().join(".config"))
            .env("XDG_DATA_HOME", home.path().join(".local/share"))
            .env("WRITTEN_ON", home.path().join("Draft"))
            .env("WROS_TYPST", bin)
            .env("WROS_MLA_FONT_DIR", home.path())
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&run.stdout);
        assert!(run.status.success() && said.contains("1 passed"), "{said}");
        return;
    }
    for mla in [false, true] {
        let _ = fs::remove_dir_all(grimoire_core::paths::home().join("Draft"));
        let mut d = box_desk();
        d.typed("The sea.");
        d.app.project.meta.export_profile = if mla { "mla-9" } else { "" }.into();
        d.app.project.meta.mla = grimoire_core::project::MlaDetails {
            name: "Casey Lane".into(),
            surname: "Lane".into(),
            instructor: "Professor Gray".into(),
            course: "Writing 201".into(),
            date: "22 November 2026".into(),
        };
        d.app.open_export();
        go_to(&mut d, 1);
        let ticked = |d: &Desk| d.screen().lines().any(|l| l.contains("[x] PDF"));
        if !ticked(&d) {
            d.key(KeyCode::Char(' '));
        }
        let rows = export_rows(&d);
        go_to(&mut d, rows.button);
        d.key(KeyCode::Enter);
        for _ in 0..200 {
            std::thread::sleep(std::time::Duration::from_millis(50));
            d.app.tick_pdf();
            if d.app.msg.contains("the PDF is ready") {
                break;
            }
        }
        let Overlay::Export {
            done: Some(lines), ..
        } = &d.app.overlay
        else {
            panic!("{}", d.screen())
        };
        let exports = d.root.join("exports");
        assert!(exports.is_dir(), "{mla} {lines:#?}");
        let exports = fs::read_dir(exports).unwrap().flatten();
        let mut theirs = exports.filter(|f| fs::read(f.path()).unwrap() == b"written on\n");
        let theirs = theirs.next().expect("theirs is kept").file_name();
        let theirs = theirs.to_str().unwrap();
        assert!(lines.iter().any(|l| l.contains(theirs)), "{mla} {lines:#?}");
        assert!(d.app.msg.contains(theirs), "{mla} {}", d.app.msg);
    }
}

#[test]
fn box_goal_after_cuts_uses_the_morning_total() {
    if !shelf_home("boxes::box_goal_after_cuts_uses_the_morning_total") {
        return;
    }
    let mut d = box_desk();
    d.app.productivity.config.include_footnotes = true;
    let morning = d.app.daily_progress().total + 100;
    d.app.baseline.total = morning;
    assert_eq!(d.app.daily_progress().written, -100);
    d.app.project.meta.finish_by = Some(chrono::Local::now().date_naive());
    d.app.run_action(palette::Action::Goals);
    d.typed(&(morning + 100).to_string());
    let Overlay::Goals { day, .. } = &d.app.overlay else {
        panic!()
    };
    assert_eq!(day, "100");
}

#[test]
fn a_finish_date_has_not_gone_by_when_words_were_cut_below_the_goal() {
    if !shelf_home("boxes::a_finish_date_has_not_gone_by_when_words_were_cut_below_the_goal") {
        return;
    }
    let mut d = box_desk();
    let now = d.app.daily_progress().total;
    d.app.baseline.total = now + 100;
    assert_eq!(d.app.daily_progress().written, -100);
    d.app.project.meta.target_words = now + 50;
    let by = chrono::Local::now().date_naive() + chrono::Duration::days(30);
    d.app.project.meta.finish_by = Some(by);
    d.app.overlay = Overlay::Progress;
    d.draw();
    assert!(d.shows("Your date"), "{}", d.screen());
    assert!(!d.shows("has gone by"), "{}", d.screen());
}

#[test]
fn a_note_without_its_last_other_name_keeps_only_its_words() {
    if !shelf_home("boxes::a_note_without_its_last_other_name_keeps_only_its_words") {
        return;
    }
    let mut d = box_desk();
    let path = d.root.join("characters/Reed.md");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, "---\naliases:\n  - Kae\n---\n\nShe rows.\n").unwrap();
    d.app.project = project::Project::load(&d.root).unwrap();
    let at = |p: &project::Project| p.nodes.iter().position(|n| n.path == path).unwrap();
    let i = at(&d.app.project);
    assert_eq!(d.app.project.nodes[i].body, "She rows.\n");
    d.app.project.nodes[i].set_meta_list("aliases", &[]);
    d.app.project.nodes[i].dirty = true;
    assert_eq!(d.app.project.save_dirty().saved, [i]);
    let again = project::Project::load(&d.root).unwrap();
    assert_eq!(again.nodes[at(&again)].body, "She rows.\n");
}

/// Obsidian leaves one when the last property goes, and so did WrOS.
#[test]
fn an_empty_block_of_keys_is_no_part_of_the_words() {
    if !shelf_home("boxes::an_empty_block_of_keys_is_no_part_of_the_words") {
        return;
    }
    let d = box_desk();
    let path = d.root.join("characters/Reed.md");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    for block in ["---\n---\n", "---\n\n---\n"] {
        fs::write(&path, format!("{block}\nShe rows.\n")).unwrap();
        let p = project::Project::load(&d.root).unwrap();
        let note = p.nodes.iter().find(|n| n.path == path).unwrap();
        assert_eq!(note.body, "She rows.\n", "{block:?}");
    }
}

#[test]
fn box_escape_keeps_the_completed_move() {
    if !shelf_home("boxes::box_escape_keeps_the_completed_move") {
        return;
    }
    let mut d = box_desk();
    let to = d.root.with_extension("new");
    fs::create_dir(&to).unwrap();
    project::scaffold(&to).unwrap();
    d.app.completed_move_for_test(to.clone());
    d.key(KeyCode::Esc);
    d.app.tick_book_file(std::time::Instant::now());
    assert_eq!(d.app.project.root, to);
}

#[test]
fn r2_box_author_lines() {
    if !shelf_home("boxes::r2_box_author_lines") {
        return;
    }
    let mut d = box_desk();
    let contact = &mut d.app.project.meta.contact;
    contact.address = vec!["Road".into(), String::new(), "Town".into()];
    contact.phone = " 123 ".into();
    let before = contact.clone();
    d.app.open_author(None);
    d.key(KeyCode::Esc);
    assert_eq!(d.app.project.meta.contact, before);
}

#[test]
fn r2_box_last_result() {
    if !shelf_home("boxes::r2_box_last_result") {
        return;
    }
    let mut d = box_desk();
    d.app.open_export();
    let Overlay::Export { done, .. } = &mut d.app.overlay else {
        panic!()
    };
    *done = Some((0..80).map(|n| format!("Result {n}")).collect());
    d.draw();
    d.key(KeyCode::End);
    assert!(d.shows("Result 79"));
}

#[test]
fn r2_box_incomplete_clear() {
    if !shelf_home("boxes::r2_box_incomplete_clear") {
        return;
    }
    let mut d = box_desk();
    let dir = d.root.join(".grimoire/book");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("forgot.json"),
        r#"{"number":1,"keep_drafts":true}"#,
    )
    .unwrap();
    d.app.incomplete_clear();
    assert!(grimoire_book::forget::drive_has_the_past(&d.root));
}

#[cfg(target_os = "linux")]
#[test]
fn r2_box_resize_pixels() {
    if !shelf_home("boxes::r2_box_resize_pixels") {
        return;
    }
    crate::display::exercise_popup(&mut box_desk().app, 1);
}

#[cfg(target_os = "linux")]
#[test]
fn r2_box_other_screen() {
    if !shelf_home("boxes::r2_box_other_screen") {
        return;
    }
    crate::display::exercise_popup(&mut box_desk().app, 2);
}

#[cfg(target_os = "linux")]
#[test]
fn r2_box_outgoing_key() {
    if !shelf_home("boxes::r2_box_outgoing_key") {
        return;
    }
    crate::display::exercise_popup(&mut box_desk().app, 3);
}

#[test]
fn r3_box_paste() {
    if !shelf_home("boxes::r3_box_paste") {
        return;
    }
    let mut d = box_desk();
    d.typed("Old words.");
    d.app.open_source();
    d.ctrl('a');
    d.app.paste("New words.");
    assert_eq!(d.app.editor.text().trim(), "New words.");
}

#[test]
fn r3_box_number() {
    if !shelf_home("boxes::r3_box_number") {
        return;
    }
    let mut d = box_desk();
    d.app.project.meta.ebook.series_number = Some(3.0);
    d.app.open_ebook(None);
    let Overlay::Ebook { fields, .. } = &mut d.app.overlay else {
        panic!()
    };
    fields[4] = ".".into();
    d.key(KeyCode::Esc);
    assert!(matches!(d.app.overlay, Overlay::Ebook { .. }));
    assert_eq!(d.app.project.meta.ebook.series_number, Some(3.0));
}

/// The settings say what they said, so there's nothing to save. The cover
/// still isn't in the project.
#[test]
fn a_cover_that_cant_come_is_named_when_nothing_else_changed() {
    if !shelf_home("boxes::a_cover_that_cant_come_is_named_when_nothing_else_changed") {
        return;
    }
    let mut d = box_desk();
    let dir = tempfile::tempdir().unwrap();
    let cover = dir.path().join("cover.png");
    fs::write(&cover, "no picture").unwrap();
    d.app.project.meta.ebook.cover = cover.to_string_lossy().into();
    d.app.open_ebook(None);
    d.key(KeyCode::Esc);
    assert_eq!(d.app.overlay, Overlay::None);
    assert!(d.app.msg.contains("isn't a JPEG or a PNG"), "{}", d.app.msg);
}

#[test]
fn r3_box_goal() {
    if !shelf_home("boxes::r3_box_goal") {
        return;
    }
    let mut d = box_desk();
    d.app.run_action(palette::Action::Goals);
    let Overlay::Goals { by, day, sel, .. } = &mut d.app.overlay else {
        panic!()
    };
    *by = "10 days".into();
    *day = "137".into();
    *sel = 1;
    d.key(KeyCode::Left);
    assert!(matches!(&d.app.overlay, Overlay::Goals { day, .. } if day == "137"));
}

#[test]
fn r3_box_session() {
    if !shelf_home("boxes::r3_box_session") {
        return;
    }
    let mut d = box_desk();
    use grimoire_core::sessions::{self, Change, ChangeKind};
    sessions::enable(&d.root).unwrap();
    let path = first_scene(&d.root);
    fs::remove_file(&path).unwrap();
    sessions::commit_session(&d.root, chrono::Local::now()).unwrap();
    let list = sessions::sessions(&d.root, 1).unwrap();
    let path = path.strip_prefix(&d.root).unwrap().to_owned();
    let hash = &list[0].hash;
    assert!(sessions::file_at(&d.root, hash, &path).unwrap().is_none());
    assert!(
        sessions::file_at(&d.root, &format!("{hash}^"), &path)
            .unwrap()
            .is_some()
    );
    // A modified entry promises both blobs. Simulate the selected blob going missing.
    let change = Change {
        title: "Missing".into(),
        path,
        kind: ChangeKind::Modified,
        words_before: 1,
        words_after: 2,
    };
    d.app.overlay = Overlay::Sessions {
        list,
        sel: 0,
        pending: None,
        backup: String::new(),
        changes: Some((0, vec![change], 0)),
    };
    d.key(KeyCode::Enter);
    assert!(matches!(d.app.overlay, Overlay::Sessions { .. }));
    assert!(d.app.msg.contains("couldn't read"));
}

#[test]
fn r3_box_chapters() {
    if !shelf_home("boxes::r3_box_chapters") {
        return;
    }
    let root = grimoire_core::paths::home().join("Hills");
    fs::create_dir_all(&root).unwrap();
    project::scaffold(&root).unwrap();
    let part = first_scene(&root)
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_owned();
    for i in 10..100 {
        let chapter = part.join(format!("{i}-Hill"));
        fs::create_dir_all(&chapter).unwrap();
        fs::write(chapter.join("01-Walk.md"), "Up.").unwrap();
    }
    let path = part.join("99-Hill/01-Walk.md");
    fs::write(&path, "Up. ".repeat(500)).unwrap();
    let mut d = Desk::open(root, 120, 40);
    d.app.open = d.app.project.nodes.iter().position(|n| n.path == path);
    assert!(d.app.open.is_some());
    d.app.overlay = Overlay::Progress;
    d.draw();
    assert!(d.shows("Each chapter"));
    let rows = d.rows();
    let heading = rows
        .iter()
        .position(|r| r.contains("Each chapter"))
        .unwrap();
    assert!(rows[heading + 2].contains('█'), "{}", d.screen());
}

#[cfg(target_os = "linux")]
#[test]
fn r3_box_last_screen() {
    if !shelf_home("boxes::r3_box_last_screen") {
        return;
    }
    let mut d = box_desk();
    crate::display::exercise_popup(&mut d.app, 4);
}

#[test]
fn a_number_shows_whole_in_its_field() {
    let mut d = Desk::open(book("whole-number", true), 120, 40);
    d.app.run_action(crate::palette::Action::Goals);
    d.typed("9999999");
    d.draw();
    assert!(d.shows(" 9,999,999█"), "{}", d.screen());
    d.key(KeyCode::Down);
    assert!(d.shows(" 9,999,999 "), "{}", d.screen());
    d.key(KeyCode::Esc);
    d.app.run_action(crate::palette::Action::Details);
    let Overlay::Details { target, .. } = &mut d.app.overlay else {
        panic!("{}", d.screen());
    };
    *target = "9,999,999".into();
    d.draw();
    assert!(d.shows(" 9,999,999 "), "{}", d.screen());
}

/// The box is narrower than its rows there, and nothing scrolls sideways.
#[test]
fn what_an_export_says_shows_whole_in_a_narrow_window() {
    let mut d = export_desk("narrow-made", "She took the lamp.");
    let Overlay::Export { done, .. } = &mut d.app.overlay else {
        panic!("{}", d.screen());
    };
    let words = "couldn't make the PDF: the lamp keeper waited on the shore with the ferry bell \
                 until the harbour lights came back over the water one by one";
    *done = Some(vec![words.into(), "✓ The-Lantern.docx  18 KB".into()]);
    for w in [120, 68, 50, 34] {
        d.resize(w, 30);
        for word in words.split(' ').chain(["18 KB"]) {
            assert!(d.shows(word), "{word} at {w}:\n{}", d.screen());
        }
    }
}

/// Typst that can't be read yet is on the page as it was typed.
#[test]
fn unfinished_source_loses_no_words() {
    let all = [
        "#text[keep these words",
        "#let a = (keep these words",
        "_keep these words",
    ];
    for (n, broken) in all.into_iter().enumerate() {
        let mut d = Desk::open(book(&format!("unfinished-source-{n}"), true), 120, 40);
        d.app.focus = Focus::Editor;
        d.app.open_source();
        d.app.paste(broken);
        d.key(KeyCode::Esc);
        assert_eq!(d.app.overlay, Overlay::None);
        let text = d.app.editor.text();
        assert!(text.contains(broken), "{text}");
    }
}

#[test]
fn r13_moving_explains_when_escape_is_too_late() {
    if !shelf_home("boxes::r13_moving_explains_when_escape_is_too_late") {
        return;
    }
    let mut d = box_desk();
    d.app.completed_move_for_test(d.root.with_extension("new"));
    d.resize(80, 24);
    assert!(d.shows("already finished"), "{}", d.screen());
    assert!(!d.shows("at any time"));
}

fn detached_at_exit(how: &str) {
    let mut d = box_desk();
    d.app.open_source();
    d.app.paste("*Unfinished");
    d.app.editor.follow("Newer.");
    let away = d.root.with_extension("away");
    match how {
        "window" => {
            d.app.prepare_sync_after_close();
        }
        "rescue" => {
            d.app.page_follows_source();
            assert!(d.app.rescue());
        }
        "away" => {
            fs::rename(&d.root, &away).unwrap();
            assert!(d.app.try_quit(), "{}", d.app.msg);
            fs::rename(away, &d.root).unwrap();
        }
        _ => assert!(d.app.try_quit(), "{}", d.app.msg),
    }
    assert_eq!(d.app.editor.text(), "Newer.");
    let p = project::Project::load(&d.root).unwrap();
    grimoire_core::recovery::away::bring_home(&p).unwrap();
    let items = grimoire_core::recovery::pending(&p);
    assert!(d.app.clip.contains("*Unfinished"));
    assert_eq!(items.iter().filter(|i| i.text == d.app.clip).count(), 1);
    assert!(!p.nodes.iter().any(|n| n.body.contains("*Unfinished")));
}

#[test]
fn r13_source_survives_window() {
    if shelf_home("boxes::r13_source_survives_window") {
        detached_at_exit("window");
    }
}

#[test]
fn r13_source_survives_quit() {
    if shelf_home("boxes::r13_source_survives_quit") {
        detached_at_exit("quit");
    }
}

#[test]
fn r13_source_survives_rescue() {
    if shelf_home("boxes::r13_source_survives_rescue") {
        detached_at_exit("rescue");
    }
}

#[test]
fn r13_source_survives_away() {
    if shelf_home("boxes::r13_source_survives_away") {
        detached_at_exit("away");
    }
}
