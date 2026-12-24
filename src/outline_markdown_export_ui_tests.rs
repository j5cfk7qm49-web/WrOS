//! UI tests for Brain Markdown export (`File › Export Markdown…` and `Ctrl-K` ›
//! `Export Markdown…`) at 80x24.

use super::*;
use crate::app::outline::DeskView;
use grimoire_brain::graph::markdown::{INDEX_FILENAME, latest_markdown_export};
use std::time::{Duration, Instant};

struct ExportDesk {
    d: Desk,
    library: PathBuf,
    data: tempfile::TempDir,
}

fn export_desk(tag: &str, notes: &[&str]) -> ExportDesk {
    let data = tempfile::tempdir().unwrap();
    let library = data.path().join("Commonplace");
    let mut d = Desk::open(book(&format!("md-export-{tag}"), true), 80, 24);
    d.app
        .commonplace
        .set_paths(library.clone(), data.path().join("cache"));
    d.press(KeyEvent::new(KeyCode::Char('3'), KeyModifiers::SUPER));
    for note in notes {
        d.key(KeyCode::Char('n'));
        d.typed(note);
        d.key(KeyCode::Enter);
    }
    ExportDesk { d, library, data }
}

fn replace_prompt_with(d: &mut Desk, path: &Path) {
    // Select all and replace in the destination box.
    d.press(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL));
    d.key(KeyCode::Backspace);
    d.typed(&path.display().to_string());
    d.key(KeyCode::Enter);
}

fn wait_for_export(d: &mut Desk) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while d.app.commonplace.is_markdown_export_running() && Instant::now() < deadline {
        d.app.tick_deck();
        std::thread::sleep(Duration::from_millis(10));
    }
    d.app.tick_deck();
    assert!(
        !d.app.commonplace.is_markdown_export_running(),
        "export did not finish in time; msg={}",
        d.app.msg
    );
}

#[test]
fn file_menu_export_markdown_runs_and_reports_counts_at_80x24() {
    let mut env = export_desk("file-menu", &["First note", "Second note"]);
    let d = &mut env.d;

    d.menu(&["File", "Export Commonplace…"]);
    d.key(KeyCode::Enter);
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    assert!(
        d.shows(&format!("Commonplace-markdown-{today}")),
        "destination box should be pre-filled with default path:\n{}",
        d.rows().join("\n")
    );

    let dest = env.data.path().join("Copies").join("my-export");
    replace_prompt_with(d, &dest);
    wait_for_export(d);

    let published = latest_markdown_export(&dest)
        .expect("read LATEST.txt")
        .expect("LATEST.txt names the export");
    assert!(
        published.join(INDEX_FILENAME).is_file(),
        "INDEX.md should exist in {}",
        published.display()
    );
    assert!(
        d.app.msg.contains(&published.display().to_string()),
        "the status message names the folder that holds the files, got: {}",
        d.app.msg
    );
    assert!(
        d.app.msg.contains("Exported Markdown")
            && d.app.msg.contains("file")
            && d.app.msg.contains("item"),
        "expected completion counts in status message, got: {}",
        d.app.msg
    );
}

#[test]
fn ctrl_k_export_markdown_works_from_write_and_confirms_non_empty_folder() {
    let mut env = export_desk("ctrl-k-confirm", &["Write-view note"]);
    let d = &mut env.d;

    // Switch back to Write view.
    d.app.switch_desk_view(DeskView::Write);
    assert_eq!(d.app.desk_view, DeskView::Write);

    // A non-empty folder that is not an earlier export holds the writer's own
    // files: it is refused in the box, never offered for replacement.
    let own = env.data.path().join("Copies").join("my-files");
    fs::create_dir_all(&own).unwrap();
    let own_file = own.join("keep.txt");
    fs::write(&own_file, "do not clobber").unwrap();
    d.press(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::CONTROL));
    d.typed("Export Markdown");
    d.key(KeyCode::Enter);
    replace_prompt_with(d, &own);
    assert!(
        d.shows("not a Markdown export") && !d.shows("Replace existing folder?"),
        "a folder of the writer's own files must be refused:\n{}",
        d.rows().join("\n")
    );
    assert!(d.shows("Export Markdown to folder:"), "the box stays open");
    d.key(KeyCode::Esc);
    assert!(!d.app.commonplace.is_markdown_export_running());
    assert_eq!(fs::read_to_string(&own_file).unwrap(), "do not clobber");

    // An earlier export may be replaced, after asking.
    let dest = env.data.path().join("Copies").join("existing-export");
    d.press(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::CONTROL));
    d.typed("Export Markdown");
    d.key(KeyCode::Enter);
    replace_prompt_with(d, &dest);
    wait_for_export(d);
    let earlier = latest_markdown_export(&dest)
        .expect("read LATEST.txt")
        .expect("LATEST.txt names the export");
    assert!(earlier.join(INDEX_FILENAME).is_file(), "msg={}", d.app.msg);
    let stale = earlier.join("stale.md");
    fs::write(&stale, "from an earlier export").unwrap();

    d.press(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::CONTROL));
    d.typed("Export Markdown");
    d.key(KeyCode::Enter);
    replace_prompt_with(d, &dest);
    assert!(
        d.shows("Replace existing folder?"),
        "expected replace confirmation:\n{}",
        d.rows().join("\n")
    );
    assert!(stale.is_file(), "nothing is replaced before confirmation");

    // Esc cancels without replacing.
    d.key(KeyCode::Esc);
    assert!(stale.is_file(), "nothing is replaced after Esc");

    // Re-open via Ctrl-K and confirm replacement with Enter.
    d.press(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::CONTROL));
    d.typed("Export Markdown");
    d.key(KeyCode::Enter);
    replace_prompt_with(d, &dest);
    d.key(KeyCode::Enter);
    wait_for_export(d);

    let replaced = latest_markdown_export(&dest)
        .expect("read LATEST.txt")
        .expect("LATEST.txt names the new export");
    assert_ne!(replaced, earlier, "the new export is a new folder");
    assert!(replaced.join(INDEX_FILENAME).is_file(), "msg={}", d.app.msg);
    assert!(
        !stale.exists(),
        "confirmed replacement should replace the earlier export"
    );
}

#[test]
fn export_markdown_refuses_commonplace_and_open_project_paths() {
    let mut env = export_desk("refuse-paths", &["Protected note"]);
    let project_root = env.d.app.project.root.clone();
    let forbidden_paths = [
        env.library.clone(),
        env.library.join("store"),
        env.library.join("files"),
        env.data.path().to_path_buf(),
        project_root.clone(),
        project_root.join("manuscript"),
    ];

    for forbidden in forbidden_paths {
        let d = &mut env.d;
        d.menu(&["File", "Export Commonplace…"]);
        d.key(KeyCode::Enter);
        replace_prompt_with(d, &forbidden);
        assert!(
            !d.app.commonplace.is_markdown_export_running(),
            "must refuse forbidden path {}",
            forbidden.display()
        );
        assert!(
            d.app.msg.contains("Cannot export")
                || d.app.msg.contains("inside")
                || d.app.msg.contains("overlaps"),
            "expected refusal message for {}, got: {}",
            forbidden.display(),
            d.app.msg
        );
        // Close the prompt if it stayed open on error.
        d.key(KeyCode::Esc);
    }
}

#[test]
fn file_menu_shows_export_markdown_only_in_outline_read_and_study() {
    let mut env = export_desk("menu-visibility", &["Note"]);
    let d = &mut env.d;

    d.app.switch_desk_view(DeskView::Write);
    let write_rows = d.app.bar_rows(crate::palette::Title::File);
    assert!(
        !write_rows.iter().any(|r| r.label == "Export Commonplace…"),
        "Write File menu should not show Export Commonplace…"
    );

    for view in [DeskView::Outline, DeskView::Read, DeskView::Study] {
        d.app.switch_desk_view(view);
        let rows = d.app.bar_rows(crate::palette::Title::File);
        assert!(
            rows.iter().any(|r| r.label == "Export Commonplace…"),
            "{view:?} File menu should show Export Commonplace…"
        );
    }
}

#[test]
fn esc_cancels_active_markdown_export_and_preserves_prior_export() {
    let mut env = export_desk("esc-cancel", &["Original note"]);
    let copies = env.data.path().join("Copies");
    let dest = copies.join("cancel-export");

    // Complete an initial export first.
    {
        let d = &mut env.d;
        d.menu(&["File", "Export Commonplace…"]);
        d.key(KeyCode::Enter);
        replace_prompt_with(d, &dest);
        wait_for_export(d);
    }
    let latest_index = |dest: &std::path::Path| {
        let folder = latest_markdown_export(dest)
            .expect("read LATEST.txt")
            .expect("LATEST.txt names a complete export");
        fs::read_to_string(folder.join(INDEX_FILENAME)).unwrap()
    };
    let prior_index = latest_index(&dest);

    // Add a second note, start a second export, and immediately press Esc to cancel.
    {
        let d = &mut env.d;
        d.key(KeyCode::Char('n'));
        d.typed("Added note");
        d.key(KeyCode::Enter);

        d.menu(&["File", "Export Commonplace…"]);
        d.key(KeyCode::Enter);
        replace_prompt_with(d, &dest);
        // Confirm replacing the non-empty folder.
        d.key(KeyCode::Enter);
        // Cancel via Esc (if still running; small libraries may finish very quickly).
        if d.app.commonplace.is_markdown_export_running() {
            d.key(KeyCode::Esc);
        }
        wait_for_export(d);
    }

    // Whether cancelled mid-flight or already finished before Esc arrived,
    // destination must hold a complete export and no temp directories remain.
    let final_index = latest_index(&dest);
    assert!(
        final_index == prior_index || final_index.contains("Today"),
        "export must leave either the intact prior export or a complete replacement"
    );
    for folder in [&copies, &dest] {
        for entry in fs::read_dir(folder).unwrap() {
            let name = entry.unwrap().file_name().to_string_lossy().to_string();
            assert!(
                !name.contains(".staging-") && !name.contains(".previous-"),
                "no leftover temp folder: {name}"
            );
        }
    }
}

#[test]
fn a_dotted_path_to_an_earlier_export_still_asks_before_replacing_it() {
    let mut env = export_desk("dotted-confirm", &["Dotted note"]);
    let d = &mut env.d;
    let copies = env.data.path().join("Copies");
    let dest = copies.join("out");

    d.press(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::CONTROL));
    d.typed("Export Markdown");
    d.key(KeyCode::Enter);
    replace_prompt_with(d, &dest);
    wait_for_export(d);
    let earlier = latest_markdown_export(&dest)
        .expect("read LATEST.txt")
        .expect("LATEST.txt names the export");

    // The same folder, typed through a folder that does not exist.
    let dotted = copies.join("not-created").join("..").join("out");
    d.press(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::CONTROL));
    d.typed("Export Markdown");
    d.key(KeyCode::Enter);
    replace_prompt_with(d, &dotted);
    assert!(
        d.shows("Replace existing folder?"),
        "expected replace confirmation:\n{}",
        d.rows().join("\n")
    );
    d.key(KeyCode::Esc);
    assert!(!d.app.commonplace.is_markdown_export_running());
    assert_eq!(
        latest_markdown_export(&dest).expect("read LATEST.txt"),
        Some(earlier),
        "nothing is replaced without confirmation"
    );
}

#[test]
fn an_earlier_export_left_aside_by_an_interrupted_export_still_asks_before_replacing_it() {
    let mut env = export_desk("backup-confirm", &["Backup note"]);
    let d = &mut env.d;
    let copies = env.data.path().join("Copies");
    let dest = copies.join("out");

    d.press(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::CONTROL));
    d.typed("Export Markdown");
    d.key(KeyCode::Enter);
    replace_prompt_with(d, &dest);
    wait_for_export(d);

    // An older WrOS was interrupted while swapping the folder: the earlier
    // export sits beside the missing destination as a backup, which the next
    // export puts back before it publishes.
    let backup = copies.join(".out.previous-1");
    fs::rename(&dest, &backup).unwrap();
    let before = latest_markdown_export(&backup)
        .expect("read LATEST.txt")
        .expect("LATEST.txt names the export");

    d.press(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::CONTROL));
    d.typed("Export Markdown");
    d.key(KeyCode::Enter);
    replace_prompt_with(d, &dest);
    assert!(
        d.shows("Replace existing folder?"),
        "expected replace confirmation:\n{}",
        d.rows().join("\n")
    );
    d.key(KeyCode::Esc);
    assert!(!d.app.commonplace.is_markdown_export_running());
    assert_eq!(
        latest_markdown_export(&backup).expect("read LATEST.txt"),
        Some(before),
        "nothing is replaced without confirmation"
    );
}

/// 4941105817: agreeing to replace an earlier export replaces that export
/// only. One that another WrOS published there after the question was asked
/// is kept, and the writer is told why nothing was exported.
#[test]
fn an_export_published_after_the_replace_question_is_kept() {
    let mut env = export_desk("replace-race", &["Race note"]);
    let d = &mut env.d;
    let dest = env.data.path().join("Copies").join("out");

    d.press(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::CONTROL));
    d.typed("Export Markdown");
    d.key(KeyCode::Enter);
    replace_prompt_with(d, &dest);
    wait_for_export(d);

    d.press(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::CONTROL));
    d.typed("Export Markdown");
    d.key(KeyCode::Enter);
    replace_prompt_with(d, &dest);
    assert!(
        d.shows("Replace existing folder?"),
        "expected replace confirmation:\n{}",
        d.rows().join("\n")
    );

    // While the question is open, another WrOS publishes its own export.
    let theirs = dest.join("export-0005");
    fs::create_dir(&theirs).unwrap();
    fs::write(theirs.join(INDEX_FILENAME), b"theirs").unwrap();
    fs::write(dest.join("LATEST.txt"), b"export-0005\n").unwrap();

    d.key(KeyCode::Enter);
    wait_for_export(d);
    assert_eq!(
        latest_markdown_export(&dest).expect("read LATEST.txt"),
        Some(theirs.clone()),
        "msg={}",
        d.app.msg
    );
    assert_eq!(fs::read(theirs.join(INDEX_FILENAME)).unwrap(), b"theirs");
    assert!(
        d.app.msg.contains("Markdown export failed"),
        "msg={}",
        d.app.msg
    );
}

/// 4941728229: swapping the chosen folder for a different real folder whose
/// `LATEST.txt` says the same `export-0001` name is refused; the swapped-in
/// folder is kept and the screen asks again.
#[test]
fn r129_f4_swapped_folder_after_confirm_is_kept_and_asks_again() {
    let mut env = export_desk("swap-folder-race", &["Swap note"]);
    let d = &mut env.d;
    let dest = env.data.path().join("Copies").join("out");
    let other = env.data.path().join("Copies").join("other");

    // Export once to `dest` and once to `other` so both hold `export-0001`.
    for target in [&dest, &other] {
        d.press(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::CONTROL));
        d.typed("Export Markdown");
        d.key(KeyCode::Enter);
        replace_prompt_with(d, target);
        wait_for_export(d);
    }
    let other_marker = other.join("export-0001").join("other-only.txt");
    fs::write(&other_marker, b"keep other").unwrap();

    // Open confirm prompt for `dest`.
    d.press(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::CONTROL));
    d.typed("Export Markdown");
    d.key(KeyCode::Enter);
    replace_prompt_with(d, &dest);
    assert!(
        d.shows("Replace existing folder?"),
        "expected replace confirmation:\n{}",
        d.rows().join("\n")
    );

    // Swap `other` into `dest`'s path while the confirmation is open.
    let aside = env.data.path().join("Copies").join("out-aside");
    fs::rename(&dest, &aside).unwrap();
    fs::rename(&other, &dest).unwrap();

    // Confirming must fail, leave `other` intact, and ask again.
    d.key(KeyCode::Enter);
    wait_for_export(d);
    d.draw();
    assert!(
        d.app.msg.contains("Markdown export failed"),
        "msg={}",
        d.app.msg
    );
    assert_eq!(
        fs::read(dest.join("export-0001").join("other-only.txt")).unwrap(),
        b"keep other"
    );
    assert!(
        d.shows("Replace existing folder?"),
        "expected screen to ask again after folder swap:\n{}",
        d.rows().join("\n")
    );
}

/// 4941105817: when another WrOS publishes into a folder after the writer
/// chose it (even in the no-confirmation case), the newcomer is kept and the
/// screen asks again.
#[test]
fn r129_f5_no_confirm_export_keeps_newcomer_and_asks_again() {
    let mut env = export_desk("no-confirm-race", &["No-confirm note"]);
    let d = &mut env.d;
    let dest = env.data.path().join("Copies").join("fresh-out");

    // Pre-create a valid WrOS export in a separate folder to move into `dest`
    // once we've tested the single-inspection consent path.
    let newcomer = env.data.path().join("Copies").join("newcomer");
    d.press(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::CONTROL));
    d.typed("Export Markdown");
    d.key(KeyCode::Enter);
    replace_prompt_with(d, &newcomer);
    wait_for_export(d);
    fs::write(newcomer.join("export-0001").join("newcomer.txt"), b"theirs").unwrap();

    // Inspect `dest` while missing: Ready(ExpectedFolder::Missing).
    let check = grimoire_brain::graph::markdown::inspect_export_destination(&dest).unwrap();
    let grimoire_brain::graph::markdown::DestinationCheck::Ready(consent) = check else {
        panic!("expected Ready for missing folder");
    };
    assert_eq!(
        consent.folder,
        grimoire_brain::graph::markdown::ExpectedFolder::Missing
    );

    // Move the newcomer into `dest` before the export runs.
    fs::rename(&newcomer, &dest).unwrap();

    // Open a second WrOS library and attempt to publish with the stale Missing
    // consent recorded before the newcomer arrived.
    let mut brain = grimoire_brain::bounded_store::PagedBrain::open_library(
        &env.data.path().join("OtherCommonplace"),
        &env.data.path().join("cache-second"),
    )
    .unwrap();
    let options = grimoire_brain::graph::markdown::ExportOptions {
        consent: Some(consent),
        ..Default::default()
    };
    let prepared = brain.prepare_markdown_export(&dest, &options, &[]).unwrap();
    let err = prepared
        .run(&grimoire_brain::graph::query::CancelHandle::default())
        .expect_err("newcomer must not be replaced");
    assert!(err.is_replaced_after_choice(), "got {err}");
    assert_eq!(
        fs::read(dest.join("export-0001").join("newcomer.txt")).unwrap(),
        b"theirs"
    );
}
