use std::time::{Duration, Instant};

use grimoire_brain::bounded_store::PagedBrain;
use grimoire_brain::library::{Edition, bibliography_for_work};
use grimoire_brain::model::{Builtin, Place};
use grimoire_brain::pdf_reference::{ParsedNote, parse_note_body};

use super::*;
use crate::app::outline::DeskView;

fn pdf_stream(data: &str) -> String {
    format!("<< /Length {} >>\nstream\n{data}\nendstream", data.len())
}

fn build_pdf(labels: bool, variant: &str) -> Vec<u8> {
    use std::fmt::Write;

    let page_labels = if labels {
        "/PageLabels << /Nums [0 << /S /r /St 4 >> 1 << /S /D /St 12 >> 2 << /P (end) >>] >>"
    } else {
        ""
    };
    let mut objects = vec![
        format!("<< /Type /Catalog /Pages 2 0 R {page_labels} >>"),
        "<< /Type /Pages /Count 3 /Kids [3 0 R 4 0 R 5 0 R] >>".into(),
    ];
    for i in 0..3 {
        objects.push(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 650] \
             /CropBox [20 20 280 630] \
             /Resources << /Font << /F1 6 0 R >> >> \
             /Contents {} 0 R >>",
            7 + i,
        ));
    }
    objects.push("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into());
    objects.push(pdf_stream(&format!(
        "BT /F1 14 Tf 30 600 Td (The tide turns quietly in {variant}.) Tj ET"
    )));
    objects.push(pdf_stream(&format!(
        "BT /F1 14 Tf 30 600 Td (Second page of {variant}.) Tj ET"
    )));
    objects.push(pdf_stream(&format!(
        "BT /F1 14 Tf 30 600 Td (Third page of {variant}.) Tj ET"
    )));

    let mut pdf = "%PDF-1.4\n".to_owned();
    let mut offsets = Vec::new();
    for (index, object) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        writeln!(pdf, "{} 0 obj\n{object}\nendobj", index + 1).unwrap();
    }
    let xref = pdf.len();
    let count = offsets.len() + 1;
    writeln!(pdf, "xref\n0 {count}\n0000000000 65535 f ").unwrap();
    for offset in offsets {
        writeln!(pdf, "{offset:010} 00000 n ").unwrap();
    }
    writeln!(
        pdf,
        "trailer\n<< /Size {count} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF"
    )
    .unwrap();
    pdf.into_bytes()
}

fn wait_for(desk: &mut Desk, text: &str) {
    let until = Instant::now() + Duration::from_secs(60);
    while !desk.shows(text) {
        desk.app.tick_deck();
        desk.draw();
        assert!(
            Instant::now() < until,
            "Missing {text:?}: {:?}",
            desk.rows()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn has_pdfium() -> bool {
    option_env!("WROS_PDFIUM_LIB").is_some() || std::env::var_os("WROS_PDFIUM_LIB").is_some()
}

fn shift(desk: &mut Desk, code: KeyCode) {
    desk.press(KeyEvent::new(code, KeyModifiers::SHIFT));
}

#[test]
fn pdf_capture_reopen_missing_bytes_same_hash_recovery_and_reattach() {
    let _serial = super::pdf::PDF_UI_TEST
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if !has_pdfium() {
        return;
    }
    let data = tempfile::tempdir().unwrap();
    let library = data.path().join("Commonplace");
    let cache = data.path().join("cache");
    let profile = data.path().join("profile");
    let pdf_v1 = data.path().join("Estuary.pdf");
    let pdf_v2 = data.path().join("Estuary-v2.pdf");
    let v1_bytes = build_pdf(true, "alpha");
    let v2_bytes = build_pdf(true, "beta");
    fs::write(&pdf_v1, &v1_bytes).unwrap();
    fs::write(&pdf_v2, &v2_bytes).unwrap();

    let (edition_key, media_v1) = {
        let mut store = PagedBrain::open_library(&library, &cache).unwrap();
        let key = store
            .create_work(
                Place::default(),
                Edition::new(
                    bibliography_for_work(Builtin::Book, "Along the Estuary", &[]),
                    1_700_000_000,
                ),
            )
            .unwrap();
        let media = store.attach_media(key, &pdf_v1).unwrap();
        (key, media)
    };

    let mut desk = Desk::open(book("pdf-capture-reattach", true), 100, 30);
    desk.app
        .commonplace
        .set_paths(library.clone(), cache.clone());
    desk.app.set_pdf_data_dir(profile);
    desk.app.switch_desk_view(DeskView::Read);
    desk.draw();

    // Open work -> edition -> PDF.
    desk.key(KeyCode::Enter);
    desk.key(KeyCode::Enter);
    wait_for(&mut desk, "The tide turns quietly in alpha.");
    assert!(desk.shows("PDF page label · iv"));

    // Select words on page 1 and save highlight to Brain.
    desk.key(KeyCode::Char('v'));
    for _ in 0..14 {
        shift(&mut desk, KeyCode::Right);
    }
    desk.key(KeyCode::Char('h'));
    assert!(desk.shows("Save highlight to Brain"));
    desk.typed("Estuary note");
    desk.key(KeyCode::Enter);
    assert!(desk.shows("Saved to Brain."));
    assert!(desk.shows("1 Brain mark"));

    // Verify note and work backlink in Outline.
    desk.app.switch_desk_view(DeskView::Outline);
    desk.draw();
    assert!(desk.shows("Estuary note"));
    assert!(desk.shows("Along the Estuary"));

    // Edit display details in Outline while keeping target intact.
    shift(&mut desk, KeyCode::Char('E'));
    assert!(desk.shows("Edit PDF source note"));
    desk.key(KeyCode::Tab); // Quote
    desk.key(KeyCode::Tab); // Title
    desk.typed(" (Rev)");
    desk.key(KeyCode::Enter);
    assert!(desk.shows("PDF source note updated."));
    assert!(desk.shows("Along the Estuary (Rev)"));

    // Open source from Outline jumps back to the PDF page.
    shift(&mut desk, KeyCode::Char('O'));
    wait_for(&mut desk, "The tide turns quietly in alpha.");
    assert_eq!(desk.app.desk_view, DeskView::Read);

    // Simulate missing bytes on disk: Open source stays unresolved and keeps note intact.
    desk.key(KeyCode::Esc); // clear selection
    desk.key(KeyCode::Esc); // leave PDF
    desk.app.switch_desk_view(DeskView::Outline);
    desk.draw();
    let stored_path = library.join("files").join(&media_v1.sha256);
    let backup_bytes = fs::read(&stored_path).unwrap();
    fs::remove_file(&stored_path).unwrap();

    shift(&mut desk, KeyCode::Char('O'));
    assert!(desk.shows("stored PDF file is missing"));
    assert_eq!(desk.app.desk_view, DeskView::Outline);

    // Same-hash recovery: restoring exact bytes makes Open source work again.
    fs::write(&stored_path, &backup_bytes).unwrap();
    shift(&mut desk, KeyCode::Char('O'));
    wait_for(&mut desk, "The tide turns quietly in alpha.");
    assert_eq!(desk.app.desk_view, DeskView::Read);

    // Replace the edition's attachment with different bytes (different hash).
    desk.key(KeyCode::Esc);
    desk.key(KeyCode::Esc);
    desk.app.switch_desk_view(DeskView::Outline);
    desk.draw();
    let media_v2 = {
        let store = desk.app.commonplace.store_for_test();
        let new_media = store.attach_media(edition_key, &pdf_v2).unwrap();
        let mut ed = store.edition(edition_key).unwrap().unwrap();
        ed.files.retain(|f| f.sha256 == new_media.sha256);
        store.save_edition(edition_key, ed).unwrap();
        new_media
    };
    assert_ne!(media_v1.sha256, media_v2.sha256);

    // Different bytes must stay unresolved until explicit reattach.
    shift(&mut desk, KeyCode::Char('O'));
    assert!(desk.shows("PDF bytes changed"));
    assert_eq!(desk.app.desk_view, DeskView::Outline);

    // Start reattach, cancel with Esc -> old reference stays untouched.
    shift(&mut desk, KeyCode::Char('R'));
    wait_for(&mut desk, "The tide turns quietly in beta.");
    assert!(desk.shows("Reattach Brain note"));
    desk.key(KeyCode::Esc);
    assert!(desk.shows("Reattach cancelled"));

    // Reattach again, move to page 2, confirm with Enter -> target updates to v2 page 2.
    desk.key(KeyCode::Esc);
    desk.app.switch_desk_view(DeskView::Outline);
    desk.draw();
    shift(&mut desk, KeyCode::Char('R'));
    wait_for(&mut desk, "The tide turns quietly in beta.");
    desk.key(KeyCode::Right);
    wait_for(&mut desk, "Second page of beta.");
    desk.key(KeyCode::Enter);
    assert!(desk.shows("Reattached Brain note to this PDF."));

    // Verify stored Brain note now points to media_v2 page_index 1.
    let store = desk.app.commonplace.store_for_test();
    let marks = store.pdf_references_for_page(&media_v2.sha256, 1).unwrap();
    assert_eq!(marks.len(), 1);
    let body = store.note(marks[0].node).unwrap().unwrap();
    assert!(matches!(
        parse_note_body(&body),
        ParsedNote::Valid { reference, .. }
            if reference.target.media_sha256 == media_v2.sha256
                && reference.target.page_index == 1
    ));
}

#[test]
fn pdf_quote_and_cite_roman_label_unlabeled_stale_and_one_step_undo() {
    let _serial = super::pdf::PDF_UI_TEST
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if !has_pdfium() {
        return;
    }
    let data = tempfile::tempdir().unwrap();
    let library = data.path().join("Commonplace");
    let cache = data.path().join("cache");
    let profile = data.path().join("profile");
    let labelled = data.path().join("Labelled.pdf");
    let unlabelled = data.path().join("Unlabelled.pdf");
    fs::write(&labelled, build_pdf(true, "labelled")).unwrap();
    fs::write(&unlabelled, build_pdf(false, "unlabelled")).unwrap();

    {
        let mut store = PagedBrain::open_library(&library, &cache).unwrap();
        let e1 = store
            .create_work(
                Place::default(),
                Edition::new(
                    bibliography_for_work(Builtin::Book, "Labelled Work", &[]),
                    1_700_000_000,
                ),
            )
            .unwrap();
        store.attach_media(e1, &labelled).unwrap();

        let e2 = store
            .create_work(
                Place::default(),
                Edition::new(
                    bibliography_for_work(Builtin::Book, "Unlabelled Work", &[]),
                    1_700_000_000,
                ),
            )
            .unwrap();
        store.attach_media(e2, &unlabelled).unwrap();
    }

    let mut desk = Desk::open(book("pdf-quote-cite", true), 100, 30);
    desk.app
        .commonplace
        .set_paths(library.clone(), cache.clone());
    desk.app.set_pdf_data_dir(profile);
    desk.key(KeyCode::Tab);
    desk.typed("Intro sentence. ");
    let before = desk.app.editor.text();

    // Switch to Read and open Labelled Work.
    desk.app.switch_desk_view(DeskView::Read);
    desk.draw();
    desk.key(KeyCode::Enter);
    desk.key(KeyCode::Enter);
    wait_for(&mut desk, "The tide turns quietly in labelled.");

    // 1. Quote into draft with Roman PDF page label 'iv' + one-step Undo.
    desk.key(KeyCode::Char('v'));
    for _ in 0..14 {
        shift(&mut desk, KeyCode::Right);
    }
    desk.key(KeyCode::Char('q'));
    assert!(desk.shows("Quote into draft…"));
    assert!(desk.shows("File page 1 of 3 · PDF page label: iv"));
    assert!(desk.shows("Value: [iv]"));
    desk.key(KeyCode::Enter);
    assert!(desk.shows("Quote inserted."));
    let after_quote = desk.app.editor.text();
    assert!(after_quote.contains("The tide turns"));
    assert!(
        after_quote.contains(", p. iv]"),
        "unexpected quote: {after_quote}"
    );

    // One-step Undo reverts the entire quote + citation in a single undo.
    desk.app.editor.undo();
    assert_eq!(desk.app.editor.text(), before);

    // 2. Cite this page… (no selection) with edited locator + one-step Undo.
    desk.key(KeyCode::Char('c'));
    assert!(desk.shows("Cite this page…"));
    assert!(desk.shows("Value: [iv]"));
    desk.key(KeyCode::Delete); // clear 'iv'
    desk.typed("19");
    desk.key(KeyCode::Enter);
    assert!(desk.shows("Citation inserted."));
    let after_cite = desk.app.editor.text();
    assert!(
        after_cite.contains(", p. 19]"),
        "unexpected cite: {after_cite}"
    );
    assert!(!after_cite.contains("The tide turns"));
    desk.app.editor.undo();
    assert_eq!(desk.app.editor.text(), before);

    // 3. Stale target rejection: open preview, close the PDF underneath, confirm -> rejected.
    desk.key(KeyCode::Char('c'));
    assert!(desk.shows("Cite this page…"));
    desk.app.commonplace.clear_pdf_for_test();
    desk.key(KeyCode::Enter);
    assert!(desk.shows("The open PDF or selection changed"));
    assert_eq!(desk.app.editor.text(), before);
    desk.key(KeyCode::Esc);

    // 4. Unlabelled PDF: File page context shown, locator starts blank.
    desk.key(KeyCode::Esc); // back to works
    desk.key(KeyCode::Down); // Unlabelled Work
    desk.key(KeyCode::Enter);
    desk.key(KeyCode::Enter);
    wait_for(&mut desk, "The tide turns quietly in unlabelled.");
    desk.key(KeyCode::Char('c'));
    assert!(desk.shows("Cite this page…"));
    assert!(desk.shows("PDF: File page 1 of 3"));
    assert!(!desk.shows("PDF page label:"));
    assert!(desk.shows("Value: []"));
    desk.key(KeyCode::Enter);
    assert!(desk.shows("Citation inserted."));
    let after_unlabelled = desk.app.editor.text();
    assert!(after_unlabelled.contains("[@"));
    assert!(
        !after_unlabelled.contains(", p. 1]"),
        "unexpected unlabelled cite: {after_unlabelled}"
    );
}
