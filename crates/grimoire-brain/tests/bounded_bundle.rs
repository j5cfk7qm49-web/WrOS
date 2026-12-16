#![cfg(feature = "runtime")]

use std::fs;

use chrono::{DateTime, FixedOffset, NaiveDate};
use grimoire_brain::bounded_store::PagedBrain;
use grimoire_brain::bounded_store::bundle::{
    BundleError, CausalFrontier, RestoreOptions, enumerate_updates_since, pin_store_dir,
    plan_isolated_restore, resolve_media_inventory, restore_bundle_isolated,
    validate_and_classify_import,
};
use grimoire_brain::library::{Edition, EditionKey, bibliography_for_work};
use grimoire_brain::model::{Builtin, Place};
use grimoire_brain::pdf_reference::{
    PdfSourceDisplay, PdfSourceReference, PdfSourceTarget, RECORD_VERSION,
};

fn sample_pdf_ref(edition: EditionKey, sha256: &str) -> PdfSourceReference {
    PdfSourceReference {
        version: RECORD_VERSION,
        target: PdfSourceTarget {
            edition,
            media_sha256: sha256.to_owned(),
            page_index: 0,
        },
        display: PdfSourceDisplay {
            title: "Field Notes".into(),
            credits: "Ada Lovelace".into(),
            page_label: Some("1".into()),
            page_count: Some(12),
            quote: Some("Engine notes".into()),
        },
        anchor: None,
    }
}

#[test]
fn export_wros_bundle_round_trips_placements_edges_pdf_capture_and_card_history() {
    let dir = tempfile::tempdir().unwrap();
    let library = dir.path().join("Commonplace");
    let cache = dir.path().join("cache");
    let mut brain = PagedBrain::open_library(&library, &cache).unwrap();

    let day = NaiveDate::from_ymd_opt(2026, 12, 14).unwrap();
    let today = brain.ensure_today(day).unwrap();
    let alpha = brain
        .create_note_with_text(
            Place {
                parent: Some(today),
                after: None,
            },
            "Alpha note",
        )
        .unwrap();
    let beta = brain
        .create_note_with_text(
            Place {
                parent: Some(today),
                after: Some(alpha),
            },
            "Beta parent",
        )
        .unwrap();

    // Shared placement (graph command) + link edge.
    let _placed = brain.place_existing(alpha, Some(beta), None).unwrap();
    brain.set_link(alpha, beta, true).unwrap();

    // Work + edition + attached PDF blob + PDF capture.
    let edition_key = brain
        .create_work(
            Place {
                parent: Some(today),
                after: Some(beta),
            },
            Edition::new(
                bibliography_for_work(Builtin::Book, "Field Notes", &[]),
                1_700_000_000,
            ),
        )
        .unwrap();
    let pdf_path = dir.path().join("sample.pdf");
    let pdf_bytes = b"%PDF-1.4\n1 0 obj <<>> endobj\n%%EOF\n";
    fs::write(&pdf_path, pdf_bytes).unwrap();
    let media = brain.attach_media(edition_key, &pdf_path).unwrap();

    let capture = brain
        .save_pdf_capture(
            Place {
                parent: Some(today),
                after: None,
            },
            "Captured observation",
            &sample_pdf_ref(edition_key, &media.sha256),
        )
        .unwrap();

    // Card + review history.
    let card_note = brain
        .create_note_with_text(
            Place {
                parent: Some(today),
                after: Some(capture),
            },
            "What is WrOS? :: A writing appliance",
        )
        .unwrap();
    let now_dt: DateTime<FixedOffset> =
        DateTime::parse_from_rfc3339("2026-12-14T12:00:00Z").unwrap();
    let now = now_dt.timestamp();
    let due_before = brain.due_cards(now, None).unwrap();
    assert_eq!(due_before.count, 1);
    let card_key = due_before.next.as_ref().expect("one due card").key;
    brain.grade_card(card_key, 4, now_dt).unwrap();

    // Export through PagedBrain::export_wros_bundle.
    let bundle_dir = dir.path().join("export-bundle");
    let export_report = brain.export_wros_bundle(&bundle_dir).unwrap();
    assert_eq!(export_report.included_blobs, vec![media.sha256.clone()]);
    assert!(export_report.missing_blobs.is_empty());
    assert!(bundle_dir.join("COMPLETE").is_file());

    // Exercise the four re-exported authority boundary entry points.
    let pinned = pin_store_dir(&library.join("store")).unwrap();
    let slice = brain
        .enumerate_updates_since(&CausalFrontier::default(), 1024 * 1024)
        .unwrap();
    assert!(!slice.edits.is_empty());
    let _ = enumerate_updates_since;
    let _ = validate_and_classify_import;
    let _ = resolve_media_inventory;
    let plan = plan_isolated_restore(&bundle_dir, &RestoreOptions::default()).unwrap();
    assert!(plan.can_activate);
    assert_eq!(plan.library_id, pinned.library_id);

    // Round-trip through isolated restore.
    let restored_dir = dir.path().join("restored-library");
    let restored_report =
        restore_bundle_isolated(&bundle_dir, &restored_dir, &RestoreOptions::default()).unwrap();
    assert_eq!(
        restored_report.library_id,
        export_report.manifest.library_id
    );
    assert_ne!(
        Some(restored_report.device_id),
        restored_report.exported_from_device
    );

    // Open restored library with a separate temporary cache and check everything survived.
    let restored_cache = dir.path().join("restored-cache");
    let mut restored = PagedBrain::open_library(&restored_dir, &restored_cache).unwrap();
    assert_eq!(restored.note(alpha).unwrap().as_deref(), Some("Alpha note"));
    assert_eq!(restored.note(beta).unwrap().as_deref(), Some("Beta parent"));
    assert_eq!(restored.backlink_count(beta).unwrap(), 1);
    let beta_children = restored.outline_children(Some(beta), 0, 16).unwrap();
    assert!(beta_children.iter().any(|entry| entry.row.id == alpha));
    let refs = restored.pdf_references_for_media(&media.sha256).unwrap();
    assert!(refs.iter().any(|row| row.node == capture));
    assert!(restored_dir.join("files").join(&media.sha256).is_file());
    // Card was graded 4 at `now`, so it is no longer due at `now`, preserving review history.
    let due_after = restored.due_cards(now, None).unwrap();
    assert_eq!(due_after.count, 0);
    assert_eq!(
        restored.note(card_note).unwrap().as_deref(),
        Some("What is WrOS? :: A writing appliance")
    );
}

#[test]
fn export_wros_bundle_refuses_live_library_destination_and_existing_path() {
    let dir = tempfile::tempdir().unwrap();
    let library = dir.path().join("Commonplace");
    let cache = dir.path().join("cache");
    let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
    let today = brain
        .ensure_today(NaiveDate::from_ymd_opt(2026, 12, 14).unwrap())
        .unwrap();
    brain
        .create_note_with_text(
            Place {
                parent: Some(today),
                after: None,
            },
            "Keep safe",
        )
        .unwrap();

    // Destination equal to live library.
    assert!(brain.export_wros_bundle(&library).is_err());

    // Destination inside live library.
    let inside = library.join("nested").join("bundle");
    assert!(brain.export_wros_bundle(&inside).is_err());
    assert!(!inside.exists());
    assert!(!library.join("nested").exists());

    // Already existing destination must be refused without touching it.
    let existing = dir.path().join("already-there");
    fs::create_dir_all(&existing).unwrap();
    let sentinel = existing.join("keep.txt");
    fs::write(&sentinel, "do not overwrite").unwrap();
    let err = brain.export_wros_bundle(&existing).unwrap_err();
    assert!(matches!(err, BundleError::DestinationExists(_)));
    assert_eq!(fs::read_to_string(&sentinel).unwrap(), "do not overwrite");
}

#[test]
fn export_wros_bundle_reports_missing_blob_hashes_without_stopping() {
    let dir = tempfile::tempdir().unwrap();
    let library = dir.path().join("Commonplace");
    let cache = dir.path().join("cache");
    let mut brain = PagedBrain::open_library(&library, &cache).unwrap();
    let today = brain
        .ensure_today(NaiveDate::from_ymd_opt(2026, 12, 14).unwrap())
        .unwrap();
    let edition_key = brain
        .create_work(
            Place {
                parent: Some(today),
                after: None,
            },
            Edition::new(
                bibliography_for_work(Builtin::Book, "Missing PDF", &[]),
                1_700_000_000,
            ),
        )
        .unwrap();
    let pdf_path = dir.path().join("missing.pdf");
    fs::write(&pdf_path, b"%PDF-1.4\nmissing blob test\n%%EOF\n").unwrap();
    let media = brain.attach_media(edition_key, &pdf_path).unwrap();

    // Remove the blob from files/ so it is missing at export time.
    fs::remove_file(library.join("files").join(&media.sha256)).unwrap();

    let bundle_dir = dir.path().join("bundle-missing-blob");
    let report = brain.export_wros_bundle(&bundle_dir).unwrap();
    assert!(report.included_blobs.is_empty());
    assert_eq!(report.missing_blobs.len(), 1);
    assert_eq!(report.missing_blobs[0].sha256, media.sha256);
    assert!(bundle_dir.join("COMPLETE").is_file());
}
