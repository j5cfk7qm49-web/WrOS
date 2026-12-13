#![cfg(feature = "runtime")]

use chrono::NaiveDate;
use grimoire_brain::bounded_store::PagedBrain;
use grimoire_brain::epub_reference::{
    EpubLocator, EpubPlace, EpubSourceDisplay, EpubSourceReference, EpubSourceTarget, EpubSpan,
    LOCATOR_VERSION, ParsedEpubNote, RECORD_VERSION, parse_note_body,
};
use grimoire_brain::library::{Edition, EditionKey, bibliography_for_work};
use grimoire_brain::model::{Builtin, NodeId, Place};

fn setup() -> (tempfile::TempDir, PagedBrain, EditionKey, NodeId) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("temporary directory: {e}"));
    let mut brain =
        PagedBrain::open_library(&dir.path().join("Commonplace"), &dir.path().join("cache"))
            .unwrap_or_else(|e| panic!("test Library: {e}"));
    let edition = brain
        .create_work(
            Place::default(),
            Edition::new(
                bibliography_for_work(Builtin::Book, "Along the Estuary", &[]),
                1_700_000_000,
            ),
        )
        .unwrap_or_else(|e| panic!("create work: {e}"));
    let date = NaiveDate::from_ymd_opt(2026, 12, 12).unwrap_or_else(|| panic!("test date"));
    let today = brain
        .ensure_today(date)
        .unwrap_or_else(|e| panic!("today note: {e}"));
    (dir, brain, edition, today)
}

fn place(grapheme: u64, excerpt: &str) -> EpubPlace {
    EpubPlace {
        href: "OEBPS/ch1.xhtml".into(),
        version: 1,
        block: 0,
        grapheme,
        element: vec![1, 2, 1],
        cfi: None,
        before: String::new(),
        excerpt: excerpt.into(),
        after: String::new(),
    }
}

fn highlight(edition: EditionKey, hash: &str, quote: &str, capture: &str) -> EpubSourceReference {
    EpubSourceReference {
        version: RECORD_VERSION,
        target: EpubSourceTarget {
            edition,
            media_sha256: hash.into(),
        },
        display: EpubSourceDisplay {
            title: "Along the Estuary".into(),
            credits: "Mira Rao".into(),
            section: Some("Section 1".into()),
            quote: Some(quote.into()),
        },
        locator: EpubLocator {
            locator_version: LOCATOR_VERSION,
            start: place(0, quote),
            span: Some(EpubSpan {
                end: place(quote.chars().count() as u64 - 1, "."),
                exact_quote: quote.into(),
                prefix: String::new(),
                suffix: String::new(),
            }),
        },
        capture: capture.into(),
    }
}

fn card_count(brain: &mut PagedBrain) -> u64 {
    brain
        .due_cards(4_102_444_800, None)
        .unwrap_or_else(|e| panic!("due cards: {e}"))
        .count
}

fn under(today: NodeId) -> Place {
    Place {
        parent: Some(today),
        after: None,
    }
}

#[test]
fn one_save_writes_note_link_and_index_and_quoted_text_never_makes_cards() {
    let (_dir, mut brain, edition, today) = setup();
    let hash = "a".repeat(64);
    // Card syntax in a quote and in the writer's note stays plain text.
    let quote = "A term :: its meaning, and {{c1::a cloze}}.";
    let reference = highlight(edition, &hash, quote, "00000000000000a1");
    let node = brain
        .save_epub_capture(under(today), "My note :: not a card", &reference)
        .unwrap();

    assert_eq!(brain.backlink_count(edition.work).unwrap(), 1);
    assert!(brain.details(node).unwrap().links.contains(&edition.work));
    let body = brain.note(node).unwrap().unwrap();
    let ParsedEpubNote::Valid {
        user_note,
        reference: decoded,
        ..
    } = parse_note_body(&body)
    else {
        panic!("expected a valid EPUB note");
    };
    assert_eq!(user_note, "My note :: not a card");
    assert_eq!(*decoded, reference);
    assert_eq!(card_count(&mut brain), 0, "captures make no cards");

    let marks = brain.epub_references_for_media(&hash).unwrap();
    assert_eq!(marks.len(), 1);
    assert_eq!(marks[0].node, node);
    assert!(
        brain
            .epub_references_for_media(&"b".repeat(64))
            .unwrap()
            .is_empty()
    );

    // An edit from the capture form keeps the target and still makes no cards.
    let mut edited = reference.clone();
    edited.display.title = "Along the Estuary (2nd ed.)".into();
    brain
        .update_epub_capture(node, "Edited :: still no card", &edited)
        .unwrap();
    assert_eq!(card_count(&mut brain), 0);
    // The same words in an ordinary note do make cards, so the check above can fail.
    brain
        .create_note_with_text(under(today), "A term :: its meaning")
        .unwrap();
    assert_eq!(card_count(&mut brain), 1);
    let marks = brain.epub_references_for_media(&hash).unwrap();
    assert_eq!(marks[0].reference.locator, reference.locator);
    assert_eq!(
        marks[0].reference.display.title,
        "Along the Estuary (2nd ed.)"
    );
}

#[test]
fn a_retried_save_finds_its_first_write_instead_of_duplicating() {
    let (_dir, mut brain, edition, today) = setup();
    let hash = "c".repeat(64);
    let reference = highlight(edition, &hash, "The tide turned.", "00000000000000c1");
    let first = brain
        .save_epub_capture(under(today), "First try", &reference)
        .unwrap();
    // The same capture, saved again after an error the writer saw.
    let again = brain
        .save_epub_capture(under(today), "First try", &reference)
        .unwrap();
    assert_eq!(first, again);
    // A retry with an edited note updates that same note.
    let edited = brain
        .save_epub_capture(under(today), "Second try", &reference)
        .unwrap();
    assert_eq!(first, edited);
    assert_eq!(brain.epub_references_for_media(&hash).unwrap().len(), 1);
    assert_eq!(brain.backlink_count(edition.work).unwrap(), 1);
    assert_eq!(
        brain.epub_references_for_media(&hash).unwrap()[0].user_note,
        "Second try"
    );

    // A different capture of the same words is a second note.
    let other = highlight(edition, &hash, "The tide turned.", "00000000000000c2");
    let second = brain
        .save_epub_capture(under(today), "Another", &other)
        .unwrap();
    assert_ne!(first, second);
    assert_eq!(brain.epub_references_for_media(&hash).unwrap().len(), 2);
}

#[test]
fn delete_restore_and_a_broken_generic_edit_keep_the_note_readable() {
    let (_dir, mut brain, edition, today) = setup();
    let hash = "d".repeat(64);
    let reference = highlight(edition, &hash, "Quiet water.", "00000000000000d1");
    let node = brain
        .save_epub_capture(under(today), "Keep me", &reference)
        .unwrap();

    let deletion = brain.delete_note(node).unwrap();
    assert!(brain.epub_references_for_media(&hash).unwrap().is_empty());
    assert_eq!(brain.backlink_count(edition.work).unwrap(), 0);
    brain.restore_deletion(deletion).unwrap();
    assert_eq!(brain.epub_references_for_media(&hash).unwrap().len(), 1);
    assert_eq!(brain.backlink_count(edition.work).unwrap(), 1);

    let body = brain.note(node).unwrap().unwrap();
    brain.set_note(node, &format!("{body}BROKEN")).unwrap();
    assert!(brain.epub_references_for_media(&hash).unwrap().is_empty());
    let stored = brain.note(node).unwrap().unwrap();
    assert!(matches!(
        parse_note_body(&stored),
        ParsedEpubNote::Invalid { visible_text, .. } if visible_text.contains("Keep me")
    ));
}

#[test]
fn a_pdf_quote_with_card_syntax_makes_no_card_either() {
    use grimoire_brain::pdf_reference::{
        PdfSourceDisplay, PdfSourceReference, PdfSourceTarget, RECORD_VERSION as PDF_VERSION,
    };
    let (_dir, mut brain, edition, today) = setup();
    let quote = "A term :: its meaning, and {{c1::a cloze}}.";
    let mut reference = PdfSourceReference {
        version: PDF_VERSION,
        target: PdfSourceTarget {
            edition,
            media_sha256: "e".repeat(64),
            page_index: 3,
        },
        display: PdfSourceDisplay {
            title: "Along the Estuary".into(),
            credits: "Mira Rao".into(),
            page_label: Some("4".into()),
            page_count: Some(96),
            quote: Some(quote.into()),
        },
        anchor: None,
    };
    let node = brain
        .save_pdf_capture(under(today), "", &reference)
        .unwrap();
    assert_eq!(card_count(&mut brain), 0, "a PDF quote makes no cards");
    assert_eq!(brain.backlink_count(edition.work).unwrap(), 1);

    // Editing labels in the capture form keeps it that way.
    reference.display.page_label = Some("iv".into());
    brain
        .update_pdf_capture(node, "Writer's note :: still not a card", &reference)
        .unwrap();
    assert_eq!(card_count(&mut brain), 0);
    let rows = brain
        .pdf_references_for_media(&reference.target.media_sha256)
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].reference.display.page_label.as_deref(), Some("iv"));
}
