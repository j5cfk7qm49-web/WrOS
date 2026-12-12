#![cfg(feature = "runtime")]

use chrono::NaiveDate;
use grimoire_brain::bounded_store::PagedBrain;
use grimoire_brain::library::{Edition, bibliography_for_work};
use grimoire_brain::model::{Builtin, Place};
use grimoire_brain::pdf_reference::{
    ANCHOR_VERSION, AnchorResolution, CharSpan, PageChar, ParsedNote, PdfHighlightAnchor, PdfRect,
    PdfSourceDisplay, PdfSourceReference, PdfSourceTarget, RECORD_VERSION, TEXT_LAYER_VERSION,
    parse_note_body, resolve_anchor,
};

fn setup_brain() -> (tempfile::TempDir, PagedBrain) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("temporary directory: {e}"));
    let library = dir.path().join("Commonplace");
    let cache = dir.path().join("cache");
    let brain =
        PagedBrain::open_library(&library, &cache).unwrap_or_else(|e| panic!("test Library: {e}"));
    (dir, brain)
}

fn sample_reference(
    edition: grimoire_brain::library::EditionKey,
    sha256: &str,
    page_index: u32,
) -> PdfSourceReference {
    let crop = PdfRect {
        left: 36.0,
        bottom: 36.0,
        right: 576.0,
        top: 756.0,
    };
    PdfSourceReference {
        version: RECORD_VERSION,
        target: PdfSourceTarget {
            edition,
            media_sha256: sha256.to_owned(),
            page_index,
        },
        display: PdfSourceDisplay {
            title: "Along the Estuary".into(),
            credits: "Mira Rao".into(),
            page_label: Some("iv".into()),
            page_count: Some(96),
            quote: Some("The tide turns quietly.".into()),
        },
        anchor: Some(PdfHighlightAnchor {
            anchor_version: ANCHOR_VERSION,
            text_layer_version: TEXT_LAYER_VERSION,
            crop,
            rotation: 0,
            rects: vec![PdfRect {
                left: 10.0,
                bottom: 200.0,
                right: 140.0,
                top: 212.0,
            }],
            char_span: Some(CharSpan { start: 10, end: 33 }),
            char_spans: Vec::new(),
            exact_quote: "The tide turns quietly.".into(),
            prefix: "before ".into(),
            suffix: " after".into(),
        }),
    }
}

#[test]
fn one_save_creates_note_and_work_backlink_and_projection() {
    let (_dir, mut brain) = setup_brain();
    let work_edition = brain
        .create_work(
            Place::default(),
            Edition::new(
                bibliography_for_work(Builtin::Book, "Along the Estuary", &[]),
                1_700_000_000,
            ),
        )
        .unwrap();
    let today = brain
        .ensure_today(NaiveDate::from_ymd_opt(2026, 12, 11).unwrap())
        .unwrap();
    let hash = "a".repeat(64);
    let reference = sample_reference(work_edition, &hash, 3);

    let note_id = brain
        .save_pdf_capture(
            Place {
                parent: Some(today),
                after: None,
            },
            "Key observation on estuary tides.",
            &reference,
        )
        .unwrap();

    // One save creates the note body, source record, and work backlink.
    assert_eq!(brain.backlink_count(work_edition.work).unwrap(), 1);
    let details = brain.details(note_id).unwrap();
    assert!(details.links.contains(&work_edition.work));

    let body = brain.note(note_id).unwrap().unwrap();
    let ParsedNote::Valid {
        user_note,
        reference: decoded,
        ..
    } = parse_note_body(&body)
    else {
        panic!("expected valid PDF source note");
    };
    assert_eq!(user_note, "Key observation on estuary tides.");
    assert_eq!(*decoded, reference);

    // Indexed projection exposes the mark on the exact hash + page.
    let page_marks = brain.pdf_references_for_page(&hash, 3).unwrap();
    assert_eq!(page_marks.len(), 1);
    assert_eq!(page_marks[0].node, note_id);
    assert_eq!(page_marks[0].reference, reference);
    assert!(brain.pdf_references_for_page(&hash, 4).unwrap().is_empty());
}

#[test]
fn rename_delete_restore_and_corrupted_edit_behave_as_specified() {
    let (_dir, mut brain) = setup_brain();
    let work_edition = brain
        .create_work(
            Place::default(),
            Edition::new(
                bibliography_for_work(Builtin::Book, "scan0004", &[]),
                1_700_000_000,
            ),
        )
        .unwrap();
    let today = brain
        .ensure_today(NaiveDate::from_ymd_opt(2026, 12, 11).unwrap())
        .unwrap();
    let hash = "b".repeat(64);
    let mut reference = sample_reference(work_edition, &hash, 0);

    let note_id = brain
        .save_pdf_capture(
            Place {
                parent: Some(today),
                after: None,
            },
            "Original note.",
            &reference,
        )
        .unwrap();

    // Renaming the edition and editing display details keeps target + anchor intact.
    let renamed = Edition::new(
        bibliography_for_work(Builtin::Book, "Along the Estuary", &[]),
        1_700_000_000,
    );
    brain.save_edition(work_edition, renamed).unwrap();
    reference.display.title = "Along the Estuary".into();
    reference.display.credits = "Mira Rao".into();
    brain
        .update_pdf_capture(note_id, "Updated note.", &reference)
        .unwrap();
    let marks = brain.pdf_references_for_page(&hash, 0).unwrap();
    assert_eq!(marks.len(), 1);
    assert_eq!(marks[0].reference.target.edition, work_edition);
    assert_eq!(marks[0].reference.target.media_sha256, hash);
    assert_eq!(marks[0].reference.display.title, "Along the Estuary");

    // Deleting the note removes the visible mark; restoring brings it back.
    let deletion = brain.delete_note(note_id).unwrap();
    assert!(brain.pdf_references_for_page(&hash, 0).unwrap().is_empty());
    assert_eq!(brain.backlink_count(work_edition.work).unwrap(), 0);

    brain.restore_deletion(deletion).unwrap();
    assert_eq!(brain.pdf_references_for_page(&hash, 0).unwrap().len(), 1);
    assert_eq!(brain.backlink_count(work_edition.work).unwrap(), 1);

    // A generic edit that invalidates the source record preserves the note text
    // and drops the invalid entry from the page mark index.
    let body = brain.note(note_id).unwrap().unwrap();
    let broken = format!("{body}BROKEN");
    brain.set_note(note_id, &broken).unwrap();
    assert!(brain.pdf_references_for_page(&hash, 0).unwrap().is_empty());
    let stored = brain.note(note_id).unwrap().unwrap();
    assert!(matches!(
        parse_note_body(&stored),
        ParsedNote::Invalid { visible_text, .. } if visible_text.contains("Updated note.")
    ));
}

#[test]
fn crop_and_text_layer_relocation_reject_ambiguous_or_shifted_geometry() {
    let (_dir, mut brain) = setup_brain();
    let work_edition = brain
        .create_work(
            Place::default(),
            Edition::new(
                bibliography_for_work(Builtin::Book, "Along the Estuary", &[]),
                1_700_000_000,
            ),
        )
        .unwrap();
    let reference = sample_reference(work_edition, &"c".repeat(64), 0);
    let anchor = reference.anchor.as_ref().unwrap();
    let crop = anchor.crop;

    // Duplicate occurrences with identical context and overlapping geometry are ambiguous -> unresolved.
    let dup_text = "before The tide turns quietly. after before The tide turns quietly. after";
    let dup_chars: Vec<PageChar> = dup_text
        .chars()
        .enumerate()
        .map(|(i, ch)| PageChar {
            offset: i as u32,
            ch,
            bounds: Some(PdfRect {
                left: crop.left + 12.0,
                bottom: crop.bottom + 202.0,
                right: crop.left + 30.0,
                top: crop.bottom + 210.0,
            }),
        })
        .collect();
    assert!(matches!(
        resolve_anchor(anchor, crop, 0, TEXT_LAYER_VERSION + 1, &dup_chars),
        AnchorResolution::Unresolved { rects, .. } if !rects.is_empty()
    ));

    // Changed rotation invalidates geometry and returns no stale rectangles.
    assert!(matches!(
        resolve_anchor(anchor, crop, 90, TEXT_LAYER_VERSION, &dup_chars),
        AnchorResolution::Unresolved { rects, .. } if rects.is_empty()
    ));
}
