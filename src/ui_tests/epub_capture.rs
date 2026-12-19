use grimoire_brain::bounded_store::PagedBrain;
use grimoire_brain::epub_reference::{ParsedEpubNote, parse_note_body};
use grimoire_brain::library::{Edition, bibliography_for_work};
use grimoire_brain::model::{Builtin, Place};

use super::*;
use crate::app::outline::DeskView;

const PASSAGE: &str = "<p>The tide turned along the bank.</p><p>Quiet water followed.</p>";

fn assert_selected_in_bank_paragraph(desk: &Desk, expected: &str) {
    assert!(desk.app.epub_has_selection(), "expected active selection");
    let (block_text, selected) = desk
        .app
        .epub_selection_text()
        .expect("single-block selection text");
    assert!(
        block_text.contains("along the bank"),
        "expected selection in bank paragraph, got: {block_text:?}"
    );
    assert_eq!(selected, expected);
}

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
    assert_selected_in_bank_paragraph(&desk, "The tide");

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
    assert_selected_in_bank_paragraph(&desk, "The tide");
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

/// The reader's non-colour cue for a saved Brain mark, in the margin of its line.
const MARK: char = '▌';

fn marked(desk: &Desk, text: &str) -> bool {
    desk.rows().iter().any(|row| {
        row.find(text)
            .is_some_and(|at| row[..at].trim_end().ends_with(MARK))
    })
}

struct Shelf {
    /// Keeps the Library and the EPUB on disk until the test ends.
    _data: tempfile::TempDir,
    edition: grimoire_brain::library::EditionKey,
    hash: String,
}

/// One book in a fresh Library, open in read with its first section showing.
fn open_estuary(name: &str, desk_size: (u16, u16)) -> (Shelf, Desk) {
    let data = tempfile::tempdir().unwrap();
    let library = data.path().join("Commonplace");
    let cache = data.path().join("cache");
    let epub = data.path().join("estuary.epub");
    write_test_epub(
        &epub,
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
    let (edition, hash) = {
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
        (key, store.attach_media(key, &epub).unwrap().sha256)
    };
    let mut desk = Desk::open(book(name, true), desk_size.0, desk_size.1);
    desk.app.commonplace.set_paths(library, cache);
    desk.app
        .commonplace
        .set_epub_data_dir(data.path().join("profile"));
    desk.app.switch_desk_view(DeskView::Read);
    desk.draw();
    desk.key(KeyCode::Enter);
    desk.key(KeyCode::Enter);
    wait_for_epub_text(&mut desk, "The tide turned");
    (
        Shelf {
            _data: data,
            edition,
            hash,
        },
        desk,
    )
}

/// Ctrl-K › Save highlight to Brain on "The tide", with a note.
fn save_tide_highlight(
    desk: &mut Desk,
    shelf: &Shelf,
) -> grimoire_brain::epub_reference::IndexedEpubReference {
    select_words(desk, 7);
    palette(desk, "Save highlight to Brain");
    desk.typed("Tide note");
    desk.key(KeyCode::Enter);
    assert_eq!(desk.app.msg, "Saved to Brain.");
    let rows = desk
        .app
        .commonplace
        .store_for_test()
        .epub_references_for_media(&shelf.hash)
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].reference.target.edition, shelf.edition);
    rows[0].clone()
}

fn saved_reference(
    desk: &mut Desk,
    node: grimoire_brain::model::NodeId,
) -> (String, grimoire_brain::epub_reference::EpubSourceReference) {
    let body = desk
        .app
        .commonplace
        .store_for_test()
        .note(node)
        .unwrap()
        .unwrap();
    let ParsedEpubNote::Valid {
        user_note,
        reference,
        ..
    } = parse_note_body(&body)
    else {
        panic!("expected a valid EPUB note: {body}");
    };
    (user_note, *reference)
}

#[test]
fn saved_epub_marks_follow_their_note_and_open_it_in_outline() {
    let (shelf, mut desk) = open_estuary("epub-marks-follow", (100, 30));
    assert!(!marked(&desk, "The tide turned"));
    let saved = save_tide_highlight(&mut desk, &shelf);
    settle(&mut desk);
    assert!(
        marked(&desk, "The tide turned along the bank"),
        "{:?}",
        desk.rows()
    );
    // The other paragraph with the same words is not marked.
    assert!(!marked(&desk, "The tide turned along the mill"));
    assert!(desk.shows("1 Brain mark"), "{:?}", desk.rows());

    // Close the book and open it again at another width: the mark is still there.
    desk.key(KeyCode::Esc);
    desk.term.backend_mut().resize(80, 24);
    desk.draw();
    desk.key(KeyCode::Enter);
    wait_for_epub_text(&mut desk, "The tide turned");
    settle(&mut desk);
    assert!(marked(&desk, "The tide turned along"), "{:?}", desk.rows());

    // The mark is underlined too, where the graphical session shows style.
    let buf = desk.term.backend().buffer();
    let (row, text) = desk
        .rows()
        .into_iter()
        .enumerate()
        .find(|(_, row)| row.contains("The tide turned along the bank"))
        .unwrap();
    let x = text[..text.find("The tide").unwrap()].chars().count() as u16;
    assert!(
        buf[(x, row as u16)]
            .modifier
            .contains(ratatui::style::Modifier::UNDERLINED)
    );

    // m lists the book's Brain marks with their words; o opens the note in Outline.
    desk.key(KeyCode::Char('m'));
    assert!(desk.shows("Brain marks"), "{:?}", desk.rows());
    assert!(desk.shows("The tide"));
    assert!(desk.shows("o Open note in Outline"));
    desk.key(KeyCode::Char('o'));
    assert_eq!(desk.app.desk_view, DeskView::Outline, "{}", desk.app.msg);
    assert!(desk.shows("Tide note"), "{:?}", desk.rows());

    // Removing the note from one place leaves the mark.
    let other = {
        let store = desk.app.commonplace.store_for_test();
        let other = store
            .create_note_with_text(Place::default(), "Estuary reading")
            .unwrap();
        store
            .move_note(
                saved.node,
                Place {
                    parent: Some(other),
                    after: None,
                },
            )
            .unwrap();
        other
    };
    assert!(other != saved.node);
    desk.app.switch_desk_view(DeskView::Read);
    wait_for_epub_text(&mut desk, "The tide turned");
    settle(&mut desk);
    assert!(marked(&desk, "The tide turned along"), "{:?}", desk.rows());

    // Deleting the note hides its mark, and restoring brings it back.
    let deletion = desk
        .app
        .commonplace
        .store_for_test()
        .delete_note(saved.node)
        .unwrap();
    settle(&mut desk);
    assert!(!marked(&desk, "The tide turned along"), "{:?}", desk.rows());
    assert!(!desk.shows("Brain mark"));
    desk.app
        .commonplace
        .store_for_test()
        .restore_deletion(deletion)
        .unwrap();
    settle(&mut desk);
    assert!(marked(&desk, "The tide turned along"), "{:?}", desk.rows());
}

#[test]
fn a_mark_that_no_longer_fits_its_words_is_not_drawn_and_offers_its_quote() {
    let (shelf, mut desk) = open_estuary("epub-marks-lost", (100, 30));
    let saved = save_tide_highlight(&mut desk, &shelf);
    settle(&mut desk);
    assert!(marked(&desk, "The tide turned along the bank"));

    // Another text projection, and context that fits both paragraphs.
    let mut stale = saved.reference.clone();
    stale.locator.start.version += 1;
    if let Some(span) = &mut stale.locator.span {
        span.end.version += 1;
        span.suffix = " turned along the".into();
    }
    desk.app
        .commonplace
        .store_for_test()
        .update_epub_capture(saved.node, &saved.user_note, &stale)
        .unwrap();
    settle(&mut desk);
    assert!(!marked(&desk, "The tide turned"), "{:?}", desk.rows());
    assert!(
        desk.shows("1 Brain mark not found here"),
        "{:?}",
        desk.rows()
    );

    desk.key(KeyCode::Char('m'));
    assert!(desk.shows("> The tide"), "{:?}", desk.rows());
    assert!(desk.shows("Not found exactly once in this section"));
    // Going to it never guesses a place: the writer decides.
    desk.key(KeyCode::Enter);
    wait_for_epub_text(&mut desk, "Could not find the saved passage exactly once");
    assert!(desk.shows("> The tide"));
    desk.key(KeyCode::Esc);
    assert_eq!(desk.app.msg, "Kept the saved source as it was.");
    assert!(!marked(&desk, "The tide turned"), "{:?}", desk.rows());
}

#[test]
fn shift_e_edits_an_epub_note_without_moving_its_target() {
    let (shelf, mut desk) = open_estuary("epub-shift-e", (100, 30));
    let saved = save_tide_highlight(&mut desk, &shelf);
    open_in_outline(&mut desk, "Tide note");
    shift(&mut desk, KeyCode::Char('E'));
    assert_eq!(desk.app.desk_view, DeskView::Outline);
    assert!(desk.shows("Edit Brain note"), "{:?}", desk.rows());
    assert!(desk.shows("EPUB highlight"));

    // Esc leaves the note as it was.
    desk.key(KeyCode::Esc);
    assert_eq!(saved_reference(&mut desk, saved.node).1, saved.reference);
    assert!(desk.shows("Tide note"));

    shift(&mut desk, KeyCode::Char('E'));
    desk.typed(" edited");
    desk.keys(&[KeyCode::Tab, KeyCode::Tab]);
    desk.typed(" (2nd ed.)");
    desk.key(KeyCode::Enter);
    assert_eq!(desk.app.msg, "EPUB source note updated.");
    let (user_note, reference) = saved_reference(&mut desk, saved.node);
    assert_eq!(user_note, "Tide note edited");
    assert_eq!(reference.display.title, "Along the Estuary (2nd ed.)");
    assert_eq!(reference.locator, saved.reference.locator);
    assert_eq!(reference.target, saved.reference.target);
    assert_eq!(reference.capture, saved.reference.capture);
    assert!(desk.shows("Tide note edited"), "{:?}", desk.rows());
    assert_eq!(
        desk.app
            .commonplace
            .store_for_test()
            .epub_references_for_media(&shelf.hash)
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn shift_r_previews_the_old_target_and_keeps_it_until_enter() {
    let (shelf, mut desk) = open_estuary("epub-shift-r", (100, 30));
    let saved = save_tide_highlight(&mut desk, &shelf);
    open_in_outline(&mut desk, "Tide note");
    let before = desk
        .app
        .commonplace
        .store_for_test()
        .note(saved.node)
        .unwrap();

    // Shift-R opens the saved passage as a preview; nothing moves yet.
    shift(&mut desk, KeyCode::Char('R'));
    assert_eq!(desk.app.desk_view, DeskView::Read, "{}", desk.app.msg);
    wait_for_epub_text(&mut desk, "The tide turned");
    settle(&mut desk);
    assert!(
        desk.app.msg.contains("Choose a new target"),
        "{}",
        desk.app.msg
    );
    assert!(desk.shows("Enter Save new target"), "{:?}", desk.rows());
    assert!(marked(&desk, "The tide turned along the bank"));
    assert_eq!(
        desk.app
            .commonplace
            .store_for_test()
            .note(saved.node)
            .unwrap(),
        before
    );
    desk.key(KeyCode::Esc);
    assert_eq!(desk.app.msg, "Kept the saved source as it was.");
    assert_eq!(
        desk.app
            .commonplace
            .store_for_test()
            .note(saved.node)
            .unwrap(),
        before
    );

    // Enter saves the new target: here the caret's place, with no words.
    open_in_outline(&mut desk, "Tide note");
    shift(&mut desk, KeyCode::Char('R'));
    wait_for_epub_text(&mut desk, "The tide turned");
    settle(&mut desk);
    desk.key(KeyCode::Char('v'));
    desk.key(KeyCode::Enter);
    assert_eq!(desk.app.msg, "Saved the Brain note's new target.");
    let (user_note, reference) = saved_reference(&mut desk, saved.node);
    assert_eq!(user_note, "Tide note");
    assert!(!reference.is_highlight());
    assert_eq!(reference.target, saved.reference.target);
    assert_eq!(reference.capture, saved.reference.capture);
    assert_eq!(reference.display.title, saved.reference.display.title);
}

#[test]
fn epub_capture_form_counts_as_a_modal_panel_for_the_desk() {
    let (_shelf, mut desk) = open_estuary("epub-capture-modal", (100, 30));
    assert!(!desk.app.pair_modal());
    select_words(&mut desk, 7);
    palette(&mut desk, "Save highlight to Brain");
    assert!(desk.shows("Save highlight to Brain"), "{:?}", desk.rows());
    assert!(
        desk.app.pair_modal(),
        "open EPUB capture form must report pair_modal() == true"
    );
    desk.key(KeyCode::Esc);
    assert!(!desk.app.pair_modal());
}

#[test]
fn saving_a_new_target_keeps_note_edits_made_while_choosing_it() {
    let (shelf, mut desk) = open_estuary("epub-retarget-keeps-edits", (100, 30));
    let saved = save_tide_highlight(&mut desk, &shelf);
    open_in_outline(&mut desk, "Tide note");
    shift(&mut desk, KeyCode::Char('R'));
    wait_for_epub_text(&mut desk, "The tide turned");
    settle(&mut desk);

    // While the writer chooses, the note's words and title change elsewhere.
    let mut edited = saved.reference.clone();
    edited.display.title = "Estuary, revised".into();
    desk.app
        .commonplace
        .store_for_test()
        .update_epub_capture(saved.node, "Tide note, edited in Outline", &edited)
        .unwrap();

    desk.key(KeyCode::Char('v'));
    desk.key(KeyCode::Enter);
    assert_eq!(desk.app.msg, "Saved the Brain note's new target.");
    let (user_note, reference) = saved_reference(&mut desk, saved.node);
    assert_eq!(user_note, "Tide note, edited in Outline");
    assert_eq!(reference.display.title, "Estuary, revised");
    assert!(!reference.is_highlight(), "the new target is still saved");
}

#[test]
fn nrev_143_002_saving_note_edit_preserves_new_target_saved_while_open() {
    let (shelf, mut desk) = open_estuary("epub-edit-keeps-retarget", (100, 30));
    let saved = save_tide_highlight(&mut desk, &shelf);
    open_in_outline(&mut desk, "Tide note");
    shift(&mut desk, KeyCode::Char('R'));
    wait_for_epub_text(&mut desk, "The tide turned");
    settle(&mut desk);

    // Switch back to Outline and open Shift-E while retarget is pending.
    desk.app
        .switch_desk_view(crate::app::outline::DeskView::Outline);
    shift(&mut desk, KeyCode::Char('E'));
    desk.typed(", revised");

    // Switch to Read, save a new point target with v then Enter.
    desk.app
        .switch_desk_view(crate::app::outline::DeskView::Read);
    desk.key(KeyCode::Char('v'));
    desk.key(KeyCode::Enter);
    assert_eq!(desk.app.msg, "Saved the Brain note's new target.");

    // Return to Outline and save the edited wording.
    desk.app
        .switch_desk_view(crate::app::outline::DeskView::Outline);
    desk.key(KeyCode::Enter);
    assert_eq!(desk.app.msg, "EPUB source note updated.");

    let (user_note, reference) = saved_reference(&mut desk, saved.node);
    assert!(
        user_note.contains("revised"),
        "expected edited note wording to persist, got: {user_note:?}"
    );
    assert!(
        !reference.is_highlight(),
        "expected the newly saved point target to survive saving Shift-E"
    );
}

#[test]
fn add_note_never_replaces_a_note_being_typed() {
    let (_shelf, mut desk) = open_estuary("epub-capture-no-replace", (100, 30));
    select_words(&mut desk, 7);
    palette(&mut desk, "Save highlight to Brain");
    desk.typed("Half a thought");
    palette(&mut desk, "Add note to Brain");
    assert!(
        desk.shows("Half a thought"),
        "the open note must stay: {:?} · {}",
        desk.rows(),
        desk.app.msg
    );
}
