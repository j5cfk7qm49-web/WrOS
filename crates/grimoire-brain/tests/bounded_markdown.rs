#![cfg(feature = "runtime")]
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::fs;
use std::path::Path;

use grimoire_brain::bounded_store::PagedBrain;
use grimoire_brain::graph::items::PlacementId;
use grimoire_brain::graph::markdown::{
    ExportError, ExportOptions, INDEX_FILENAME, LATEST_FILENAME, UNFILED_FILENAME, anchor_id,
    latest_markdown_export,
};
use grimoire_brain::graph::query::CancelHandle;
use grimoire_brain::library::Edition;
use grimoire_brain::loro_store::PagedLoroStore;
use grimoire_brain::model::{NodeId, Place};
use grimoire_brain::pdf_reference::{
    PdfSourceDisplay, PdfSourceReference, PdfSourceTarget, RECORD_VERSION,
};
use grimoire_brain::schema::SavedQuery;
use serde_json::json;
use tempfile::TempDir;

fn open_test_library() -> (TempDir, PagedBrain) {
    let dir = TempDir::new().expect("temp dir");
    let library = dir.path().join("Commonplace");
    let cache = dir.path().join("cache");
    let brain = PagedBrain::open_library(&library, &cache).expect("open library");
    (dir, brain)
}

fn read_all_markdown(dir: &Path) -> String {
    let mut combined = String::new();
    let mut entries: Vec<_> = fs::read_dir(dir)
        .expect("read export dir")
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("md"))
        .collect();
    entries.sort();
    for path in entries {
        combined.push_str(&format!("\n=== {} ===\n", path.display()));
        combined.push_str(&fs::read_to_string(&path).expect("read md"));
    }
    combined
}

#[test]
fn export_markdown_covers_shared_blocks_cycles_unfiled_pdf_capture_and_deleted_target() {
    let (dir, mut brain) = open_test_library();

    // Two root pages.
    let research = brain
        .create_note_with_text(Place::default(), "Research")
        .expect("create research");
    let archive = brain
        .create_note_with_text(Place::default(), "Archive")
        .expect("create archive");

    // Shared block placed under both Research and Archive.
    let shared = brain
        .create_note_with_text(
            Place {
                parent: Some(research),
                after: None,
            },
            "Shared block",
        )
        .expect("create shared");
    let _shared_child = brain
        .create_note_with_text(
            Place {
                parent: Some(shared),
                after: None,
            },
            "Child inside shared block",
        )
        .expect("create shared child");
    brain
        .place_existing(shared, Some(archive), None)
        .expect("place shared under archive");

    // Cyclic plain links (cycle_a <-> cycle_b).
    let cycle_a = brain
        .create_note_with_text(
            Place {
                parent: Some(research),
                after: None,
            },
            "Cycle alpha",
        )
        .expect("create cycle_a");
    let cycle_b = brain
        .create_note_with_text(
            Place {
                parent: Some(research),
                after: None,
            },
            "Cycle beta",
        )
        .expect("create cycle_b");
    brain.set_link(cycle_a, cycle_b, true).expect("link a -> b");
    brain.set_link(cycle_b, cycle_a, true).expect("link b -> a");

    // Tag + saved query on Research.
    let tag_page = brain
        .create_note_with_text(Place::default(), "Ecology")
        .expect("create tag page");
    brain.set_tag(cycle_a, tag_page, true).expect("tag cycle_a");
    brain
        .set_search(research, Some(SavedQuery::Text("marsh".to_owned())))
        .expect("set saved search");

    // Unfiled item (remove its only placement).
    let unfiled = brain
        .create_note_with_text(
            Place {
                parent: Some(archive),
                after: None,
            },
            "Loose stray thought",
        )
        .expect("create unfiled candidate");
    brain
        .remove_placement(PlacementId::Legacy(unfiled))
        .expect("remove only placement to make unfiled");

    // Library work + edition + PDF capture with quote and page label.
    let bib = json!({
        "type": "book",
        "title": "Field Notes on Tidal Marshes",
        "author": [{"family": "Mercer", "given": "R."}],
        "issued": {"date-parts": [[2024]]},
        "edition": "2nd ed."
    })
    .as_object()
    .expect("json object")
    .clone();
    let edition = Edition::new(bib, 1_700_000_000);
    let edition_key = brain
        .create_work(Place::default(), edition)
        .expect("create work");
    let pdf_ref = PdfSourceReference {
        version: RECORD_VERSION,
        target: PdfSourceTarget {
            edition: edition_key,
            media_sha256: "a".repeat(64),
            page_index: 41,
        },
        display: PdfSourceDisplay {
            title: "Field Notes on Tidal Marshes".to_owned(),
            credits: "R. Mercer".to_owned(),
            page_label: Some("42".to_owned()),
            page_count: Some(210),
            quote: Some("Spartina roots hold the upper bank together.".to_owned()),
        },
        anchor: None,
    };
    let _capture = brain
        .save_pdf_capture(
            Place {
                parent: Some(research),
                after: None,
            },
            "Check this claim against the 2021 survey.",
            &pdf_ref,
        )
        .expect("save pdf capture");

    // Deleted link target: link from cycle_a -> doomed, then delete doomed.
    let doomed = brain
        .create_note_with_text(
            Place {
                parent: Some(archive),
                after: None,
            },
            "Retired draft title",
        )
        .expect("create doomed");
    brain
        .set_link(cycle_a, doomed, true)
        .expect("link to doomed");
    brain.delete_note(doomed).expect("delete doomed");

    let dest = dir.path().join("Copies").join("Commonplace-markdown-test");
    let cancel = CancelHandle::default();
    let report = brain
        .export_markdown(&dest, &ExportOptions::default(), &cancel)
        .expect("export markdown");

    let published = latest_markdown_export(&dest)
        .expect("read LATEST.txt")
        .expect("LATEST.txt names the export");
    assert_eq!(
        published, report.published_dir,
        "report names the published folder"
    );
    assert!(published.join(INDEX_FILENAME).is_file(), "INDEX.md written");
    assert!(
        published.join(UNFILED_FILENAME).is_file(),
        "unfiled.md written"
    );
    assert!(
        report.canonical_items >= 7,
        "expected canonical items, got {}",
        report.canonical_items
    );
    assert!(
        report.shared_references >= 1,
        "expected shared reference, got {}",
        report.shared_references
    );
    assert!(
        report.unfiled_items >= 1,
        "expected unfiled item, got {}",
        report.unfiled_items
    );
    assert!(
        report.unresolved_targets >= 1,
        "expected unresolved deleted target, got {}",
        report.unresolved_targets
    );

    let all_md = read_all_markdown(&published);
    // Stable anchor for shared block appears once canonically.
    let shared_anchor = format!("<a id=\"{}\"></a>", anchor_id(shared));
    assert_eq!(
        all_md.matches(&shared_anchor).count(),
        1,
        "shared block should have one canonical anchor"
    );
    assert!(
        all_md.contains("Child inside shared block"),
        "shared block child rendered"
    );
    assert!(
        all_md.contains("Loose stray thought"),
        "unfiled item rendered"
    );
    assert!(
        all_md.contains("Tag: Ecology"),
        "tag from ExportSupplement rendered"
    );
    assert!(
        all_md.contains("Source:")
            && all_md.contains("Mercer")
            && all_md.contains("Field Notes on Tidal Marshes")
            && all_md.contains("2024")
            && all_md.contains("2nd ed."),
        "PDF capture citation rendered via SourceCitation::from_edition:\n{all_md}"
    );
    assert!(
        all_md.contains("> Spartina roots hold the upper bank together."),
        "PDF capture quote rendered"
    );
    assert!(
        all_md.contains("Retired draft title"),
        "deleted target last-known title rendered"
    );
    assert!(all_md.contains("marsh"), "saved query rendered");
}

#[test]
fn export_markdown_refuses_live_library_store_files_and_ancestors() {
    let (dir, mut brain) = open_test_library();
    let library = dir.path().join("Commonplace");
    let cancel = CancelHandle::default();

    for forbidden in [
        library.clone(),
        library.join("store"),
        library.join("store").join("nested"),
        library.join("files"),
        library.join("files").join("sub"),
        library.join("readable"),
        dir.path().to_path_buf(),
    ] {
        let err = brain
            .export_markdown(&forbidden, &ExportOptions::default(), &cancel)
            .expect_err(&format!(
                "expected forbidden destination {} to be refused",
                forbidden.display()
            ));
        assert!(
            matches!(err, ExportError::InvalidDestination(_)),
            "expected InvalidDestination for {}, got {err:?}",
            forbidden.display()
        );
    }
}

#[test]
fn export_markdown_cancellation_preserves_prior_export_and_leaves_no_staging_dirs() {
    let (dir, mut brain) = open_test_library();
    let _page = brain
        .create_note_with_text(Place::default(), "First edition page")
        .expect("create page");

    let copies = dir.path().join("Copies");
    let dest = copies.join("Commonplace-markdown-2026-12-14");

    let ok_cancel = CancelHandle::default();
    let first = brain
        .export_markdown(&dest, &ExportOptions::default(), &ok_cancel)
        .expect("initial export");
    let prior_index =
        fs::read_to_string(first.published_dir.join(INDEX_FILENAME)).expect("prior index");
    let prior_latest = fs::read_to_string(dest.join(LATEST_FILENAME)).expect("prior LATEST");

    let _second = brain
        .create_note_with_text(Place::default(), "Second edition page")
        .expect("create second page");

    let cancelled = CancelHandle::default();
    cancelled.cancel();
    let err = brain
        .export_markdown(&dest, &ExportOptions::default(), &cancelled)
        .expect_err("cancelled export must fail");
    assert!(matches!(err, ExportError::Cancelled));

    assert_eq!(
        fs::read_to_string(dest.join(LATEST_FILENAME)).expect("LATEST intact"),
        prior_latest,
        "a cancelled export leaves LATEST.txt naming the prior export"
    );
    let still_latest = latest_markdown_export(&dest)
        .expect("read LATEST.txt")
        .expect("prior export still named");
    assert_eq!(
        fs::read_to_string(still_latest.join(INDEX_FILENAME)).expect("prior index intact"),
        prior_index
    );

    for folder in [&copies, &dest] {
        for entry in fs::read_dir(folder).expect("read folder") {
            let name = entry
                .expect("entry")
                .file_name()
                .to_string_lossy()
                .to_string();
            assert!(
                !name.contains(".staging-") && !name.contains(".previous-"),
                "unexpected leftover temp dir: {name}"
            );
        }
    }
}

#[test]
fn a_stop_mid_export_leaves_the_prior_export_named_and_the_next_export_cleans_up() {
    let (dir, mut brain) = open_test_library();
    let page = brain
        .create_note_with_text(Place::default(), "Keep me safe")
        .expect("create page");
    assert!(matches!(page, NodeId::Note(_)));

    let copies = dir.path().join("Copies");
    let dest = copies.join("Commonplace-markdown-2026-12-14");
    let cancel = CancelHandle::default();
    let first = brain
        .export_markdown(&dest, &ExportOptions::default(), &cancel)
        .expect("initial export");
    let original_index =
        fs::read_to_string(first.published_dir.join(INDEX_FILENAME)).expect("original index");

    // Simulate a stop after a later export staged its files and wrote its
    // temporary LATEST file, but before it renamed either into place.
    let staging = dest.join(".staging-4294967294-1");
    fs::create_dir(&staging).expect("simulate staging folder");
    fs::write(
        staging.join(".wros-markdown-export-folder"),
        b"exporter folder",
    )
    .expect("simulate exporter staging folder marker");
    fs::write(staging.join(INDEX_FILENAME), "half-written").expect("simulate staged file");
    let owned_latest_tmp = staging.join(".wros-latest.tmp-4294967294-1");
    fs::write(&owned_latest_tmp, "export-9999\n").expect("simulate owned temporary LATEST");
    let loose_latest_tmp = dest.join("LATEST.txt.tmp-4294967294-1");
    fs::write(&loose_latest_tmp, "export-9999\n").expect("simulate loose LATEST.txt.tmp");

    let named = latest_markdown_export(&dest)
        .expect("read LATEST.txt")
        .expect("prior export still named");
    assert_eq!(named, first.published_dir);
    assert_eq!(
        fs::read_to_string(named.join(INDEX_FILENAME)).expect("prior index intact"),
        original_index
    );

    let second = brain
        .export_markdown(&dest, &ExportOptions::default(), &cancel)
        .expect("next export");
    assert_ne!(second.published_dir, first.published_dir);
    assert!(
        !staging.exists(),
        "the next export removes the stale staging folder and its owned temp pointer"
    );
    assert!(
        loose_latest_tmp.is_file(),
        "loose top-level LATEST.txt.tmp-* files are left alone"
    );
    assert_eq!(
        latest_markdown_export(&dest).expect("read LATEST.txt"),
        Some(second.published_dir)
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_swapped_parent_folder_does_not_redirect_a_prepared_export() {
    let (dir, mut brain) = open_test_library();
    brain
        .create_note_with_text(Place::default(), "Stay where I was sent")
        .expect("create page");

    let chosen_parent = dir.path().join("Copies");
    fs::create_dir(&chosen_parent).expect("create Copies");
    let dest = chosen_parent.join("out");
    let prepared = brain
        .prepare_markdown_export(&dest, &ExportOptions::default(), &[])
        .expect("prepare export");

    // After the folder was checked, another process moves the checked parent
    // away and puts a link to somewhere else in its place.
    let elsewhere = dir.path().join("elsewhere");
    fs::create_dir(&elsewhere).expect("create elsewhere");
    let moved = dir.path().join("Copies-moved");
    fs::rename(&chosen_parent, &moved).expect("move checked parent");
    std::os::unix::fs::symlink(&elsewhere, &chosen_parent).expect("link in its place");

    let report = prepared.run(&CancelHandle::default()).expect("export runs");

    assert!(
        !elsewhere.join("out").exists(),
        "the export must not follow the swapped-in link"
    );
    let written = latest_markdown_export(&moved.join("out"))
        .expect("read LATEST.txt")
        .expect("the export landed in the checked folder");
    assert!(written.join(INDEX_FILENAME).is_file());
    assert_eq!(
        report.published_dir,
        fs::canonicalize(&written).expect("resolve the written export"),
        "the report names where the export landed, not the old name"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_link_made_in_place_of_a_missing_parent_does_not_redirect_a_prepared_export() {
    let (dir, mut brain) = open_test_library();
    brain
        .create_note_with_text(Place::default(), "Stay where I was sent")
        .expect("create page");

    let copies = dir.path().join("Copies");
    fs::create_dir(&copies).expect("create Copies");
    let missing = copies.join("missing");
    let dest = missing.join("out");
    let prepared = brain
        .prepare_markdown_export(&dest, &ExportOptions::default(), &[])
        .expect("prepare export");

    // After the check, another process makes the missing parent a link.
    let elsewhere = dir.path().join("elsewhere");
    fs::create_dir(&elsewhere).expect("create elsewhere");
    std::os::unix::fs::symlink(&elsewhere, &missing).expect("link the missing parent");

    let result = prepared.run(&CancelHandle::default());
    assert!(
        !elsewhere.join("out").exists(),
        "the export must not follow a link made after the check"
    );
    assert!(
        matches!(result, Err(ExportError::InvalidDestination(_))),
        "the export stops at the link, got {result:?}"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_prepared_export_creates_missing_parent_folders() {
    let (dir, mut brain) = open_test_library();
    brain
        .create_note_with_text(Place::default(), "New folders please")
        .expect("create page");
    let dest = dir.path().join("Copies").join("a").join("b").join("out");
    let report = brain
        .export_markdown(&dest, &ExportOptions::default(), &CancelHandle::default())
        .expect("export");
    let written = latest_markdown_export(&dest)
        .expect("read LATEST.txt")
        .expect("export written");
    assert_eq!(report.published_dir, written);
    assert!(written.join(INDEX_FILENAME).is_file());
}

/// 4941105787: preparing an export only pins the revision. The history is
/// read on the thread that runs the export, so the screen never waits on it,
/// and what is exported is still the revision pinned when the writer chose
/// the folder.
#[test]
fn preparing_an_export_leaves_reading_the_history_to_the_export_thread() {
    let (dir, mut brain) = open_test_library();
    brain
        .create_note_with_text(Place::default(), "Pinned page")
        .expect("create page");
    let dest = dir.path().join("out");

    let before = PagedLoroStore::graph_history_reads_on_this_thread();
    let before_mat = PagedLoroStore::graph_history_materializations_on_this_thread();
    let prepared = brain
        .prepare_markdown_export(&dest, &ExportOptions::default(), &[])
        .expect("prepare export");
    assert_eq!(
        PagedLoroStore::graph_history_reads_on_this_thread(),
        before,
        "preparing the export read the whole history on the calling thread"
    );
    assert_eq!(
        PagedLoroStore::graph_history_materializations_on_this_thread(),
        before_mat,
        "preparing the export materialized graph history on the calling thread"
    );

    brain
        .create_note_with_text(Place::default(), "Written later")
        .expect("create later page");
    let (report, worker_mat) = std::thread::spawn(move || {
        let worker_before = PagedLoroStore::graph_history_materializations_on_this_thread();
        let report = prepared.run(&CancelHandle::default());
        let worker_after = PagedLoroStore::graph_history_materializations_on_this_thread();
        (report, worker_after - worker_before)
    })
    .join()
    .expect("export thread");
    let report = report.expect("export runs");
    assert!(
        worker_mat >= 1,
        "the export thread must materialize the pinned graph history"
    );
    let text = read_all_markdown(&report.published_dir);
    assert!(text.contains("Pinned page"), "{text}");
    assert!(!text.contains("Written later"), "{text}");
}

/// 4941105787: an export cancelled before it starts reads nothing.
#[test]
fn an_export_cancelled_before_it_runs_publishes_nothing() {
    let (dir, mut brain) = open_test_library();
    brain
        .create_note_with_text(Place::default(), "Never exported")
        .expect("create page");
    let dest = dir.path().join("out");
    let prepared = brain
        .prepare_markdown_export(&dest, &ExportOptions::default(), &[])
        .expect("prepare export");
    let cancel = CancelHandle::default();
    cancel.cancel();
    assert!(matches!(prepared.run(&cancel), Err(ExportError::Cancelled)));
    assert_eq!(latest_markdown_export(&dest).ok().flatten(), None);
}

/// Architecture Major: a folder the caller protects, such as the open
/// project, is refused by the export itself, not only by the screen that
/// asked for the folder.
#[test]
fn a_destination_inside_a_folder_the_caller_protects_is_refused() {
    let (dir, mut brain) = open_test_library();
    brain
        .create_note_with_text(Place::default(), "Keep out of the project")
        .expect("create page");
    let project = dir.path().join("Novel");
    fs::create_dir(&project).expect("create project");
    let dest = project.join("markdown");

    let result =
        brain.prepare_markdown_export(&dest, &ExportOptions::default(), &[project.as_path()]);
    assert!(
        matches!(result, Err(ExportError::InvalidDestination(_))),
        "an export inside the protected folder was allowed"
    );
    assert!(!dest.exists());
}
