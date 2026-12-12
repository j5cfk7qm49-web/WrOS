use std::time::{Duration, Instant};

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
    let until = Instant::now() + Duration::from_secs(8);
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
