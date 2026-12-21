//! Session 16 UI and CLI tests for WrOS library bundle export, inspect, and
//! isolated restore at 80x24.

use super::*;
use grimoire_brain::bounded_store::PagedBrain;
use grimoire_brain::library::{Edition, bibliography_for_work};
use grimoire_brain::model::{Builtin, Place};
use std::fs;
use std::time::{Duration, Instant};

fn setup_library_with_blobs(
    dir: &Path,
    include_missing_blob: bool,
) -> (PathBuf, PathBuf, String, Option<String>) {
    let library = dir.join("Commonplace");
    let cache = dir.join("cache");
    let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
    let day = chrono::Local::now().date_naive();
    let today = brain.ensure_today(day).unwrap();
    brain
        .create_note_with_text(
            Place {
                parent: Some(today),
                after: None,
            },
            "Restored alpha note",
        )
        .unwrap();

    let work1 = brain
        .create_work(
            Place {
                parent: Some(today),
                after: None,
            },
            Edition::new(
                bibliography_for_work(Builtin::Book, "Present Book", &[]),
                1_700_000_000,
            ),
        )
        .unwrap();
    let pdf1 = dir.join("present.pdf");
    fs::write(&pdf1, b"%PDF-1.4\npresent blob\n%%EOF\n").unwrap();
    let media1 = brain.attach_media(work1, &pdf1).unwrap();

    let missing_hash = if include_missing_blob {
        let work2 = brain
            .create_work(
                Place {
                    parent: Some(today),
                    after: None,
                },
                Edition::new(
                    bibliography_for_work(Builtin::Book, "Missing Book", &[]),
                    1_700_000_001,
                ),
            )
            .unwrap();
        let pdf2 = dir.join("missing.pdf");
        fs::write(&pdf2, b"%PDF-1.4\nmissing blob\n%%EOF\n").unwrap();
        let media2 = brain.attach_media(work2, &pdf2).unwrap();
        fs::remove_file(library.join("files").join(&media2.sha256)).unwrap();
        Some(media2.sha256)
    } else {
        None
    };

    (library, cache, media1.sha256, missing_hash)
}

fn copy_dir_recursive(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for entry in fs::read_dir(src).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        let target = dst.join(entry.file_name());
        if path.is_dir() {
            copy_dir_recursive(&path, &target);
        } else {
            fs::copy(&path, &target).unwrap();
        }
    }
}

fn wait_for_bundle_export(d: &mut Desk) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while d.app.bundle_export_running() {
        assert!(
            Instant::now() < deadline,
            "background WrOS bundle export did not finish in time"
        );
        d.app.tick_wros_bundle_export();
        std::thread::sleep(Duration::from_millis(10));
    }
    d.app.tick_wros_bundle_export();
}

#[test]
fn cli_restore_bundle_refuses_live_path_non_empty_require_blobs_tampered_and_missing_complete() {
    let dir = tempfile::tempdir().unwrap();
    let (library, _cache, _present, missing_hash) = setup_library_with_blobs(dir.path(), true);
    let missing_hash = missing_hash.unwrap();

    let bundle_dir = dir.path().join("exported-bundle");
    let report = crate::wros_cli_bundle::export_bundle_from(&library, &bundle_dir).unwrap();
    assert_eq!(report.missing_blobs.len(), 1);
    assert_eq!(report.missing_blobs[0].sha256, missing_hash);

    // 1. Refuse restoring into the live Commonplace path.
    assert!(
        crate::wros_cli_bundle::restore_bundle_with_live(&bundle_dir, &library, &library, false)
            .is_err()
    );

    // 2. Refuse any non-empty folder without touching its contents.
    let non_empty = dir.path().join("non-empty");
    fs::create_dir_all(&non_empty).unwrap();
    fs::write(non_empty.join("keep.txt"), "precious").unwrap();
    assert!(
        crate::wros_cli_bundle::restore_bundle_with_live(&bundle_dir, &non_empty, &library, false)
            .is_err()
    );
    assert_eq!(
        fs::read_to_string(non_empty.join("keep.txt")).unwrap(),
        "precious"
    );

    // 3. --require-blobs refuses a bundle with missing blobs and writes nothing.
    let req_dest = dir.path().join("require-blobs-dest");
    assert!(
        crate::wros_cli_bundle::restore_bundle_with_live(&bundle_dir, &req_dest, &library, true)
            .is_err()
    );
    assert!(!req_dest.exists());

    // 4. Tampered checksum is reported and writes nothing.
    let tampered = dir.path().join("tampered-bundle");
    copy_dir_recursive(&bundle_dir, &tampered);
    fs::write(tampered.join("manifest.sha256"), "0".repeat(64)).unwrap();
    let tampered_dest = dir.path().join("tampered-dest");
    assert!(
        crate::wros_cli_bundle::restore_bundle_with_live(
            &tampered,
            &tampered_dest,
            &library,
            false
        )
        .is_err()
    );
    assert!(!tampered_dest.exists());

    // 5. Missing COMPLETE marker is reported and writes nothing.
    let incomplete = dir.path().join("incomplete-bundle");
    copy_dir_recursive(&bundle_dir, &incomplete);
    fs::remove_file(incomplete.join("COMPLETE")).unwrap();
    let incomplete_dest = dir.path().join("incomplete-dest");
    assert!(
        crate::wros_cli_bundle::restore_bundle_with_live(
            &incomplete,
            &incomplete_dest,
            &library,
            false
        )
        .is_err()
    );
    assert!(!incomplete_dest.exists());
}

#[test]
fn cli_inspect_bundle_prints_conflicts_unresolved_missing_blobs_and_blockers_readonly() {
    let dir = tempfile::tempdir().unwrap();
    let (library, _cache, _present, missing_hash) = setup_library_with_blobs(dir.path(), true);
    let missing_hash = missing_hash.unwrap();

    let bundle_dir = dir.path().join("inspect-bundle");
    crate::wros_cli_bundle::export_bundle_from(&library, &bundle_dir).unwrap();

    let before: Vec<_> = fs::read_dir(&bundle_dir)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();

    let output = crate::wros_cli_bundle::format_inspect_bundle(&bundle_dir).unwrap();
    assert!(output.contains("Conflicts:"), "output:\n{output}");
    assert!(
        output.contains("Unresolved references:"),
        "output:\n{output}"
    );
    assert!(output.contains("Missing blobs:"), "output:\n{output}");
    assert!(output.contains(&missing_hash), "output:\n{output}");
    assert!(output.contains("Blockers:"), "output:\n{output}");

    let after: Vec<_> = fs::read_dir(&bundle_dir)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(before, after);
    assert!(!bundle_dir.join("live.sqlite").exists());
}

#[test]
fn cli_restore_bundle_then_outline_list_works_without_writing_cache_into_bundle_or_library() {
    let dir = tempfile::tempdir().unwrap();
    let (library, _cache, _present, _missing) = setup_library_with_blobs(dir.path(), false);

    let bundle_dir = dir.path().join("clean-bundle");
    crate::wros_cli_bundle::export_bundle_from(&library, &bundle_dir).unwrap();

    // Exercise a relative CLI destination without changing the process cwd.
    let relative_parent = tempfile::tempdir_in(".").unwrap();
    let relative = std::path::Path::new(".")
        .join(relative_parent.path().file_name().unwrap())
        .join("new");
    assert!(relative.is_relative());
    crate::wros_cli_bundle::restore_bundle_with_live(&bundle_dir, &relative, &library, true)
        .unwrap();
    assert!(relative.join("store").is_dir());

    let restored_dir = dir.path().join("restored-new-dir");
    crate::wros_cli_bundle::restore_bundle_with_live(&bundle_dir, &restored_dir, &library, true)
        .unwrap();

    // Neither the bundle nor the new library should receive a SQLite cache.
    assert!(!bundle_dir.join("live.sqlite").exists());
    assert!(!restored_dir.join("live.sqlite").exists());
    assert!(!restored_dir.join("store/live.sqlite").exists());

    // `grimoire wros outline list NEW_DIR` succeeds on the restored folder.
    crate::wros_cli::command(
        [
            "outline".to_owned(),
            "list".to_owned(),
            restored_dir.display().to_string(),
        ]
        .into_iter(),
    )
    .unwrap();
}

#[test]
fn file_menu_export_wros_library_runs_in_background_and_reports_counts() {
    let dir = tempfile::tempdir().unwrap();
    let (library, cache, _present, missing_hash) = setup_library_with_blobs(dir.path(), true);
    let missing_hash = missing_hash.unwrap();
    let copies_dir = dir.path().join("Copies");
    fs::create_dir_all(&copies_dir).unwrap();

    let mut d = Desk::open(book("bundle-file-menu", true), 80, 24);
    d.app.commonplace.set_paths(library, cache);
    d.app.commonplace.set_bundle_copies_dir_for_test(copies_dir);

    // Open File menu in Outline and choose "Export Commonplace…" › "WrOS library bundle".
    d.app
        .switch_desk_view(crate::app::outline::DeskView::Outline);
    d.key(KeyCode::Esc);
    d.key(KeyCode::Enter);
    for _ in 0..16 {
        if let Overlay::Bar { title, sel, .. } = d.app.overlay {
            let rows = d.app.bar_rows(title);
            if rows
                .get(sel)
                .is_some_and(|r| r.label == "Export Commonplace…")
            {
                break;
            }
        }
        d.key(KeyCode::Down);
    }
    d.key(KeyCode::Enter);
    d.key(KeyCode::Down);
    d.key(KeyCode::Enter);

    // Prompt opens pre-filled with Commonplace-bundle-YYYY-MM-DD.
    let today = chrono::Local::now()
        .date_naive()
        .format("%Y-%m-%d")
        .to_string();
    let expected_suffix = format!("Commonplace-bundle-{today}");
    assert!(
        matches!(&d.app.overlay, Overlay::ExportWrosLibrary { buf } if buf.ends_with(&expected_suffix)),
        "expected ExportWrosLibrary overlay with default name, got {:?}",
        d.app.overlay
    );

    // Accept the default destination and verify UI stays responsive immediately.
    d.key(KeyCode::Enter);
    assert!(matches!(d.app.overlay, Overlay::None));
    d.key(KeyCode::Down); // UI remains responsive while background thread runs.

    wait_for_bundle_export(&mut d);
    assert!(
        d.app.msg.contains("1 blob") && d.app.msg.contains("1 missing"),
        "msg: {}",
        d.app.msg
    );
    assert!(
        d.app.msg.contains(&missing_hash),
        "expected missing hash in completion message: {}",
        d.app.msg
    );
    assert!(
        dir.path()
            .join("Copies")
            .join(&expected_suffix)
            .join("COMPLETE")
            .is_file()
    );
}

#[test]
fn palette_export_wros_library_uses_dash_2_default_when_today_folder_exists() {
    let dir = tempfile::tempdir().unwrap();
    let (library, cache, _present, _missing) = setup_library_with_blobs(dir.path(), false);
    let copies_dir = dir.path().join("Copies");
    let today = chrono::Local::now()
        .date_naive()
        .format("%Y-%m-%d")
        .to_string();
    fs::create_dir_all(copies_dir.join(format!("Commonplace-bundle-{today}"))).unwrap();

    let mut d = Desk::open(book("bundle-palette", true), 80, 24);
    d.app.commonplace.set_paths(library, cache);
    d.app
        .commonplace
        .set_bundle_copies_dir_for_test(copies_dir.clone());

    // Open Ctrl-K and select Export WrOS library….
    d.press(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::CONTROL));
    d.typed("Export WrOS library");
    d.key(KeyCode::Enter);

    let expected_suffix = format!("Commonplace-bundle-{today}-2");
    assert!(
        matches!(&d.app.overlay, Overlay::ExportWrosLibrary { buf } if buf.ends_with(&expected_suffix)),
        "expected -2 suffix when today's folder exists, got {:?}",
        d.app.overlay
    );

    d.key(KeyCode::Enter);
    wait_for_bundle_export(&mut d);
    assert!(copies_dir.join(&expected_suffix).join("COMPLETE").is_file());
    assert!(
        d.app.msg.contains("1 blob") && d.app.msg.contains("0 missing"),
        "msg: {}",
        d.app.msg
    );
}

#[test]
fn export_wros_library_prompt_refuses_existing_and_live_library_paths() {
    let dir = tempfile::tempdir().unwrap();
    let (library, cache, _present, _missing) = setup_library_with_blobs(dir.path(), false);
    let existing = dir.path().join("already-exists");
    fs::create_dir_all(&existing).unwrap();
    fs::write(existing.join("keep.txt"), "untouched").unwrap();

    let mut d = Desk::open(book("bundle-refuse", true), 80, 24);
    d.app.commonplace.set_paths(library.clone(), cache);

    // Open with an existing path.
    d.app.overlay = Overlay::ExportWrosLibrary {
        buf: existing.display().to_string(),
    };
    d.key(KeyCode::Enter);
    assert!(matches!(d.app.overlay, Overlay::ExportWrosLibrary { .. }));
    assert_eq!(
        fs::read_to_string(existing.join("keep.txt")).unwrap(),
        "untouched"
    );

    // Try a destination inside the live library.
    let inside = library.join("sub-export");
    d.app.overlay = Overlay::ExportWrosLibrary {
        buf: inside.display().to_string(),
    };
    d.key(KeyCode::Enter);
    assert!(matches!(d.app.overlay, Overlay::ExportWrosLibrary { .. }));
    assert!(!inside.exists());
}
