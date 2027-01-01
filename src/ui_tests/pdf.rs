use std::sync::Mutex;
use std::time::{Duration, Instant};

pub(super) static PDF_UI_TEST: &Mutex<()> = &crate::pdf_reader::PDF_TEST_LOCK;

use grimoire_brain::bounded_store::PagedBrain;
use grimoire_brain::library::{Edition, bibliography_for_work};
use grimoire_brain::model::{Builtin, Place};

use super::*;

fn stream(data: &str, properties: &str) -> String {
    format!(
        "<< /Length {} {properties} >>\nstream\n{data}\nendstream",
        data.len()
    )
}

fn sample_pdf(labels: bool) -> Vec<u8> {
    use std::fmt::Write;

    let labels = if labels {
        "/PageLabels << /Nums [0 << /S /r /St 4 >> 1 << /S /r /St 4 >> \
         2 << /S /D /St 12 >> 3 << /P (mix) >> 4 << /P (diagram) >>] >>"
    } else {
        ""
    };
    let mut objects = vec![
        format!("<< /Type /Catalog /Pages 2 0 R {labels} >>"),
        "<< /Type /Pages /Count 5 /Kids [3 0 R 4 0 R 5 0 R 6 0 R 7 0 R] >>".into(),
    ];
    for i in 0..5 {
        objects.push(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 650] \
             /Resources << /Font << /F1 8 0 R >> /XObject << /Im 9 0 R >> >> \
             /Contents {} 0 R >>",
            10 + i,
        ));
    }
    let mut text = "BT /F1 15 Tf 18 TL 30 610 Td (Text on the first page.) Tj\n".to_owned();
    for i in 2..=25 {
        writeln!(text, "T* (Source line {i}) Tj").unwrap();
    }
    text.push_str("T* (End of the first page.) Tj ET");
    let image = "q 40 0 0 40 30 420 cm /Im Do Q";
    objects.extend([
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into(),
        stream(
            "00>",
            "/Type /XObject /Subtype /Image /Width 1 /Height 1 \
                         /ColorSpace /DeviceGray /BitsPerComponent 8 /Filter /ASCIIHexDecode",
        ),
        stream(&text, ""),
        stream("", ""),
        stream(image, ""),
        stream(
            &format!("{image}\nBT /F1 15 Tf 30 610 Td (Mixed page text.) Tj ET"),
            "",
        ),
        stream("1 0 0 rg 30 420 40 40 re f", ""),
    ]);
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

fn jump(desk: &mut Desk, destination: &str) {
    desk.key(KeyCode::Char('g'));
    assert!(desk.shows("Go to page"));
    desk.typed(destination);
    desk.key(KeyCode::Enter);
}

#[test]
fn pdf_library_opens_navigates_and_resumes_in_the_terminal() {
    let _serial = PDF_UI_TEST.lock().unwrap_or_else(|e| e.into_inner());
    // Nix builds both this desk and the real sandboxed helper with the pinned library.
    if option_env!("WROS_PDFIUM_LIB").is_none() {
        return;
    }
    let data = tempfile::tempdir().unwrap();
    let library = data.path().join("Commonplace");
    let cache = data.path().join("cache");
    let profile = data.path().join("profile");
    let sampler = data.path().join("Sampler.pdf");
    fs::write(&sampler, sample_pdf(true)).unwrap();
    let unlabelled = data.path().join("Unlabelled.pdf");
    fs::write(&unlabelled, sample_pdf(false)).unwrap();
    let encrypted = data.path().join("Encrypted.pdf");
    fs::write(
        &encrypted,
        include_bytes!("../../tests/fixtures/pdf-password.pdf"),
    )
    .unwrap();
    let unsupported = data.path().join("Unsupported.pdf");
    fs::write(&unsupported, "Invalid file claiming to be a PDF").unwrap();
    let epub = data.path().join("Tide.epub");
    write_test_epub(
        &epub,
        "Tide",
        "Rao, Mira",
        "",
        &[("ch.xhtml", "<p>Follow the tide.</p>")],
    );
    let mut store = PagedBrain::open_library(&library, &cache).unwrap();
    let mut media = None;
    for (title, files) in [
        ("A PDF sampler", &[&sampler][..]),
        ("Mixed edition", &[&encrypted, &unsupported, &epub][..]),
        ("Unlabelled pages", &[&unlabelled][..]),
    ] {
        let key = store
            .create_work(
                Place::default(),
                Edition::new(bibliography_for_work(Builtin::Book, title, &[]), 0),
            )
            .unwrap();
        for source in files {
            let attached = store.attach_media(key, source).unwrap();
            if *source == &sampler {
                media = Some(attached);
            }
        }
    }
    drop(store);
    let media = media.unwrap();
    // The existing content-addressed attachment is all the reader has.
    fs::remove_file(&sampler).unwrap();
    let stored = library.join("files").join(&media.sha256);
    assert!(stored.is_file());

    let open = |width, height| {
        let mut desk = Desk::open(book("pdf-terminal", true), width, height);
        desk.app
            .commonplace
            .set_paths(library.clone(), cache.clone());
        desk.app.commonplace.set_epub_data_dir(profile.clone());
        desk.app.set_pdf_data_dir(profile.clone());
        desk.press(key_named("Super+2"));
        desk
    };

    let mut desk = open(80, 24);
    desk.keys(&[KeyCode::Enter, KeyCode::Enter]);
    wait_for(&mut desk, "Text on the first page.");
    assert!(desk.shows("File page 1 of 5"));
    assert!(desk.shows("PDF page label · iv"));
    assert!(!desk.shows("End of the first page."));
    desk.key(KeyCode::End);
    assert!(desk.shows("End of the first page."));
    desk.key(KeyCode::Home);
    assert!(desk.shows("Text on the first page."));
    desk.key(KeyCode::F(1));
    assert_eq!(help_topic(&desk), Some("read-a-pdf"));
    desk.key(KeyCode::F(1));

    jump(&mut desk, "0");
    assert!(desk.app.msg.contains("Enter a file page from 1 to 5"));
    desk.key(KeyCode::Esc);
    jump(&mut desk, "iv");
    wait_for(&mut desk, "Choose a file page with this PDF label");
    assert!(desk.shows("File page 1 of 5 · PDF page label iv"));
    assert!(desk.shows("File page 2 of 5 · PDF page label iv"));
    desk.keys(&[KeyCode::Down, KeyCode::Enter]);
    wait_for(&mut desk, "Blank page.");
    assert!(desk.shows("File page 2 of 5"));
    desk.keys(&[KeyCode::Char('B'), KeyCode::Enter]);
    assert!(desk.app.msg.contains("PDF bookmark saved"));

    jump(&mut desk, "label:12");
    wait_for(&mut desk, "This appears to be an image-only page.");
    assert!(desk.shows("File page 3 of 5"));
    desk.key(KeyCode::Right);
    wait_for(&mut desk, "Mixed page text.");
    assert!(desk.shows("This page also contains images."));
    jump(&mut desk, "5");
    wait_for(&mut desk, "No usable text on this page.");
    desk.key(KeyCode::Esc);
    drop(desk);

    let mut desk = open(120, 35);
    desk.keys(&[KeyCode::Enter, KeyCode::Enter]);
    wait_for(&mut desk, "No usable text on this page.");
    assert!(desk.shows("File page 5 of 5"));
    desk.key(KeyCode::Char('b'));
    assert!(desk.shows("File page 2 of 5 · Page 2"));
    desk.key(KeyCode::Char('e'));
    desk.key(KeyCode::Backspace);
    desk.typed("2 (between sections)");
    desk.key(KeyCode::Enter);
    assert!(desk.shows("between sections"));
    desk.key(KeyCode::Enter);
    wait_for(&mut desk, "Blank page.");
    desk.keys(&[KeyCode::Char('b'), KeyCode::Delete]);
    assert!(desk.shows("Remove bookmark?"));
    desk.key(KeyCode::Enter);
    assert!(desk.shows("No PDF bookmarks yet"));
    desk.keys(&[
        KeyCode::Esc,
        KeyCode::Esc,
        KeyCode::Esc,
        KeyCode::Down,
        KeyCode::Enter,
        KeyCode::Enter,
    ]);
    assert!(desk.shows("Choose an attachment"));
    assert!(desk.shows("PDF · Encrypted.pdf"));
    assert!(desk.shows("EPUB · Tide.epub"));
    desk.key(KeyCode::F(1));
    assert_eq!(help_topic(&desk), Some("read-a-pdf"));
    desk.key(KeyCode::F(1));
    desk.key(KeyCode::Enter);
    wait_for(&mut desk, "This PDF is encrypted and requires a password.");
    desk.keys(&[KeyCode::Esc, KeyCode::Enter, KeyCode::Down, KeyCode::Enter]);
    wait_for(&mut desk, "This PDF is damaged or unsupported.");
    desk.keys(&[KeyCode::Esc, KeyCode::Enter, KeyCode::End, KeyCode::Enter]);
    wait_for_epub_text(&mut desk, "Follow the tide.");
    desk.keys(&[
        KeyCode::Esc,
        KeyCode::Esc,
        KeyCode::Down,
        KeyCode::Enter,
        KeyCode::Enter,
    ]);
    wait_for(&mut desk, "Text on the first page.");
    assert!(!desk.shows("PDF page label ·"));
    jump(&mut desk, "label:1");
    wait_for(&mut desk, "No such PDF page label.");
    assert!(desk.shows("File page 1 of 5"));

    let mut changed = fs::read(&stored).unwrap();
    changed[0] ^= 1;
    fs::write(stored, changed).unwrap();
    desk.keys(&[
        KeyCode::Esc,
        KeyCode::Esc,
        KeyCode::Home,
        KeyCode::Enter,
        KeyCode::Enter,
    ]);
    wait_for(
        &mut desk,
        "The stored attachment differs from its fingerprint",
    );
}

#[test]
fn pdf_search_selection_copy_and_eviction_in_the_terminal() {
    let _serial = PDF_UI_TEST.lock().unwrap_or_else(|e| e.into_inner());
    if option_env!("WROS_PDFIUM_LIB").is_none() {
        return;
    }
    let data = tempfile::tempdir().unwrap();
    let library = data.path().join("Commonplace");
    let cache = data.path().join("cache");
    let profile = data.path().join("profile");

    let sampler = data.path().join("Sampler.pdf");
    fs::write(&sampler, sample_pdf(true)).unwrap();

    let hyphens = data.path().join("HardHyphens.pdf");
    fs::write(
        &hyphens,
        include_bytes!("../../docs/superpowers/specs/pdf-fixtures/07-hard-hyphen-break.pdf"),
    )
    .unwrap();

    let mut store = PagedBrain::open_library(&library, &cache).unwrap();
    for (title, file) in [("A PDF sampler", &sampler), ("Hyphen fixture", &hyphens)] {
        let key = store
            .create_work(
                Place::default(),
                Edition::new(bibliography_for_work(Builtin::Book, title, &[]), 0),
            )
            .unwrap();
        store.attach_media(key, file).unwrap();
    }
    drop(store);

    let mut desk = Desk::open(book("pdf-text", true), 80, 24);
    desk.app
        .commonplace
        .set_paths(library.clone(), cache.clone());
    desk.app.commonplace.set_epub_data_dir(profile.clone());
    desk.app.set_pdf_data_dir(profile.clone());
    desk.press(key_named("Super+2"));

    // Open Sampler.pdf and jump to page 4 (Mixed page text.).
    desk.keys(&[KeyCode::Enter, KeyCode::Enter]);
    wait_for(&mut desk, "Text on the first page.");
    jump(&mut desk, "4");
    wait_for(&mut desk, "Mixed page text.");
    assert!(desk.app.pdf_cache_len() <= 2);

    // Ctrl-F searches starting on the current page (page 4) and reports skipped no-text pages.
    desk.press(key_named("Ctrl-F"));
    assert!(desk.shows("Find in book"));
    desk.typed("page");
    desk.key(KeyCode::Enter);
    wait_for(&mut desk, "3 pages without usable text skipped");
    // Enter jumps to the first match (on page 4), n steps forward to page 1, Shift-N steps back.
    desk.key(KeyCode::Enter);
    wait_for(&mut desk, "Mixed page text.");
    desk.key(KeyCode::Char('n'));
    wait_for(&mut desk, "Text on the first page.");
    assert!(desk.app.pdf_cache_len() <= 2);
    desk.press(key_named("Shift-N"));
    wait_for(&mut desk, "Mixed page text.");
    assert!(desk.app.pdf_cache_len() <= 2);

    // Return to library and open Hyphen fixture (07-hard-hyphen-break.pdf).
    desk.keys(&[
        KeyCode::Esc,
        KeyCode::Esc,
        KeyCode::Down,
        KeyCode::Enter,
        KeyCode::Enter,
    ]);
    wait_for(&mut desk, "self-contained");

    // Search alias: "internationalization" matches "interna-tionalization".
    desk.press(key_named("Ctrl-F"));
    desk.typed("internationalization");
    desk.key(KeyCode::Enter);
    wait_for(&mut desk, "1 match");
    desk.key(KeyCode::Enter);
    wait_for(&mut desk, "interna-tionalization");

    // Mid-line literal hyphen does NOT match unhyphenated "selfcontained".
    desk.press(key_named("Ctrl-F"));
    desk.typed("selfcontained");
    desk.key(KeyCode::Enter);
    wait_for(&mut desk, "No matches");
    desk.key(KeyCode::Esc);

    // Enter select mode (v), test one-page boundary at start of page, then select text and copy.
    desk.key(KeyCode::Char('v'));
    desk.press(key_named("Shift-←"));
    assert!(
        desk.app.msg.contains("Selection is limited to one page."),
        "expected boundary notice: {:?}",
        desk.rows()
    );
    // Select across several words with Shift+Down and Shift+Right.
    desk.press(key_named("Shift-↓"));
    desk.press(key_named("Shift-→"));
    desk.press(key_named("Shift-→"));
    let selected = desk
        .app
        .pdf_selection_copy()
        .expect("selection should copy text");
    assert!(!selected.is_empty());
    let anchor_before = desk
        .app
        .pdf_selection_anchor()
        .expect("selection should have anchor geometry");
    assert!(!anchor_before.rects.is_empty());

    // Ctrl-C copies selection to clipboard.
    desk.press(key_named("Ctrl-C"));
    assert!(
        desk.app.msg.contains("Copied"),
        "expected copy confirmation, got {:?}",
        desk.app.msg
    );

    // Opening and cancelling search with Esc leaves the active selection and anchor intact.
    desk.press(key_named("Ctrl-F"));
    desk.typed("well-known");
    desk.key(KeyCode::Esc);
    assert_eq!(
        desk.app.pdf_selection_copy().as_deref(),
        Some(selected.as_str())
    );
    assert_eq!(desk.app.pdf_selection_anchor(), Some(anchor_before.clone()));

    // Evicting cached pages and redrawing/reloading keeps selection stable.
    desk.app.pdf_evict_non_current_pages();
    assert!(desk.app.pdf_cache_len() <= 1);
    assert_eq!(
        desk.app.pdf_selection_copy().as_deref(),
        Some(selected.as_str())
    );
    assert_eq!(desk.app.pdf_selection_anchor(), Some(anchor_before.clone()));

    // CR249-046: evict the page that owns the selection too and reload it so
    // selection rehydration from source offsets is genuinely exercised.
    desk.app.pdf_evict_all_pages_and_reload();
    assert_eq!(desk.app.pdf_cache_len(), 0);
    // The selection keeps its own copy of the text, so Ctrl-C still works while the
    // page reloads.
    assert_eq!(
        desk.app.pdf_selection_copy().as_deref(),
        Some(selected.as_str())
    );
    // The screen still holds the old frame, so wait for the page itself to come back.
    let until = Instant::now() + Duration::from_secs(60);
    while desk.app.pdf_cache_len() == 0 {
        desk.app.tick_deck();
        desk.draw();
        assert!(Instant::now() < until, "page never reloaded");
        std::thread::sleep(Duration::from_millis(10));
    }
    wait_for(&mut desk, "self-contained");
    assert_eq!(desk.app.pdf_cache_len(), 1);
    assert_eq!(
        desk.app.pdf_selection_copy().as_deref(),
        Some(selected.as_str())
    );
    assert_eq!(desk.app.pdf_selection_anchor(), Some(anchor_before));
}

fn rotated_cropped_pdf() -> Vec<u8> {
    use std::fmt::Write;

    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        "<< /Type /Pages /Count 1 /Kids [3 0 R] >>".to_owned(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 320 480] /CropBox [20 40 220 440] /Rotate 90 \
         /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>"
            .to_owned(),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_owned(),
        stream(
            "0.2 0.4 0.8 rg 30 340 80 40 re f\n0 0 0 rg BT /F1 16 Tf 40 260 Td (Rotated estuary text.) Tj ET",
            "",
        ),
    ];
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

fn draw_graphical(desk: &mut Desk) -> crate::display::FramePictures {
    let mut pictures = crate::display::FramePictures::new();
    desk.term
        .draw(|f| {
            crate::ui::draw_with_pictures(f, &mut desk.app, None, Some(&mut pictures));
        })
        .unwrap();
    pictures
}

fn key_graphical(desk: &mut Desk, code: KeyCode) -> crate::display::FramePictures {
    if on_key(
        &mut desk.app,
        KeyEvent::new(code, KeyModifiers::NONE),
        &mut desk.armed,
    ) {
        desk.left = true;
    }
    draw_graphical(desk)
}

fn wait_for_tile(desk: &mut Desk) -> crate::display::FramePictures {
    let until = Instant::now() + Duration::from_secs(60);
    loop {
        desk.app.tick_deck();
        let pictures = draw_graphical(desk);
        if pictures
            .iter()
            .any(|p| matches!(p.kind, wros_wayland::image::PlacementKind::Tile { .. }))
        {
            return pictures;
        }
        assert!(
            Instant::now() < until,
            "Timed out waiting for PDF tile: {:?}",
            desk.rows()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn pdf_original_page_renders_rotated_tile_selects_and_switches_views() {
    let _serial = PDF_UI_TEST.lock().unwrap_or_else(|e| e.into_inner());
    if option_env!("WROS_PDFIUM_LIB").is_none() {
        return;
    }
    let data = tempfile::tempdir().unwrap();
    let library = data.path().join("Commonplace");
    let cache = data.path().join("cache");
    let profile = data.path().join("profile");
    let pdf_path = data.path().join("Rotated.pdf");
    fs::write(&pdf_path, rotated_cropped_pdf()).unwrap();

    let mut store = PagedBrain::open_library(&library, &cache).unwrap();
    let key = store
        .create_work(
            Place::default(),
            Edition::new(
                bibliography_for_work(Builtin::Book, "Rotated sample", &[]),
                0,
            ),
        )
        .unwrap();
    store.attach_media(key, &pdf_path).unwrap();
    drop(store);

    let open = || {
        let mut desk = Desk::open(book("pdf-original", true), 100, 30);
        desk.app
            .commonplace
            .set_paths(library.clone(), cache.clone());
        desk.app.commonplace.set_epub_data_dir(profile.clone());
        desk.app.set_pdf_data_dir(profile.clone());
        desk.press(key_named("Super+2"));
        desk.keys(&[KeyCode::Enter, KeyCode::Enter]);
        desk
    };

    let mut desk = open();
    let pictures = wait_for_tile(&mut desk);
    assert!(desk.shows("Original page · Fit"));
    let Some((tile_x, tile_y, tile_w, tile_h)) = pictures.iter().find_map(|p| match &p.kind {
        wros_wayland::image::PlacementKind::Tile { x, y, bitmap } => {
            let (w, h) = bitmap.size();
            Some((*x, *y, w as i32, h as i32))
        }
        _ => None,
    }) else {
        panic!("expected a rendered PDF tile");
    };
    assert!(
        tile_w > tile_h,
        "90-degree rotated page should be landscape"
    );

    // Drag across the rotated tile to select text by pointer.
    let mut table = wros_wayland::surface::SurfaceTable::new();
    let window = table
        .open_window(
            wros_wayland::WindowConfig::new("wros.grimoire", "Grimoire"),
            wros_wayland::PixelSize {
                width: 800,
                height: 480,
            },
        )
        .unwrap();
    let start_px = (tile_x + tile_w / 3, tile_y + tile_h / 4);
    let end_px = (tile_x + tile_w * 2 / 3, tile_y + tile_h * 3 / 4);
    let cell = wros_wayland::CellPos {
        column: 10,
        row: 10,
    };
    desk.app
        .on_read_pdf_pointer(&wros_wayland::WindowEvent::PointerMove {
            window,
            cell,
            pixel: start_px,
        });
    assert!(
        desk.app
            .on_read_pdf_pointer(&wros_wayland::WindowEvent::PointerButton {
                window,
                button: wros_wayland::PointerButton::Left,
                pressed: true,
                cell,
            })
    );
    desk.app
        .on_read_pdf_pointer(&wros_wayland::WindowEvent::PointerMove {
            window,
            cell,
            pixel: end_px,
        });
    assert!(
        desk.app
            .on_read_pdf_pointer(&wros_wayland::WindowEvent::PointerButton {
                window,
                button: wros_wayland::PointerButton::Left,
                pressed: false,
                cell,
            })
    );
    let span = desk.app.pdf_selected_span();
    assert!(
        span.is_some(),
        "pointer drag should select a source glyph span"
    );
    let selected = desk.app.pdf_selected_text().unwrap_or_default();
    assert!(!selected.is_empty());

    let quote = desk
        .app
        .pdf_quote_context(true)
        .expect("selected PDF passage");
    let snap = quote
        .selection
        .expect("capture should use the same source span");
    assert_eq!(snap.rotation, 90);
    assert_eq!(snap.raw_quote, selected);

    // Selection overlay tint appears on Original page.
    let pictures = draw_graphical(&mut desk);
    assert!(
        pictures
            .iter()
            .any(|p| matches!(p.kind, wros_wayland::image::PlacementKind::Tint { .. }))
    );

    // Zoom in and reset.
    let _ = key_graphical(&mut desk, KeyCode::Char('+'));
    assert!(desk.shows("Original page · 125%"));
    let _ = key_graphical(&mut desk, KeyCode::Char('0'));
    assert!(desk.shows("Original page · Fit"));

    // Copy preserves selected text.
    let _ = key_graphical(&mut desk, KeyCode::Char('y'));
    assert_eq!(desk.app.clip, selected);

    // Switch to Fitted text: preserves exact same source span and retires tiles.
    let pictures = key_graphical(&mut desk, KeyCode::Char('o'));
    assert!(pictures.is_empty());
    assert!(desk.shows("Fitted text"));
    assert_eq!(desk.app.pdf_selected_span(), span);
    assert_eq!(
        desk.app.pdf_selected_text().as_deref(),
        Some(selected.as_str())
    );

    // Esc clears selection before leaving the PDF.
    let _ = key_graphical(&mut desk, KeyCode::Esc);
    assert!(desk.app.pdf_selected_span().is_none());
    assert!(desk.shows("File page 1 of 1"));
    let _ = key_graphical(&mut desk, KeyCode::Esc);
    drop(desk);

    // Reopen in graphical mode: remembers Fitted text preference.
    let mut desk = open();
    wait_for(&mut desk, "Rotated estuary text.");
    let pictures = draw_graphical(&mut desk);
    assert!(pictures.is_empty());
    assert!(desk.shows("Fitted text"));

    // Switch back to Original page and verify retirement clears tiles.
    let _ = key_graphical(&mut desk, KeyCode::Char('o'));
    let pictures = wait_for_tile(&mut desk);
    assert!(!pictures.is_empty());
    desk.app.retire_paired_reader_pictures();
    // CR249-047: draw immediately before polling worker results and assert old tile is gone.
    let after_retire = draw_graphical(&mut desk);
    assert!(
        !after_retire
            .iter()
            .any(|p| matches!(p.kind, wros_wayland::image::PlacementKind::Tile { .. })),
        "retiring paired reader pictures must clear cached PDF tiles immediately"
    );
    let _ = key_graphical(&mut desk, KeyCode::Esc);
}
