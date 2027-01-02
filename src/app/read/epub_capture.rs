//! Saving EPUB highlights and notes to Brain, and **Open source** from Outline.

use grimoire_brain::bounded_store::PagedBrain;
use grimoire_brain::epub_reference::{EpubSourceReference, ParsedEpubNote, parse_note_body};

#[cfg(target_os = "linux")]
const OPEN_NOTE_FIRST: &str = "Finish or close the open Brain note first.";
#[cfg(target_os = "linux")]
const RETARGET_CHANGED: &str =
    "That Brain note changed while you chose. Its target was not changed. Press Shift-R again.";

/// Outline's row text for an EPUB capture: its words and where they came from.
pub(in crate::app) fn outline_line(body: &str) -> Option<(String, String)> {
    match parse_note_body(body) {
        ParsedEpubNote::Plain(_) => None,
        ParsedEpubNote::Valid {
            visible_text,
            reference,
            ..
        } => Some((visible_text, reference.source_line())),
        ParsedEpubNote::Invalid { visible_text, .. } => {
            Some((visible_text, "Unresolved source".into()))
        }
    }
}

/// Note details for an EPUB capture, readable whether or not the book is.
pub(in crate::app) fn describe(store: &mut PagedBrain, body: &str) -> anyhow::Result<Vec<String>> {
    let reference = match parse_note_body(body) {
        ParsedEpubNote::Plain(_) => return Ok(Vec::new()),
        ParsedEpubNote::Invalid { reason, .. } => {
            return Ok(vec![format!("Unresolved source  {reason}")]);
        }
        ParsedEpubNote::Valid { reference, .. } => reference,
    };
    let mut lines = vec![format!("Source  {}", reference.source_line())];
    if let Some(quote) = reference.saved_quote() {
        lines.push(format!("Quote  {quote}"));
    }
    lines.push(format!("Source status  {}", status(store, &reference)?));
    Ok(lines)
}

fn short(hash: &str) -> &str {
    hash.get(..12).unwrap_or(hash)
}

fn status(store: &mut PagedBrain, reference: &EpubSourceReference) -> anyhow::Result<String> {
    let key = reference.target.edition;
    if store.edition(key).map_err(anyhow::Error::msg)?.is_none() {
        return Ok("Unresolved · Library edition missing (note intact)".into());
    }
    #[cfg(target_os = "linux")]
    {
        let files = store.epub_attachments(key).map_err(anyhow::Error::msg)?;
        let hash = &reference.target.media_sha256;
        if files.iter().any(|file| &file.media.sha256 == hash) {
            return Ok(format!("Shift-O Open source · EPUB {}…", short(hash)));
        }
        if files.is_empty() {
            return Ok("Unresolved · EPUB attachment missing (note intact)".into());
        }
        Ok("Unresolved · EPUB bytes changed · Shift-O Choose a new target".into())
    }
    #[cfg(not(target_os = "linux"))]
    Ok(format!("EPUB {}…", short(&reference.target.media_sha256)))
}

/// **Shift-E** on an EPUB note in Outline: its words and labels, in a form
/// that keeps the saved target.
#[cfg(target_os = "linux")]
pub(in crate::app) struct EpubEdit {
    node: grimoire_brain::model::NodeId,
    original_note: String,
    original_reference: EpubSourceReference,
    form: super::reader::capture::EpubCaptureForm,
}

#[cfg(target_os = "linux")]
impl EpubEdit {
    pub(in crate::app) fn draw(
        &mut self,
        frame: &mut ratatui::Frame,
        area: ratatui::layout::Rect,
        theme: &crate::theme::Theme,
    ) {
        self.form.draw(frame, area, theme);
    }

    pub(in crate::app) fn paste(&mut self, text: &str) {
        self.form.paste(text);
    }

    /// The words typed here that aren't saved.
    pub(in crate::app) fn unsaved(&self) -> Option<String> {
        self.form.unsaved()
    }

    /// Undo or redo in the field being edited.
    pub(in crate::app) fn edit_history(&mut self, redo: bool) {
        let (editor, _) = self.form.active_editor();
        if redo {
            editor.redo();
        } else {
            editor.undo();
        }
    }

    #[cfg(test)]
    pub(in crate::app) fn active_text(&mut self) -> String {
        self.form.active_editor().0.text()
    }
}

#[cfg(target_os = "linux")]
mod desk {
    use anyhow::Context;
    use chrono::Local;
    use grimoire_brain::epub_reference::{EpubSourceReference, ParsedEpubNote, parse_note_body};
    use grimoire_brain::model::{NodeId, Place};
    use ratatui::crossterm::event::KeyEvent;

    use super::{EpubEdit, OPEN_NOTE_FIRST, RETARGET_CHANGED, short};
    use crate::app::App;
    use crate::app::outline::DeskView;
    use crate::app::read::reader::capture::{
        EpubCaptureForm, NewCapture, Recovery, SourceRecovery,
    };

    impl App {
        /// **Save highlight to Brain** (`highlight_only`) or **Add note to Brain…**.
        pub(in crate::app) fn open_epub_capture(&mut self, highlight_only: bool) {
            let read = &mut self.commonplace.read;
            let Some(book) = &read.epub.book else {
                self.msg = "Open an EPUB in read first.".into();
                return;
            };
            if book.has_panel() {
                self.msg = "Close the open list first.".into();
                return;
            }
            // A note being typed stays until it is saved or cancelled.
            if read.epub.capture.is_some() {
                self.msg = OPEN_NOTE_FIRST.into();
                return;
            }
            let captured = match book.capture(highlight_only) {
                Ok(captured) => captured,
                Err(notice) => {
                    self.msg = notice.into();
                    return;
                }
            };
            let edition = self
                .commonplace
                .store
                .as_mut()
                .and_then(|store| store.edition(book.edition()).ok().flatten());
            read.epub.capture = Some(EpubCaptureForm::new(
                NewCapture {
                    edition: book.edition(),
                    media_sha256: book.media_hash(),
                    locator: captured.locator,
                    quote: captured.quote,
                    fallback_title: book.title(),
                    section: captured.section,
                },
                edition.as_ref(),
            ));
            self.msg.clear();
        }

        pub(in crate::app::read) fn on_epub_capture_key(&mut self, key: KeyEvent) {
            let read = &mut self.commonplace.read;
            if read.epub.book.is_none() {
                read.epub.capture = None;
                return;
            }
            let Some(form) = &mut read.epub.capture else {
                return;
            };
            let Some(save) = form.handle_key(key) else {
                return;
            };
            if !save {
                read.epub.capture = None;
                self.msg.clear();
                return;
            }
            let Some(store) = &mut self.commonplace.store else {
                self.msg = "Commonplace is unavailable.".into();
                return;
            };
            let saved = store
                .ensure_today(Local::now().date_naive())
                .map_err(anyhow::Error::msg)
                .and_then(|today| {
                    form.save(
                        store,
                        Place {
                            parent: Some(today),
                            after: None,
                        },
                    )
                });
            match saved {
                Ok(_) => {
                    read.epub.capture = None;
                    if let Some(book) = &mut read.epub.book {
                        book.clear_selection();
                    }
                    self.msg = "Saved to Brain.".into();
                }
                // The form stays open with its identity, so a retry cannot duplicate.
                Err(error) => self.msg = format!("Could not save to Brain · {error}"),
            }
        }

        pub(in crate::app::read) fn save_epub_retarget(
            &mut self,
            confirmed: Result<(SourceRecovery, EpubSourceReference), &'static str>,
        ) {
            let (source, reference) = match confirmed {
                Ok(pair) => pair,
                Err(notice) => {
                    self.msg = notice.into();
                    return;
                }
            };
            let Some(store) = &mut self.commonplace.store else {
                self.msg = "Commonplace is unavailable.".into();
                return;
            };
            // The note may have changed while the writer chose: keep its words
            // and labels as they are now, and move only the target.
            let current = match store.note(source.node) {
                Ok(Some(body)) => body,
                Ok(None) => {
                    self.msg = "That Brain note is gone, so there is no target to change.".into();
                    return;
                }
                Err(error) => {
                    self.msg = format!("Could not save the new target · {error}");
                    return;
                }
            };
            let ParsedEpubNote::Valid {
                user_note,
                reference: now,
                ..
            } = parse_note_body(&current)
            else {
                self.msg = RETARGET_CHANGED.into();
                return;
            };
            // Another change to the target since Shift-R wins: never undo it.
            if now.capture != source.reference.capture
                || now.target != source.reference.target
                || now.locator != source.reference.locator
            {
                self.msg = RETARGET_CHANGED.into();
                return;
            }
            let mut merged = *now;
            merged.target.media_sha256 = reference.target.media_sha256;
            merged.locator = reference.locator;
            if reference.display.section != source.reference.display.section {
                merged.display.section = reference.display.section;
            }
            if reference.display.quote != source.reference.display.quote {
                merged.display.quote = reference.display.quote;
            }
            match store.update_epub_capture(source.node, &user_note, &merged) {
                Ok(_) => {
                    if let Some(book) = &mut self.commonplace.read.epub.book {
                        book.finish_retarget();
                    }
                    self.msg = "Saved the Brain note's new target.".into();
                }
                Err(error) => self.msg = format!("Could not save the new target · {error}"),
            }
        }

        /// `o` on a Brain mark: its note, selected among the book's notes in Outline.
        pub(in crate::app::read) fn open_epub_note(&mut self, node: NodeId) {
            let Some(book) = &self.commonplace.read.epub.book else {
                return;
            };
            let work = book.edition().work;
            let title = format!("Notes on {}", book.title());
            self.switch_desk_view(DeskView::Outline);
            if self.commonplace.epub_edit().is_none() {
                return;
            }
            match self.commonplace.show_linked_note(work, &title, node) {
                Ok(true) => self.msg.clear(),
                Ok(false) => {
                    self.msg =
                        "This Brain note is not in Outline now. It may have been deleted.".into();
                }
                Err(error) => self.msg = format!("Could not open the note in Outline · {error}"),
            }
        }

        /// The saved note for an Outline row: the store's copy, not the row's.
        fn saved_epub_note(&mut self, node: NodeId, body: &str) -> ParsedEpubNote {
            let saved = self
                .commonplace
                .store
                .as_mut()
                .and_then(|store| store.note(node).ok().flatten());
            parse_note_body(saved.as_deref().unwrap_or(body))
        }

        /// **Shift-E** on an Outline note. `false` when it is not an EPUB
        /// capture, so the caller can try the PDF record.
        pub(in crate::app) fn edit_epub_source(&mut self, node: NodeId, body: &str) -> bool {
            match self.saved_epub_note(node, body) {
                ParsedEpubNote::Plain(_) => false,
                ParsedEpubNote::Invalid { reason, .. } => {
                    self.msg = format!("Unresolved source: {reason}. Your note text is intact.");
                    true
                }
                ParsedEpubNote::Valid {
                    user_note,
                    reference,
                    ..
                } => {
                    if let Some(slot) = self.commonplace.epub_edit() {
                        *slot = Some(EpubEdit {
                            node,
                            original_note: user_note.clone(),
                            original_reference: (*reference).clone(),
                            form: EpubCaptureForm::for_existing(&user_note, &reference),
                        });
                        self.msg.clear();
                    }
                    true
                }
            }
        }

        /// Keys for the Shift-E form over Outline. Saving changes the words and
        /// labels only. A failed save keeps the form open.
        pub(in crate::app) fn on_outline_epub_edit_key(&mut self, key: KeyEvent) {
            let Some(slot) = self.commonplace.epub_edit() else {
                return;
            };
            let Some(edit) = slot else {
                return;
            };
            let Some(save) = edit.form.handle_key(key) else {
                return;
            };
            if !save {
                *slot = None;
                self.msg.clear();
                return;
            }
            let node = edit.node;
            let original_note = edit.original_note.clone();
            let original_reference = edit.original_reference.clone();
            let (note, reference) = edit.form.reference();
            let result = self
                .commonplace
                .store
                .as_mut()
                .context("Commonplace is unavailable.")
                .and_then(|store| {
                    let current = store
                        .note(node)
                        .map_err(anyhow::Error::msg)?
                        .context("That Brain note is gone, so there is nothing to update.")?;
                    let ParsedEpubNote::Valid {
                        user_note: now_note,
                        reference: now,
                        ..
                    } = parse_note_body(&current)
                    else {
                        anyhow::bail!(
                            "That Brain note changed while you edited it. Your draft is still open."
                        );
                    };
                    if now.capture != original_reference.capture {
                        anyhow::bail!(
                            "That Brain note changed while you edited it. Your draft is still open."
                        );
                    }
                    let (final_note, merged) = super::merge_epub_edit(
                        &original_note,
                        &original_reference,
                        &note,
                        &reference,
                        &now_note,
                        *now,
                    )?;
                    store
                        .update_epub_capture(node, &final_note, &merged)
                        .map_err(anyhow::Error::msg)
                });
            match result {
                Ok(_) => {
                    if let Some(slot) = self.commonplace.epub_edit() {
                        *slot = None;
                    }
                    self.msg = match self.commonplace.reload_outline() {
                        Ok(()) => "EPUB source note updated.".into(),
                        Err(error) => format!("EPUB source note updated · {error}"),
                    };
                }
                Err(error) => self.msg = format!("Could not update EPUB source note · {error}"),
            }
        }

        /// **Open source** (Shift-O), or with `retarget` **Shift-R**: a
        /// previewed new target. `false` when it is not an EPUB capture, so
        /// the caller can try the PDF record.
        pub(in crate::app) fn open_epub_source(
            &mut self,
            node: NodeId,
            body: &str,
            retarget: bool,
        ) -> bool {
            // The saved note is the authority, not the row's copy of it.
            match self.saved_epub_note(node, body) {
                ParsedEpubNote::Plain(_) => false,
                ParsedEpubNote::Invalid { reason, .. } => {
                    self.msg = format!("Unresolved source: {reason}. Your note text is intact.");
                    true
                }
                ParsedEpubNote::Valid { reference, .. } => {
                    match self.open_saved_epub(node, *reference, retarget) {
                        Ok(Ok(notice)) => {
                            self.switch_desk_view(DeskView::Read);
                            self.msg = notice;
                        }
                        Ok(Err(notice)) => self.msg = notice,
                        Err(error) => self.msg = format!("Could not open EPUB source · {error}"),
                    }
                    true
                }
            }
        }

        /// Never picks a file by its title: only the saved bytes, or the one
        /// EPUB of the same edition for the writer to choose a new target in.
        fn open_saved_epub(
            &mut self,
            node: NodeId,
            reference: EpubSourceReference,
            retarget: bool,
        ) -> anyhow::Result<Result<String, String>> {
            let store = self
                .commonplace
                .store
                .as_mut()
                .context("Commonplace is unavailable.")?;
            let key = reference.target.edition;
            let hash = reference.target.media_sha256.clone();
            let title = match reference.display.title.trim() {
                "" => "this source".to_owned(),
                title => title.to_owned(),
            };
            if store.edition(key).map_err(anyhow::Error::msg)?.is_none() {
                return Ok(Err(format!(
                    "Unresolved source: the Library edition of {title} is no longer available. Your note, quote and Library link are intact."
                )));
            }
            let files = store.epub_attachments(key).map_err(anyhow::Error::msg)?;
            let (file, reason) = match files.iter().find(|file| file.media.sha256 == hash) {
                Some(file) => (file, Recovery::Open),
                None => match files.as_slice() {
                    [only] => (only, Recovery::ChangedBytes),
                    [] => {
                        return Ok(Err(format!(
                            "Unresolved source: {title} has no EPUB attached. It needs the EPUB file {}…. Your note and quote are intact.",
                            short(&hash)
                        )));
                    }
                    _ => {
                        return Ok(Err(format!(
                            "Unresolved source: none of the EPUBs in {title} is the saved file {}…. Open the right one in read. Your note and quote are intact.",
                            short(&hash)
                        )));
                    }
                },
            };
            let read = &mut self.commonplace.read;
            if read.epub.capture.is_some() {
                return Ok(Err(OPEN_NOTE_FIRST.into()));
            }
            if let Some(notice) = read.suspend_epub() {
                return Ok(Err(notice));
            }
            read.epub.close_dialog();
            read.epub.book = None;
            read.epub.project = self.project.root.clone();
            read.select_epub_edition(store, key)?;
            let notice = read.open_attached_epub(store, key, file);
            let Some(book) = read
                .epub
                .book
                .as_mut()
                .filter(|book| book.media_hash() == file.media.sha256)
            else {
                return Ok(Err(if reason == Recovery::Open {
                    format!(
                        "Unresolved source: the stored EPUB of {title} is missing (file {}…). Your note and quote are intact. Open read to find the EPUB again, then press Shift-O.",
                        short(&hash)
                    )
                } else {
                    notice
                }));
            };
            let source = SourceRecovery {
                node,
                reference,
                reason,
            };
            if retarget {
                book.begin_retarget(source);
            } else {
                book.begin_source(source);
            }
            let recovery = reason.notice();
            Ok(Ok(match (notice.is_empty(), recovery.is_empty()) {
                (true, _) => recovery.to_owned(),
                (_, true) => notice,
                _ => format!("{recovery} · {notice}"),
            }))
        }
    }
}

#[cfg(target_os = "linux")]
fn merge_epub_edit(
    original_note: &str,
    original_reference: &EpubSourceReference,
    edited_note: &str,
    edited_reference: &EpubSourceReference,
    now_note: &str,
    mut now: EpubSourceReference,
) -> anyhow::Result<(String, EpubSourceReference)> {
    const CONFLICT: &str = "That Brain note changed while you edited it. Your draft is still open.";
    if now_note != original_note && edited_note != original_note && edited_note != now_note {
        anyhow::bail!("{CONFLICT}");
    }
    if now.display.section != original_reference.display.section
        && edited_reference.display.section != original_reference.display.section
        && edited_reference.display.section != now.display.section
    {
        anyhow::bail!("{CONFLICT}");
    }
    if now.display.quote != original_reference.display.quote
        && edited_reference.display.quote != original_reference.display.quote
        && edited_reference.display.quote != now.display.quote
    {
        anyhow::bail!("{CONFLICT}");
    }
    if edited_reference.display.title != original_reference.display.title {
        now.display.title = edited_reference.display.title.clone();
    }
    if edited_reference.display.credits != original_reference.display.credits {
        now.display.credits = edited_reference.display.credits.clone();
    }
    if edited_reference.display.section != original_reference.display.section {
        now.display.section = edited_reference.display.section.clone();
    }
    if edited_reference.display.quote != original_reference.display.quote {
        now.display.quote = edited_reference.display.quote.clone();
    }
    let final_note = if edited_note != original_note {
        edited_note.to_owned()
    } else {
        now_note.to_owned()
    };
    Ok((final_note, now))
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use grimoire_brain::epub_reference::{
        EpubLocator, EpubPlace, EpubSourceDisplay, EpubSourceTarget, LOCATOR_VERSION,
        RECORD_VERSION,
    };
    use grimoire_brain::library::EditionKey;
    use grimoire_brain::model::{NodeId, OpId};

    fn sample_ref(section: &str, quote: &str) -> EpubSourceReference {
        EpubSourceReference {
            version: RECORD_VERSION,
            target: EpubSourceTarget {
                edition: EditionKey {
                    work: NodeId::Note(OpId {
                        clock: 1,
                        device: 1,
                    }),
                    edition: OpId {
                        clock: 2,
                        device: 1,
                    },
                },
                media_sha256: "a".repeat(64),
            },
            display: EpubSourceDisplay {
                title: "Estuary".into(),
                credits: "Author".into(),
                section: Some(section.into()),
                quote: Some(quote.into()),
            },
            locator: EpubLocator {
                locator_version: LOCATOR_VERSION,
                start: EpubPlace {
                    href: "ch1.xhtml".into(),
                    version: 1,
                    block: 0,
                    grapheme: 0,
                    element: vec![1],
                    cfi: None,
                    before: String::new(),
                    excerpt: "tide".into(),
                    after: String::new(),
                },
                span: None,
            },
            capture: String::new(),
        }
    }

    /// A new note on a book that was never saved, and one that's being
    /// changed in Outline.
    #[cfg(target_os = "linux")]
    #[test]
    fn an_open_note_on_a_book_is_asked_about_and_survives_the_window() {
        use crate::app::outline::DeskView;
        use crate::app::read::reader::capture::EpubCaptureForm;
        use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        for in_outline in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            grimoire_core::project::scaffold(root).unwrap();
            let load = || grimoire_core::project::Project::load(root).unwrap();
            let recovered = || -> Vec<String> {
                let found = grimoire_core::recovery::pending(&load());
                found.into_iter().map(|p| p.text).collect()
            };
            let mut app = crate::app::App::new(load()).unwrap();
            app.commonplace
                .set_paths(root.join("Commonplace"), root.join("cache"));
            let reference = sample_ref("Chapter 1", "The quote");
            let mut form = EpubCaptureForm::for_existing("Lamp", &reference);
            for c in " oil".chars() {
                form.handle_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
            }
            if in_outline {
                app.switch_desk_view(DeskView::Outline);
                *app.commonplace.epub_edit().unwrap() = Some(EpubEdit {
                    node: NodeId::Note(OpId {
                        clock: 1,
                        device: 1,
                    }),
                    original_note: "Lamp".into(),
                    original_reference: reference,
                    form,
                });
            } else {
                app.switch_desk_view(DeskView::Read);
                app.commonplace.read.epub.capture = Some(form);
            }
            assert!(!app.try_quit(), "the note isn't saved");
            assert!(app.msg.contains("Finish or cancel"), "{}", app.msg);
            assert_eq!(recovered(), [""; 0]);
            assert!(app.prepare_sync_after_close(), "{}", app.msg);
            assert_eq!(recovered(), ["Lamp oil"]);
        }
    }

    #[test]
    fn cr260_4965546416_shift_e_section_and_quote_conflicts_keep_draft_open() {
        let orig = sample_ref("Chapter 1", "Original quote");

        // Concurrent section change + writer section edit must conflict.
        let edited_sec = sample_ref("My edited section", "Original quote");
        let now_sec = sample_ref("Retargeted section", "Original quote");
        let err = merge_epub_edit("note", &orig, "note", &edited_sec, "note", now_sec)
            .unwrap_err()
            .to_string();
        assert_eq!(
            err,
            "That Brain note changed while you edited it. Your draft is still open."
        );

        // Concurrent quote change + writer quote edit must conflict.
        let edited_quote = sample_ref("Chapter 1", "My edited quote");
        let now_quote = sample_ref("Chapter 1", "Retargeted quote");
        let err = merge_epub_edit("note", &orig, "note", &edited_quote, "note", now_quote)
            .unwrap_err()
            .to_string();
        assert_eq!(
            err,
            "That Brain note changed while you edited it. Your draft is still open."
        );

        // Non-overlapping edit (writer edits section, retarget edits quote) still merges cleanly.
        let (_, merged) = merge_epub_edit(
            "note",
            &orig,
            "note",
            &edited_sec,
            "note",
            sample_ref("Chapter 1", "Retargeted quote"),
        )
        .unwrap();
        assert_eq!(merged.display.section.as_deref(), Some("My edited section"));
        assert_eq!(merged.display.quote.as_deref(), Some("Retargeted quote"));
    }
}
