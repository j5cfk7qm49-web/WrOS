use grimoire_brain::bounded_store::PagedBrain;
use grimoire_brain::epub_reference::{ParsedEpubNote, parse_note_body};
use grimoire_brain::library::{Edition, bibliography_for_work};
use grimoire_brain::model::{Builtin, Place};

use super::*;
use crate::app::outline::DeskView;

const PASSAGE: &str = "<p>The tide turned along the bank.</p><p>Quiet water followed.</p>";

fn palette(desk: &mut Desk, name: &str) {
    desk.press(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::CONTROL));
    assert!(matches!(desk.app.overlay, Overlay::Palette { .. }));
    desk.typed(name);
    desk.key(KeyCode::Enter);
}

fn shift(desk: &mut Desk, code: KeyCode) {
    desk.press(KeyEvent::new(code, KeyModifiers::SHIFT));
}

fn settle(desk: &mut Desk) {
    for _ in 0..60 {
        desk.app.tick_deck();
        desk.draw();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

fn open_in_outline(desk: &mut Desk, row: &str) {
    desk.app.switch_desk_view(DeskView::Outline);
    desk.draw();
    assert!(desk.shows(row), "Outline rows: {:?}", desk.rows());
}

#[test]
fn epub_capture_opens_its_source_and_every_unsure_case_asks_the_writer() {
    let data = tempfile::tempdir().unwrap();
    let library = data.path().join("Commonplace");
    let cache = data.path().join("cache");
    let v1 = data.path().join("estuary.epub");
    let v2 = data.path().join("estuary-revised.epub");
    // The saved words open two paragraphs; only their context tells them apart.
    write_test_epub(
        &v1,
        "Along the Estuary",
        "Rao, Mira",
        "",
        &[
            (
                "ch1.xhtml",
                &format!("{PASSAGE}<p>The tide turned along the mill race.</p>"),
            ),
            ("ch2.xhtml", "<p>Second chapter.</p>"),
        ],
    );
    write_test_epub(
        &v2,
        "Along the Estuary",
        "Rao, Mira",
        "",
        &[
            (
                "ch1.xhtml",
                "<p>A new foreword.</p><p>The tide rose along the bank.</p>",
            ),
            ("ch2.xhtml", "<p>Second chapter.</p>"),
        ],
    );
    let (edition, media) = {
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
        let media = store.attach_media(key, &v1).unwrap();
        (key, media)
    };

    let mut desk = Desk::open(book("epub-capture", true), 100, 30);
    desk.app
        .commonplace
        .set_paths(library.clone(), cache.clone());
    desk.app
        .commonplace
        .set_epub_data_dir(data.path().join("profile"));
    desk.app.switch_desk_view(DeskView::Read);
    desk.draw();
    desk.key(KeyCode::Enter);
    desk.key(KeyCode::Enter);
    wait_for_epub_text(&mut desk, "The tide turned");

    // A highlight needs a selection first.
    palette(&mut desk, "Save highlight to Brain");
    assert!(desk.app.msg.contains("Select words in the book first"));

    // Ctrl-K › Save highlight to Brain, a note, Enter.
    select_words(&mut desk, 7);
    palette(&mut desk, "Save highlight to Brain");
    assert!(desk.shows("Save highlight to Brain"), "{:?}", desk.rows());
    desk.key(KeyCode::F(1));
    assert!(desk.shows("Read an EPUB"), "{:?}", desk.rows());
    desk.key(KeyCode::Esc);
    assert!(desk.shows("Tab Next field"), "{:?}", desk.rows());
    desk.typed("Tide note");
    desk.key(KeyCode::Enter);
    assert_eq!(desk.app.msg, "Saved to Brain.");

    let highlight = {
        let store = desk.app.commonplace.store_for_test();
        let rows = store.epub_references_for_media(&media.sha256).unwrap();
        assert_eq!(rows.len(), 1);
        let highlight = rows
            .iter()
            .find(|row| row.reference.is_highlight())
            .expect("highlight")
            .clone();
        assert_eq!(highlight.user_note, "Tide note");
        assert_eq!(highlight.reference.saved_quote(), Some("The tide"));
        assert_eq!(highlight.reference.target.edition, edition);
        highlight
    };

    // Open source from Outline, at another width: the same words come back
    // selected, the first sentence and not the second.
    open_in_outline(&mut desk, "Tide note");
    assert!(desk.shows("EPUB · Section 1"));
    desk.term.backend_mut().resize(80, 24);
    shift(&mut desk, KeyCode::Char('O'));
    assert_eq!(desk.app.desk_view, DeskView::Read, "{}", desk.app.msg);
    wait_for_epub_text(&mut desk, "The tide turned");
    settle(&mut desk);
    assert_eq!(desk.app.msg, "Opened the saved highlight.");

    // The text projection changed (another reader version): the endpoints no
    // longer hold, but the words and their context occur once, so the passage
    // is found again and the saved record is left alone.
    let mut stale = highlight.reference.clone();
    stale.locator.start.version += 1;
    if let Some(span) = &mut stale.locator.span {
        span.end.version += 1;
    }
    desk.app
        .commonplace
        .store_for_test()
        .update_epub_capture(highlight.node, &highlight.user_note, &stale)
        .unwrap();
    let before = desk
        .app
        .commonplace
        .store_for_test()
        .note(highlight.node)
        .unwrap();
    open_in_outline(&mut desk, "Tide note");
    shift(&mut desk, KeyCode::Char('O'));
    wait_for_epub_text(&mut desk, "The tide turned");
    settle(&mut desk);
    assert_eq!(
        desk.app.msg,
        "Found the saved passage again. The saved note was not changed."
    );
    assert_eq!(
        desk.app
            .commonplace
            .store_for_test()
            .note(highlight.node)
            .unwrap(),
        before
    );

    // With less context the same words fit twice: nothing is guessed.
    if let Some(span) = &mut stale.locator.span {
        span.suffix = " turned along the".into();
    }
    desk.app
        .commonplace
        .store_for_test()
        .update_epub_capture(highlight.node, &highlight.user_note, &stale)
        .unwrap();
    let before = desk
        .app
        .commonplace
        .store_for_test()
        .note(highlight.node)
        .unwrap();
    open_in_outline(&mut desk, "Tide note");
    shift(&mut desk, KeyCode::Char('O'));
    wait_for_epub_text(&mut desk, "Could not find the saved passage exactly once");
    assert!(desk.shows("> The tide"));
    assert!(desk.shows("t Open Contents · n Choose a new target"));
    desk.key(KeyCode::Esc);
    assert_eq!(desk.app.msg, "Kept the saved source as it was.");
    assert_eq!(
        desk.app
            .commonplace
            .store_for_test()
            .note(highlight.node)
            .unwrap(),
        before
    );

    // Missing bytes: the note stays readable and says what is needed.
    let attachment = desk
        .app
        .commonplace
        .store_for_test()
        .epub_attachments(edition)
        .unwrap()
        .remove(0);
    let mut stored = vec![library.join("files").join(&media.sha256)];
    stored.extend(attachment.filed_path.map(|path| library.join(path)));
    let away = data.path().join("away");
    fs::create_dir_all(&away).unwrap();
    for (index, path) in stored.iter().enumerate() {
        if path.exists() {
            fs::rename(path, away.join(index.to_string())).unwrap();
        }
    }
    open_in_outline(&mut desk, "Tide note");
    shift(&mut desk, KeyCode::Char('O'));
    assert_eq!(desk.app.desk_view, DeskView::Outline);
    assert!(
        desk.app
            .msg
            .contains("stored EPUB of Along the Estuary is missing")
            && desk.app.msg.contains(&media.sha256[..12])
            && desk.app.msg.contains("note and quote are intact"),
        "{}",
        desk.app.msg
    );
    assert!(desk.shows("Tide note"));

    // The file returns: the saved capture opens again.
    for (index, path) in stored.iter().enumerate() {
        let parked = away.join(index.to_string());
        if parked.exists() {
            fs::rename(parked, path).unwrap();
        }
    }
    {
        let store = desk.app.commonplace.store_for_test();
        store
            .update_epub_capture(highlight.node, &highlight.user_note, &highlight.reference)
            .unwrap();
    }
    shift(&mut desk, KeyCode::Char('O'));
    assert_eq!(desk.app.desk_view, DeskView::Read, "{}", desk.app.msg);
    wait_for_epub_text(&mut desk, "The tide turned");
    settle(&mut desk);
    assert_eq!(desk.app.msg, "Opened the saved highlight.");

    // Different bytes: never moved without the writer. Choose a new target.
    let revised = {
        let store = desk.app.commonplace.store_for_test();
        let revised = store.attach_media(edition, &v2).unwrap();
        let mut current = store.edition(edition).unwrap().unwrap();
        current.files.retain(|file| file.sha256 == revised.sha256);
        store.save_edition(edition, current).unwrap();
        revised
    };
    open_in_outline(&mut desk, "Tide note");
    shift(&mut desk, KeyCode::Char('O'));
    wait_for_epub_text(&mut desk, "is a different file now");
    assert!(desk.shows("> The tide"));
    desk.key(KeyCode::Char('n'));
    wait_for_epub_text(&mut desk, "A new foreword.");
    assert!(desk.shows("Enter Save new target"));
    desk.key(KeyCode::Esc);
    assert_eq!(desk.app.msg, "Kept the saved source as it was.");
    let unchanged = desk
        .app
        .commonplace
        .store_for_test()
        .note(highlight.node)
        .unwrap()
        .unwrap();
    assert!(matches!(
        parse_note_body(&unchanged),
        ParsedEpubNote::Valid { reference, .. } if reference.target.media_sha256 == media.sha256
    ));

    open_in_outline(&mut desk, "Tide note");
    shift(&mut desk, KeyCode::Char('O'));
    wait_for_epub_text(&mut desk, "is a different file now");
    desk.key(KeyCode::Char('n'));
    wait_for_epub_text(&mut desk, "A new foreword.");
    select_words(&mut desk, 5);
    desk.key(KeyCode::Enter);
    assert_eq!(desk.app.msg, "Saved the Brain note's new target.");
    let moved = desk
        .app
        .commonplace
        .store_for_test()
        .note(highlight.node)
        .unwrap()
        .unwrap();
    let ParsedEpubNote::Valid {
        user_note,
        reference,
        ..
    } = parse_note_body(&moved)
    else {
        panic!("expected a valid EPUB note");
    };
    assert_eq!(user_note, "Tide note");
    assert_eq!(reference.target.media_sha256, revised.sha256);
    assert_eq!(reference.target.edition, edition);
    assert_eq!(reference.capture, highlight.reference.capture);
    assert!(reference.is_highlight());

    // Ctrl-K › Add note to Brain… saves the current place as its own item.
    palette(&mut desk, "Add note to Brain");
    assert!(desk.shows("Add note to Brain…"), "{:?}", desk.rows());
    desk.typed("Place note");
    desk.key(KeyCode::Enter);
    assert_eq!(desk.app.msg, "Saved to Brain.");
    let store = desk.app.commonplace.store_for_test();
    let rows = store.epub_references_for_media(&revised.sha256).unwrap();
    assert_eq!(rows.len(), 2);
    let place = rows
        .iter()
        .find(|row| row.user_note == "Place note")
        .expect("place note");
    assert!(!place.reference.is_highlight());
    assert_eq!(place.reference.saved_quote(), None);
}
