//! Fitted text and physical page navigation for the Read desk.

use std::sync::atomic::{AtomicBool, Ordering};

use chrono::Local;
use grimoire_brain::library::{Media, MediaKind};
use grimoire_brain::model::Place;
use grimoire_brain::pdf_reference::{
    AnchorResolution, IndexedPdfReference, PdfSourceReference, TEXT_LAYER_VERSION, resolve_anchor,
};

use super::epub::edit;
use super::*;
use crate::pdf_reader::{Error, MAX_QUERY_CHARS, MAX_SEARCH_HITS};
use page::{PageOverlay, PageView, Selection, ViewMode};
use state::{BOOKMARKS, Bookmark, NAME_CHARS, Record};
use text::{CachedPage, PageCache, SearchState, SelectionState, render_page_lines};
pub(super) mod library;
mod page;
pub(crate) mod review;
mod text;
use worker::{Event, Job, Worker, message};

pub(in crate::app) mod capture;
mod state;
mod worker;

#[derive(Default)]
pub(in crate::app) struct ReadPdf {
    chooser: Option<Attachments>,
    book: Option<Reader>,
    review: Option<review::PdfReview>,
    #[cfg(test)]
    data: Option<PathBuf>,
}

struct Attachments {
    edition: EditionKey,
    files: Vec<Media>,
    selected: usize,
}

impl ReadPdf {
    pub(in crate::app) fn has_review(&self) -> bool {
        self.review.is_some()
    }

    pub(in crate::app) fn has_capture(&self) -> bool {
        self.book
            .as_ref()
            .is_some_and(|book| book.capture.is_some())
    }

    pub(super) fn active(&self) -> bool {
        self.review.is_some() || self.book.is_some() || self.chooser.is_some()
    }

    pub(super) fn has_panel(&self) -> bool {
        self.review.is_some()
            || self.chooser.is_some()
            || self
                .book
                .as_ref()
                .is_some_and(|book| book.panel.is_some() || book.capture.is_some())
    }

    pub(super) fn editing(&self) -> bool {
        self.review.as_ref().is_some_and(review::PdfReview::editing)
            || self.book.as_ref().is_some_and(|book| {
                book.capture.is_some()
                    || matches!(
                        book.panel,
                        Some(Panel::Jump(_) | Panel::Name(..) | Panel::Search(..))
                    )
            })
    }

    pub(super) fn paste(&mut self, text: &str) {
        if let Some(review) = &mut self.review {
            review.paste(text);
        } else if let Some(book) = &mut self.book {
            if let Some(form) = &mut book.capture {
                form.paste(text);
            } else {
                book.edit_field(KeyCode::Null, Some(text));
            }
        }
    }

    pub(super) fn edit_history(&mut self, redo: bool) {
        if let Some(review) = &mut self.review {
            review.edit_history(redo);
        } else if let Some(book) = &mut self.book {
            if let Some(form) = &mut book.capture {
                let (editor, _) = form.active_editor();
                if redo {
                    editor.redo();
                } else {
                    editor.undo();
                }
            } else if let Some((editor, _)) = book.field() {
                if redo {
                    editor.redo();
                } else {
                    editor.undo();
                }
            }
        }
    }

    pub(super) fn scroll(&mut self, down: bool) {
        if let Some(review) = &mut self.review {
            review.scroll(down);
        } else if let Some(book) = &mut self.book {
            book.scroll(down, 1);
        }
    }

    pub(super) fn poll(&mut self, store: &mut PagedBrain) -> Option<String> {
        if let Some(review) = &mut self.review {
            return review.poll(store);
        }
        self.book.as_mut()?.poll(store)
    }

    pub(in crate::app) fn open_at_source(
        &mut self,
        store: &mut PagedBrain,
        reference: &PdfSourceReference,
    ) -> anyhow::Result<()> {
        let edition = store
            .edition(reference.target.edition)
            .map_err(anyhow::Error::msg)?
            .context("This Library edition is no longer available")?;
        let media = edition
            .files
            .into_iter()
            .find(|file| file.sha256 == reference.target.media_sha256)
            .context("This PDF attachment is no longer attached to the edition")?;
        let root = store.library_root().map_err(anyhow::Error::msg)?.to_owned();
        let data = grimoire_core::paths::data_dir();
        #[cfg(test)]
        let data = self.data.clone().unwrap_or(data);
        let mut reader = Reader::open(root, reference.target.edition, media, None, &data)?;
        reader.pending_restore = Some(capture::PendingRestore {
            reference: reference.clone(),
        });
        reader.restored_quote = reference.display.quote.clone();
        self.chooser = None;
        self.book = Some(reader);
        Ok(())
    }

    pub(in crate::app) fn open_for_reattach(
        &mut self,
        store: &mut PagedBrain,
        reattach: capture::ReattachPending,
        file: &Media,
    ) -> anyhow::Result<Option<&'static str>> {
        let note = self.open(store, reattach.old_reference.target.edition, file)?;
        if let Some(book) = &mut self.book {
            book.reattach = Some(reattach);
        }
        Ok(note)
    }

    pub(in crate::app) fn refresh_marks(&mut self, store: &mut PagedBrain) {
        if let Some(book) = &mut self.book {
            book.refresh_marks(store);
        }
    }

    pub(in crate::app) fn quote_context(
        &self,
        require_selection: bool,
    ) -> Option<capture::PdfQuoteContext> {
        let book = self.book.as_ref()?;
        let count = book.count?;
        let page = book.current_page()?;
        if page.index != book.target {
            return None;
        }
        let selection = book.snapshot(page).ok().flatten();
        if require_selection && selection.is_none() {
            return None;
        }
        Some(capture::PdfQuoteContext {
            edition: book.edition,
            media_hash: book.media.sha256.clone(),
            page_index: page.index,
            page_count: count,
            page_label: page.label.clone(),
            selection,
        })
    }

    pub(in crate::app) fn clear_selection(&mut self) {
        if let Some(book) = &mut self.book {
            book.selection = None;
        }
    }

    pub(super) fn title(&self) -> Option<&str> {
        if let Some(review) = &self.review {
            return Some(review.title());
        }
        self.book.as_ref().map(|book| book.title.as_str())
    }

    pub(super) fn tile_pending(&self) -> bool {
        self.book.as_ref().is_some_and(Reader::tile_pending)
    }

    pub(super) fn retire_tiles(&mut self) {
        if let Some(book) = &mut self.book {
            book.page_view.retire();
        }
    }

    /// An empty reader to open into, so the open one stays until the new one opens.
    pub(in crate::app) fn empty_like(&self) -> Self {
        Self {
            #[cfg(test)]
            data: self.data.clone(),
            ..Self::default()
        }
    }

    pub(super) fn flush(&mut self) -> Option<String> {
        self.book.as_mut()?.flush()
    }

    #[cfg(test)]
    pub(in crate::app) fn seed_test_capture(
        &mut self,
        edition: EditionKey,
        sha256: String,
        page: u32,
        text: &str,
    ) {
        let mut form = capture::CaptureForm::for_new_capture(
            grimoire_brain::pdf_reference::PdfSourceTarget {
                edition,
                media_sha256: sha256,
                page_index: page,
            },
            None,
            "Same PDF",
            Some(5),
            None,
            None,
            false,
        );
        form.note = grimoire_core::editor::Editor::from_text(text);
        self.book.as_mut().expect("open pdf").capture = Some(form);
    }

    #[cfg(test)]
    pub(in crate::app) fn test_capture_text(&self) -> Option<String> {
        self.book
            .as_ref()
            .and_then(|b| b.capture.as_ref())
            .map(|c| c.note.text())
    }

    #[cfg(test)]
    pub(in crate::app) fn push_test_dirty_bookmark(&mut self, page: u32, name: &str) {
        let book = self.book.as_mut().expect("open pdf");
        book.record.bookmarks.push(state::Bookmark {
            name: name.into(),
            page,
        });
        book.dirty = true;
    }

    #[cfg(test)]
    pub(in crate::app) fn test_has_bookmark(&self, name: &str) -> bool {
        self.book
            .as_ref()
            .is_some_and(|b| b.record.bookmarks.iter().any(|m| m.name == name))
    }

    #[cfg(test)]
    pub(in crate::app) fn test_open_sha256(&self) -> Option<&str> {
        self.book.as_ref().map(|b| b.media.sha256.as_str())
    }

    #[cfg(test)]
    pub(in crate::app) fn seed_dirty_page_for_test(
        &mut self,
        edition: EditionKey,
        sha256: String,
        page_index: u32,
        data: &Path,
    ) {
        let (jobs_tx, _jobs_rx) = mpsc::sync_channel(worker::JOB_QUEUE_CAPACITY);
        let (_events_tx, events_rx) = mpsc::sync_channel(4);
        let media = Media {
            kind: MediaKind::Pdf,
            name: "Sample.pdf".into(),
            sha256: sha256.clone(),
            size: 1024,
        };
        let path = Record::path(data, &sha256).expect("valid sha");
        let mut record = Record::load(&path, sha256);
        record.last = Some(page_index);
        self.book = Some(Reader {
            edition,
            media,
            title: "Sample.pdf".into(),
            worker: Some(Worker::from_channels(jobs_tx, events_rx)),
            count: Some(10),
            target: page_index,
            cache: PageCache::default(),
            search: SearchState::default(),
            selection: None,
            pending_scroll_to: None,
            busy: false,
            error: None,
            panel: None,
            capture: None,
            marks: Vec::new(),
            pending_restore: None,
            reattach: None,
            restored_notice: None,
            restored_quote: None,
            scan: None,
            scan_id: 0,
            top: 0,
            max_top: 0,
            rows: 20,
            path,
            record,
            dirty: true,
            page_view: PageView::default(),
            graphical: false,
            view_mode: ViewMode::Fitted,
            marks_page: None,
            resolved_marks: Vec::new(),
            resolved_marks_page: None,
            pending_page: None,
            pending_tile: None,
            pending_label: None,
            pending_search: None,
        });
    }

    pub(in crate::app) fn clear(&mut self) {
        self.review = None;
        self.chooser = None;
        self.book = None;
    }

    fn open(
        &mut self,
        store: &mut PagedBrain,
        edition: EditionKey,
        file: &Media,
    ) -> anyhow::Result<Option<&'static str>> {
        let edition_key = edition;
        let edition = store.edition(edition_key).map_err(anyhow::Error::msg)?;
        let media = edition
            .and_then(|edition| edition.files.into_iter().find(|media| media == file))
            .context("This PDF is no longer attached")?;
        let note = match store.ensure_media_available(edition_key, &media.sha256) {
            Ok(note) => note,
            Err(err) if err.to_string() == grimoire_brain::bounded_store::MISSING_ATTACHMENT => {
                anyhow::bail!("The PDF's stored file is missing.");
            }
            Err(err) => return Err(anyhow::Error::msg(err)),
        };
        let readable = match note {
            Some(_) => None,
            None => store
                .readable_copy_to_check(edition_key, &media.sha256)
                .ok()
                .flatten(),
        };
        let root = store.library_root().map_err(anyhow::Error::msg)?.to_owned();
        let data = grimoire_core::paths::data_dir();
        #[cfg(test)]
        let data = self.data.clone().unwrap_or(data);
        self.book = Some(Reader::open(root, edition_key, media, readable, &data)?);
        Ok(note)
    }

    pub(super) fn draw(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        theme: &Theme,
        pictures: Option<&mut crate::display::FramePictures>,
        visible: bool,
    ) -> bool {
        if let Some(review) = &mut self.review {
            review.draw(frame, area, theme);
        } else if let Some(book) = &mut self.book {
            book.draw(frame, area, theme, pictures, visible);
        } else if let Some(chooser) = &self.chooser {
            let [head, body, foot] = panel_areas(area);
            frame.render_widget(Paragraph::new("Choose an attachment"), head);
            draw_choices(frame, body, theme, chooser.selected, |index| {
                chooser.files.get(index).map(|file| {
                    let format = match file.kind {
                        MediaKind::Pdf => "PDF",
                        MediaKind::Epub => "EPUB",
                        MediaKind::Audio => "Audio (unavailable in read)",
                    };
                    format!("{format} · {}", file.name)
                })
            });
            frame.render_widget(Paragraph::new("↑↓ Choose · Enter Open · Esc Back"), foot);
        } else {
            return false;
        }
        true
    }
}

impl App {
    pub(in crate::app) fn pdf_read_help(&self) -> bool {
        self.commonplace.read.pdf.active() || self.commonplace.read.filing.active()
    }

    #[cfg(test)]
    pub(crate) fn set_pdf_data_dir(&mut self, data: PathBuf) {
        self.commonplace.read.pdf.data = Some(data);
    }

    pub(crate) fn on_read_pdf_pointer(&mut self, event: &wros_wayland::WindowEvent) -> bool {
        let Some(book) = &mut self.commonplace.read.pdf.book else {
            return false;
        };
        if book.capture.is_some() || book.panel.is_some() || !book.showing_original() {
            return false;
        }
        let Some(page) = book.cache.get(book.target) else {
            return false;
        };
        let Some(facts) = &page.facts else {
            return false;
        };

        let mut selection = pointer_start_selection(book.selection.as_ref());
        let mut caret = None;
        let handled = match event {
            wros_wayland::WindowEvent::PointerMove { pixel, .. } => {
                book.page_view
                    .pointer_move(*pixel, facts, &page.layer.glyphs, &mut selection)
            }
            wros_wayland::WindowEvent::PointerButton {
                button: wros_wayland::PointerButton::Left,
                pressed,
                cell,
                ..
            } => book.page_view.pointer_button(
                *pressed,
                (cell.column, cell.row),
                facts,
                &page.layer.glyphs,
                &mut selection,
                &mut caret,
            ),
            wros_wayland::WindowEvent::PointerScroll {
                vertical,
                horizontal,
                ..
            } => {
                book.page_view.scroll_wheel(*horizontal, *vertical, facts);
                true
            }
            wros_wayland::WindowEvent::PointerLeft { .. }
            | wros_wayland::WindowEvent::FocusLost { .. } => {
                book.page_view.cancel_drag();
                false
            }
            _ => false,
        };
        if handled
            && selection.is_none()
            && matches!(event, wros_wayland::WindowEvent::PointerButton { .. })
        {
            book.selection = None;
        }
        if handled
            && let Some(sel) = selection
            && let Some(state) = selection_from_pointer(page, sel)
        {
            book.selection = Some(state);
        }
        handled
    }
    #[cfg(test)]
    pub(crate) fn pdf_selected_span(&self) -> Option<(u32, u32)> {
        self.commonplace
            .read
            .pdf
            .book
            .as_ref()?
            .selection
            .as_ref()?
            .source_span
    }
    #[cfg(test)]
    pub(crate) fn pdf_selected_text(&self) -> Option<String> {
        self.pdf_selection_copy()
    }
    #[cfg(test)]
    pub(crate) fn pdf_selection_copy(&self) -> Option<String> {
        self.commonplace
            .read
            .pdf
            .book
            .as_ref()?
            .copy_selection_text()
    }

    #[cfg(test)]
    pub(crate) fn pdf_selection_anchor(&self) -> Option<crate::pdf_reader::AnchorGeometry> {
        self.commonplace
            .read
            .pdf
            .book
            .as_ref()?
            .selection
            .as_ref()?
            .cached_anchor
            .clone()
    }

    #[cfg(test)]
    pub(crate) fn pdf_cache_len(&self) -> usize {
        self.commonplace
            .read
            .pdf
            .book
            .as_ref()
            .map_or(0, |book| book.cache.len())
    }

    #[cfg(test)]
    pub(crate) fn pdf_evict_non_current_pages(&mut self) {
        if let Some(book) = &mut self.commonplace.read.pdf.book {
            book.cache.evict_non_current(book.target);
        }
    }

    #[cfg(test)]
    pub(crate) fn pdf_evict_all_pages_and_reload(&mut self) {
        if let Some(book) = &mut self.commonplace.read.pdf.book {
            book.cache.clear();
            let target = book.target;
            book.go(target);
        }
    }

    pub(in crate::app) fn pdf_book_open(&self) -> bool {
        self.commonplace.read.pdf.book.is_some()
    }

    pub(in crate::app) fn pdf_has_selection(&self) -> bool {
        self.commonplace.read.pdf.quote_context(true).is_some()
    }

    pub(crate) fn pdf_quote_context(
        &self,
        require_selection: bool,
    ) -> Option<capture::PdfQuoteContext> {
        self.commonplace.read.pdf.quote_context(require_selection)
    }

    pub(in crate::app) fn clear_pdf_selection(&mut self) {
        self.commonplace.read.pdf.clear_selection();
    }

    pub(super) fn on_read_pdf_key(&mut self, key: KeyEvent) -> bool {
        if self.commonplace.read.filing.active() {
            return false;
        }
        if self.commonplace.read.pdf.review.is_some() {
            return self.on_pdf_review_key(key);
        }
        // Route manual PDF/audio attach prompts through the metadata review step.
        if key.code == KeyCode::Enter
            && key.modifiers.difference(KeyModifiers::SHIFT).is_empty()
            && let Some((Input::Attach(edition_key), editor)) = &self.commonplace.read.prompt
            && let Some(path) = review::reviewable_attach_path(&editor.text())
        {
            let target = review::MediaTarget {
                project: self.project.root.clone(),
                purpose: review::MediaPurpose::Add(Some(*edition_key)),
            };
            self.commonplace.read.prompt = None;
            self.msg.clear();
            self.copy_media_at_path(target, path);
            return true;
        }
        if let Some(book) = &self.commonplace.read.pdf.book
            && (key.modifiers == KeyModifiers::CONTROL && key.code == KeyCode::Char('c')
                || key.code == KeyCode::Char('y'))
            && book.capture.is_none()
            && book.panel.is_none()
        {
            if let Some(text) = book.copy_selection_text()
                && !text.is_empty()
            {
                let n = text.chars().count();
                self.clip = text.clone();
                if !self.background || crate::app::copy_to_clipboard(&text) {
                    self.msg = format!("Copied {n} character{}", if n == 1 { "" } else { "s" });
                } else {
                    self.msg =
                        "copied for Ctrl-V here · could not share it with the system clipboard"
                            .into();
                }
            } else {
                self.msg = "Select text with v and Shift+arrows before copying.".into();
            }
            return true;
        }
        let mut action = ReaderAction::None;
        {
            let read = &mut self.commonplace.read;
            if let Some(book) = &mut read.pdf.book {
                self.msg.clear();
                if let Some(form) = &mut book.capture {
                    if let Some(save) = form.handle_key(key) {
                        if save {
                            if let Some(store) = &mut self.commonplace.store {
                                let today = store
                                    .ensure_today(Local::now().date_naive())
                                    .map_err(anyhow::Error::msg);
                                match today.and_then(|parent| {
                                    form.save(
                                        store,
                                        Place {
                                            parent: Some(parent),
                                            after: None,
                                        },
                                    )
                                }) {
                                    Ok(_) => {
                                        book.capture = None;
                                        book.selection = None;
                                        book.refresh_marks(store);
                                        self.msg = "Saved to Brain.".into();
                                    }
                                    Err(error) => {
                                        self.msg = format!("Could not save to Brain · {error}");
                                    }
                                }
                            } else {
                                self.msg = "Commonplace is unavailable.".into();
                            }
                        } else {
                            book.capture = None;
                        }
                    }
                    return true;
                }
                if book.panel.is_none()
                    && book.reattach.is_some()
                    && key.modifiers.difference(KeyModifiers::SHIFT).is_empty()
                {
                    if key.code == KeyCode::Enter {
                        action = ReaderAction::ConfirmReattach;
                    } else if key.code == KeyCode::Esc && book.selection.is_none() {
                        book.reattach = None;
                        self.msg = "Reattach cancelled. Previous source reference kept.".into();
                        return true;
                    }
                }
                if matches!(action, ReaderAction::None) {
                    action = book.key(key, &mut self.msg);
                }
                if matches!(action, ReaderAction::Close) {
                    if let Some(notice) = book.flush() {
                        self.msg = notice;
                    } else {
                        read.pdf.book = None;
                    }
                    return true;
                }
            } else {
                // Fall through to chooser / edition open below.
                action = ReaderAction::PassThrough;
            }
        }
        match action {
            ReaderAction::None | ReaderAction::Close => return true,
            ReaderAction::PassThrough => {}
            ReaderAction::OpenCapture { highlight_only } => {
                if let (Some(book), Some(store)) = (
                    &mut self.commonplace.read.pdf.book,
                    &mut self.commonplace.store,
                ) && let Some(page) = book.current_page()
                    && page.index == book.target
                {
                    let selection = match book.snapshot(page) {
                        Ok(selection) => selection,
                        Err(capture::SnapshotError::TooManySpans { limit, .. }) => {
                            self.msg = format!(
                                "This selection spans too many separate runs to save as a highlight (limit {limit}). Select a shorter passage."
                            );
                            return true;
                        }
                        Err(capture::SnapshotError::Empty) => None,
                    };
                    if highlight_only && selection.is_none() {
                        self.msg = "Select words on this page first (v, then Shift+arrows).".into();
                    } else {
                        let edition = store.edition(book.edition).ok().flatten();
                        book.capture = Some(capture::CaptureForm::for_new_capture(
                            grimoire_brain::pdf_reference::PdfSourceTarget {
                                edition: book.edition,
                                media_sha256: book.media.sha256.clone(),
                                page_index: page.index,
                            },
                            edition.as_ref(),
                            &book.title,
                            book.count,
                            page.label.as_deref(),
                            selection,
                            highlight_only,
                        ));
                    }
                }
                return true;
            }
            ReaderAction::QuoteIntoDraft => {
                self.open_quote_into_draft();
                return true;
            }
            ReaderAction::CiteThisPage => {
                self.open_cite_pdf_page();
                return true;
            }
            ReaderAction::ConfirmReattach => {
                if let (Some(book), Some(store)) = (
                    &mut self.commonplace.read.pdf.book,
                    &mut self.commonplace.store,
                ) {
                    let Some(page) = book.current_page().filter(|p| p.index == book.target) else {
                        self.msg =
                            "Wait for the PDF page to finish loading before confirming reattach."
                                .into();
                        return true;
                    };
                    if page.facts.is_none() {
                        self.msg =
                            "This PDF page could not be opened, so the note was not reattached."
                                .into();
                        return true;
                    }
                    if book.reattach.is_none() {
                        return true;
                    }
                    let page_index = page.index;
                    let page_label = page.label.clone();
                    let Ok(selection) = reattach_selection(book.selection.as_ref(), page) else {
                        self.msg = "This selection can't be saved as a highlight. Select a shorter passage, or press Esc to clear it and reattach to the page only.".into();
                        return true;
                    };
                    let Some(reattach) = book.reattach.take() else {
                        return true;
                    };
                    match commit_pdf_reattach(
                        store,
                        &reattach,
                        &book.media.sha256,
                        page_index,
                        page_label,
                        book.count,
                        selection,
                    ) {
                        Ok(ReattachOutcome::Saved(notice)) => {
                            book.selection = None;
                            book.refresh_marks(store);
                            self.msg = notice;
                        }
                        Ok(ReattachOutcome::Refused(notice)) => {
                            self.msg = notice;
                        }
                        Err(error) => {
                            book.reattach = Some(reattach);
                            self.msg = format!("Could not reattach Brain note · {error}");
                        }
                    }
                }
                return true;
            }
        }
        let read = &mut self.commonplace.read;
        if !key.modifiers.difference(KeyModifiers::SHIFT).is_empty() {
            return read.pdf.active();
        }
        if let Some(chooser) = &mut read.pdf.chooser {
            self.msg.clear();
            match key.code {
                KeyCode::Esc => read.pdf.chooser = None,
                KeyCode::Enter => {
                    let media = &chooser.files[chooser.selected];
                    if media.kind == MediaKind::Audio {
                        self.msg = "Audio attachments cannot be opened in read.".into();
                    } else if let Some(store) = &mut self.commonplace.store {
                        let (edition, file) = (chooser.edition, media.clone());
                        read.pdf.chooser = None;
                        self.msg = match file.kind {
                            MediaKind::Epub => {
                                read.epub.project = self.project.root.clone();
                                read.open_epub_from_attachments(store, edition, &file)
                            }
                            _ => open_notice(read.pdf.open(store, edition, &file)),
                        };
                    }
                }
                code => choose(&mut chooser.selected, chooser.files.len(), code),
            }
            return true;
        }
        if key.code != KeyCode::Enter
            || read.epub.book.is_some()
            || read.epub.active()
            || read.prompt.is_some()
            || read.import.is_some()
        {
            return false;
        }
        let Some((edition, _)) = read.editions.get(read.edition) else {
            return false;
        };
        let Some(store) = &mut self.commonplace.store else {
            return false;
        };
        self.msg.clear();
        match store.edition(*edition) {
            Ok(Some(current))
                if current.files.len() == 1 && current.files[0].kind == MediaKind::Pdf =>
            {
                self.msg = open_notice(read.pdf.open(store, *edition, &current.files[0]));
            }
            Ok(Some(current)) if current.files.iter().any(|file| file.kind == MediaKind::Pdf) => {
                read.pdf.chooser = Some(Attachments {
                    edition: *edition,
                    files: current.files,
                    selected: 0,
                });
            }
            Ok(_) => return false,
            Err(error) => self.msg = format!("Could not open the edition · {error}"),
        }
        true
    }
}

fn open_notice(result: anyhow::Result<Option<&'static str>>) -> String {
    match result {
        Ok(note) => note.unwrap_or_default().into(),
        Err(error) => format!("Could not open PDF · {error}"),
    }
}

enum ReaderAction {
    None,
    PassThrough,
    Close,
    OpenCapture { highlight_only: bool },
    QuoteIntoDraft,
    CiteThisPage,
    ConfirmReattach,
}

struct Reader {
    edition: EditionKey,
    media: Media,
    title: String,
    worker: Option<Worker>,
    count: Option<u32>,
    target: u32,
    cache: PageCache,
    search: SearchState,
    selection: Option<SelectionState>,
    pending_scroll_to: Option<(u32, usize)>,
    busy: bool,
    error: Option<String>,
    panel: Option<Panel>,
    capture: Option<capture::CaptureForm>,
    marks: Vec<IndexedPdfReference>,
    pending_restore: Option<capture::PendingRestore>,
    reattach: Option<capture::ReattachPending>,
    restored_notice: Option<String>,
    restored_quote: Option<String>,
    scan: Option<Arc<AtomicBool>>,
    scan_id: u64,
    top: usize,
    max_top: usize,
    rows: usize,
    path: PathBuf,
    record: Record,
    dirty: bool,
    page_view: PageView,
    graphical: bool,
    view_mode: ViewMode,
    marks_page: Option<u32>,
    resolved_marks: Vec<(usize, usize)>,
    resolved_marks_page: Option<u32>,
    pending_page: Option<u32>,
    pending_tile: Option<Job>,
    pending_label: Option<Job>,
    pending_search: Option<Job>,
}
enum Panel {
    Jump(Editor),
    Finding(String),
    Matches(String, Vec<u32>, usize),
    Search(Editor, usize),
    Bookmarks(usize),
    Name(Editor, Option<usize>, u32),
    Remove(usize),
}

impl Reader {
    fn open(
        root: PathBuf,
        edition: EditionKey,
        media: Media,
        readable: Option<String>,
        data: &Path,
    ) -> anyhow::Result<Self> {
        let path = Record::path(data, &media.sha256).context("Invalid stored PDF identity")?;
        let record = Record::load(&path, media.sha256.clone());
        let title = media.name.clone();
        let worker = Some(Worker::start(root, media.clone(), readable)?);
        let view_mode = record.graphical_view.unwrap_or(ViewMode::Original);
        Ok(Self {
            edition,
            media,
            title,
            worker,
            count: None,
            target: 0,
            cache: PageCache::default(),
            search: SearchState::default(),
            selection: None,
            pending_scroll_to: None,
            busy: false,
            error: None,
            panel: None,
            capture: None,
            marks: Vec::new(),
            pending_restore: None,
            reattach: None,
            restored_notice: None,
            restored_quote: None,
            scan: None,
            scan_id: 0,
            top: 0,
            max_top: 0,
            rows: 1,
            path,
            record,
            dirty: false,
            page_view: PageView::default(),
            graphical: false,
            view_mode,
            marks_page: None,
            resolved_marks: Vec::new(),
            resolved_marks_page: None,
            pending_page: None,
            pending_tile: None,
            pending_label: None,
            pending_search: None,
        })
    }

    fn refresh_marks(&mut self, store: &mut PagedBrain) {
        let page_index = self.target;
        self.marks_page = Some(page_index);
        self.marks = store
            .pdf_references_for_page(&self.media.sha256, page_index)
            .unwrap_or_default();
        self.resolved_marks.clear();
        self.resolved_marks_page = None;
    }

    fn current_page(&self) -> Option<&CachedPage> {
        self.cache.get(self.target)
    }

    fn copy_selection_text(&self) -> Option<String> {
        let sel = self.selection.as_ref()?;
        sel.copy_text(self.cache.get(sel.page))
    }

    fn clear_pending_jobs(&mut self) {
        self.pending_page = None;
        self.pending_tile = None;
        self.pending_label = None;
        self.pending_search = None;
    }

    fn fail_worker(&mut self, error: String) {
        self.busy = false;
        self.error = Some(error);
        self.worker = None;
        self.search.cancel();
        self.page_view.retire();
        self.clear_pending_jobs();
    }

    fn send(&mut self, job: Job) -> bool {
        match &job {
            Job::Page(_) => self.pending_page = None,
            Job::Tile(..) => self.pending_tile = None,
            Job::Label(..) => self.pending_label = None,
            Job::Search { .. } => self.pending_search = None,
        }
        let Some(worker) = &self.worker else {
            self.fail_worker(message(Error::Exited).into());
            return false;
        };
        match worker.jobs.try_send(job) {
            Ok(()) => true,
            Err(mpsc::TrySendError::Full(job)) => {
                match job {
                    Job::Page(index) => self.pending_page = Some(index),
                    Job::Tile(..) => self.pending_tile = Some(job),
                    Job::Label(..) => self.pending_label = Some(job),
                    Job::Search { .. } => self.pending_search = Some(job),
                }
                true
            }
            Err(mpsc::TrySendError::Disconnected(_)) => {
                self.fail_worker(message(Error::Exited).into());
                false
            }
        }
    }

    fn flush_pending_jobs(&mut self) {
        if self.worker.is_none() {
            self.clear_pending_jobs();
            return;
        }
        if let Some(index) = self.pending_page.take()
            && index == self.target
            && self.cache.get(index).is_none()
            && (!self.send(Job::Page(index)) || self.pending_page.is_some())
        {
            return;
        }
        if let Some(job) = self.pending_tile.take() {
            let cancelled =
                matches!(&job, Job::Tile(_, _, _, skip) if skip.load(Ordering::Relaxed));
            if !cancelled && (!self.send(job) || self.pending_tile.is_some()) {
                return;
            }
        }
        if let Some(job) = self.pending_label.take() {
            let cancelled = matches!(&job, Job::Label(_, _, skip) if skip.load(Ordering::Relaxed));
            if cancelled {
                self.scan = None;
                if self.cache.get(self.target).is_some() {
                    self.busy = false;
                }
            } else if !self.send(job) || self.pending_label.is_some() {
                return;
            }
        }
        if let Some(job) = self.pending_search.take() {
            let cancelled =
                matches!(&job, Job::Search { cancel, .. } if cancel.load(Ordering::Relaxed));
            if !cancelled {
                let _ = self.send(job);
            }
        }
    }

    fn tile_pending(&self) -> bool {
        self.page_view.tile_pending()
    }

    fn showing_original(&self) -> bool {
        self.graphical && self.view_mode == ViewMode::Original
    }

    fn snapshot(
        &self,
        page: &CachedPage,
    ) -> Result<Option<capture::SelectionSnapshot>, capture::SnapshotError> {
        selection_snapshot(self.selection.as_ref(), page)
    }
    fn go(&mut self, index: u32) {
        let same_page = self.target == index;
        if !same_page {
            self.page_view.on_page_change();
            self.restored_notice = None;
            self.selection = None;
            // Keep a reveal queued for the page being opened (a search hit on
            // another page); drop one left over from any other page.
            if self
                .pending_scroll_to
                .is_some_and(|(page, _)| page != index)
            {
                self.pending_scroll_to = None;
            }
            if self
                .pending_restore
                .as_ref()
                .is_some_and(|p| p.reference.target.page_index != index)
            {
                self.pending_restore = None;
            }
        }
        self.target = index;
        self.top = 0;
        self.error = None;
        if let Some(page) = self.cache.get(index) {
            self.pending_page = None;
            if self.scan.is_none() {
                self.busy = false;
            }
            if !same_page
                && let Some(sel) = &mut self.selection
                && sel.page == index
            {
                sel.rehydrate(page);
            }
            self.cache.enforce_budget(index, self.search.approx_bytes());
            if self.record.last != Some(index) {
                self.record.last = Some(index);
                self.dirty = true;
            }
            return;
        }
        self.busy = true;
        self.send(Job::Page(index));
    }

    fn start_search(&mut self, query: String) {
        let cancel = Arc::new(AtomicBool::new(false));
        let id = self.search.start(query.clone(), Arc::clone(&cancel));
        let start_page = self.target;
        self.send(Job::Search {
            id,
            query,
            start_page,
            cancel,
        });
    }

    fn jump_to_hit(&mut self, index: usize) {
        let Some(hit) = self.search.hits.get(index).cloned() else {
            return;
        };
        self.search.current = Some(index);
        self.search.active_highlight = Some((hit.page, hit.fitted_start, hit.fitted_end));
        self.panel = None;
        if hit.page != self.target || self.cache.get(hit.page).is_none() {
            self.go(hit.page);
        }
        self.pending_scroll_to = Some((hit.page, hit.fitted_start));
    }

    fn step_hit(&mut self, forward: bool, notice: &mut String) {
        if self.search.hits.is_empty() {
            *notice = if self.search.is_running() {
                "Still searching…".into()
            } else {
                "No search matches yet. Press Ctrl-F to search.".into()
            };
            return;
        }
        let len = self.search.hits.len();
        let next = match self.search.current {
            Some(cur) if forward => (cur + 1) % len,
            Some(cur) => (cur + len - 1) % len,
            None if forward => 0,
            None => len - 1,
        };
        self.jump_to_hit(next);
    }

    fn poll(&mut self, store: &mut PagedBrain) -> Option<String> {
        if self.marks_page != Some(self.target) && self.count.is_some() {
            self.refresh_marks(store);
        }
        let mut notice = None;
        loop {
            let event = match self.worker.as_ref()?.events.try_recv() {
                Ok(event) => event,
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    Event::Failed(message(Error::Exited).into())
                }
            };
            match event {
                Event::Opened(count) => {
                    self.count = Some(count);
                    self.record
                        .bookmarks
                        .retain(|bookmark| bookmark.page < count);
                    if let Some(pending) = &self.pending_restore {
                        let target = pending.reference.target.page_index;
                        if target < count {
                            self.go(target);
                        } else {
                            self.pending_restore = None;
                            self.error = Some(format!(
                                "Unresolved source: file page {} does not exist in this PDF ({count} pages).",
                                target + 1
                            ));
                        }
                    } else {
                        self.go(self.record.last.filter(|page| *page < count).unwrap_or(0));
                    }
                }
                Event::Tile(index, tile, generation, result) => {
                    if let Err(error) = &result
                        && !matches!(error, Error::Pdf(_) | Error::Cancelled)
                    {
                        self.fail_worker(message(*error).into());
                        return None;
                    }
                    self.page_view
                        .complete_tile(index, tile, generation, result);
                }
                Event::Page(index, result) => {
                    self.busy = false;
                    let failure = match &result {
                        Err(error) | Ok((_, Err(error))) if !matches!(error, Error::Pdf(_)) => {
                            Some(*error)
                        }
                        _ => None,
                    };
                    if let Some(error) = failure {
                        self.fail_worker(message(error).into());
                        return None;
                    }
                    let page = match result {
                        Ok((facts, text)) => CachedPage::from_result(index, facts, text),
                        Err(error) => CachedPage::from_error(index, error),
                    };
                    if index == self.target
                        && self
                            .pending_restore
                            .as_ref()
                            .is_some_and(|p| p.reference.target.page_index == index)
                        && let Some(mapped) = page.mapped()
                        && let Some(pending) = self.pending_restore.take()
                        && pending.reference.target.page_index == index
                        && let Some(anchor) = &pending.reference.anchor
                    {
                        let chars = mapped.page_chars();
                        match resolve_anchor(
                            anchor,
                            mapped.crop,
                            mapped.rotation,
                            TEXT_LAYER_VERSION,
                            &chars,
                        ) {
                            AnchorResolution::Restored { char_spans, .. }
                            | AnchorResolution::Relocated { char_spans, .. }
                                if !char_spans.is_empty() =>
                            {
                                if let Some(mut sel) = SelectionState::enter(&page, 0) {
                                    sel.source_spans = char_spans
                                        .iter()
                                        .filter(|s| s.valid())
                                        .map(|s| (s.start, s.end.saturating_sub(1)))
                                        .collect();
                                    sel.source_span =
                                        (sel.source_spans.len() == 1).then(|| sel.source_spans[0]);
                                    sel.rehydrate(&page);
                                    if let Some((lo, _)) = sel.range() {
                                        self.pending_scroll_to = Some((index, lo));
                                    }
                                    self.selection = Some(sel);
                                } else {
                                    let msg = "The saved text selection could not be restored on this page.";
                                    self.restored_notice = Some(msg.into());
                                    notice = Some(msg.into());
                                }
                            }
                            AnchorResolution::Restored { .. }
                            | AnchorResolution::Relocated { .. } => {}
                            AnchorResolution::Unresolved { reason, .. } => {
                                self.restored_notice = Some(reason.into());
                                notice = Some(reason.into());
                            }
                        }
                    }
                    if index == self.target {
                        self.refresh_marks(store);
                    }
                    if self.resolved_marks_page == Some(index) {
                        self.resolved_marks.clear();
                        self.resolved_marks_page = None;
                    }
                    self.cache
                        .insert(page, self.target, self.search.approx_bytes());
                    if index != self.target {
                        if self.cache.get(self.target).is_none() {
                            self.busy = true;
                            self.send(Job::Page(self.target));
                        }
                        continue;
                    }
                    if let Some(sel) = &mut self.selection
                        && sel.page == index
                        && let Some(loaded) = self.cache.get(index)
                    {
                        sel.rehydrate(loaded);
                    }
                    if self.record.last != Some(index) {
                        self.record.last = Some(index);
                        self.dirty = true;
                        if let Some(err) = self.flush() {
                            notice = Some(err);
                        }
                    }
                }
                Event::Labels(id, result) => {
                    if id != self.scan_id {
                        continue;
                    }
                    self.busy = false;
                    self.scan = None;
                    if let Some(Panel::Finding(label)) = &self.panel {
                        let label = label.clone();
                        self.panel = None;
                        match result {
                            Ok(pages) if pages.is_empty() => {
                                notice = Some("No such PDF page label.".into());
                            }
                            Ok(pages) if pages.len() == 1 => self.go(pages[0]),
                            Ok(pages) => self.panel = Some(Panel::Matches(label, pages, 0)),
                            Err(error) => notice = Some(error),
                        }
                    } else if self.cache.get(self.target).is_none() {
                        self.go(self.target);
                    }
                }
                Event::SearchHits {
                    id,
                    hits,
                    skipped_no_text,
                    failed_pages,
                } => {
                    if id != self.search.id || !self.search.is_running() {
                        continue;
                    }
                    let room = MAX_SEARCH_HITS.saturating_sub(self.search.hits.len());
                    self.search.hits.extend(hits.into_iter().take(room));
                    self.search.skipped_no_text = skipped_no_text;
                    self.search.failed_pages = failed_pages;
                    self.cache
                        .enforce_budget(self.target, self.search.approx_bytes());
                }
                Event::SearchDone {
                    id,
                    status,
                    skipped_no_text,
                    failed_pages,
                } => {
                    if id != self.search.id {
                        continue;
                    }
                    self.search.running = None;
                    self.search.status = status;
                    self.search.skipped_no_text = skipped_no_text;
                    self.search.failed_pages = failed_pages;
                }
                Event::Failed(error) => {
                    self.fail_worker(error);
                    break;
                }
                Event::Notice(message) => notice = Some(message.into()),
            }
        }
        self.flush_pending_jobs();
        notice.or_else(|| self.flush())
    }

    fn flush(&mut self) -> Option<String> {
        if self.dirty {
            if let Err(error) = self.record.save(&self.path) {
                return Some(format!("Could not save PDF reading places · {error}"));
            }
            self.dirty = false;
        }
        None
    }

    fn scroll(&mut self, down: bool, step: usize) {
        if self.showing_original() {
            if let Some(facts) = self
                .cache
                .get(self.target)
                .and_then(|page| page.facts.as_ref())
            {
                let dy = if down { 1 } else { -1 } * i32::try_from(step).unwrap_or(i32::MAX).max(1);
                self.page_view.scroll_wheel(0, dy, facts);
            }
            return;
        }
        if self.panel.is_none() && !self.busy {
            self.top = if down {
                self.top.saturating_add(step).min(self.max_top)
            } else {
                self.top.saturating_sub(step)
            };
        }
    }

    fn field(&mut self) -> Option<(&mut Editor, usize)> {
        match self.panel.as_mut()? {
            Panel::Jump(editor) => Some((editor, 1024 + "label:".len())),
            Panel::Name(editor, _, _) => Some((editor, NAME_CHARS)),
            Panel::Search(editor, _) => Some((editor, MAX_QUERY_CHARS)),
            _ => None,
        }
    }

    fn edit_field(&mut self, key: KeyCode, paste: Option<&str>) {
        if let Some((editor, limit)) = self.field() {
            let room = limit.saturating_sub(editor.lines[0].chars().count());
            if let Some(paste) = paste {
                let text: String = paste
                    .chars()
                    .filter(|ch| !ch.is_control())
                    .take(room)
                    .collect();
                editor.insert_str(&text);
            } else if room > 0 || !matches!(key, KeyCode::Char(_)) {
                edit(editor, key);
            }
        }
    }

    fn key(&mut self, key: KeyEvent, notice: &mut String) -> ReaderAction {
        if key.modifiers == KeyModifiers::CONTROL && key.code == KeyCode::Char('f') {
            if matches!(self.panel, Some(Panel::Search(..))) {
                self.panel = None;
            } else if self.count.is_some() {
                let mut editor = Editor::from_text(&self.search.query);
                editor.scene_end();
                self.panel = Some(Panel::Search(editor, self.search.current.unwrap_or(0)));
            }
            return ReaderAction::None;
        }
        if !key.modifiers.difference(KeyModifiers::SHIFT).is_empty() {
            return ReaderAction::None;
        }
        let shift = key.modifiers.contains(KeyModifiers::SHIFT);
        let code = key.code;
        if self.panel.is_some() {
            self.panel_key(code, notice);
            return ReaderAction::None;
        }
        if shift
            && self.selection.is_none()
            && matches!(
                code,
                KeyCode::Left | KeyCode::Right | KeyCode::Up | KeyCode::Down
            )
            && let Some(page) = self.current_page()
        {
            self.selection = SelectionState::enter(page, self.top);
        }
        if let Some(mut sel) = self.selection.take() {
            if code == KeyCode::Esc {
                return ReaderAction::None;
            }
            if matches!(
                code,
                KeyCode::Left
                    | KeyCode::Right
                    | KeyCode::Up
                    | KeyCode::Down
                    | KeyCode::Home
                    | KeyCode::End
            ) {
                if let Some(page) = self.cache.get(self.target)
                    && sel.page == page.index
                {
                    sel.move_caret(page, code, shift);
                    let row = sel.caret_row(page);
                    if row < self.top {
                        self.top = row;
                    } else if row >= self.top + self.rows {
                        self.top = row.saturating_add(1).saturating_sub(self.rows);
                    }
                    if sel.boundary_hit {
                        *notice = "Selection is limited to one page.".into();
                    }
                    self.selection = Some(sel);
                    return ReaderAction::None;
                }
                self.selection = Some(sel);
                return ReaderAction::None;
            }
            self.selection = Some(sel);
        }
        if code == KeyCode::Esc {
            if self.search.is_running() {
                self.search.cancel();
                *notice = "Search cancelled.".into();
                return ReaderAction::None;
            }
            return ReaderAction::Close;
        }
        let Some(count) = self.count else {
            return ReaderAction::None;
        };
        let key = code;
        if key == KeyCode::Char('o') {
            if !self.graphical {
                *notice = "Original page is available on the graphical desk.".into();
                return ReaderAction::None;
            }
            self.view_mode = match self.view_mode {
                ViewMode::Original => {
                    self.page_view.retire();
                    ViewMode::Fitted
                }
                ViewMode::Fitted => ViewMode::Original,
            };
            self.record.graphical_view = Some(self.view_mode);
            self.dirty = true;
            if let Some(error) = self.flush() {
                *notice = error;
            }
            return ReaderAction::None;
        }
        if self.showing_original() {
            let facts = self
                .cache
                .get(self.target)
                .and_then(|page| page.facts.as_ref());
            match key {
                KeyCode::Char('+') | KeyCode::Char('=') => {
                    if let Some(facts) = facts {
                        self.page_view.zoom_in(facts);
                    }
                    return ReaderAction::None;
                }
                KeyCode::Char('-') => {
                    if let Some(facts) = facts {
                        self.page_view.zoom_out(facts);
                    }
                    return ReaderAction::None;
                }
                KeyCode::Char('0') => {
                    self.page_view.zoom_reset();
                    return ReaderAction::None;
                }
                KeyCode::Left if self.page_view.can_pan_horizontal() => {
                    if let Some(facts) = facts {
                        let (dx, _) = self.page_view.pan_step();
                        self.page_view.pan_by(-dx, 0, facts);
                    }
                    return ReaderAction::None;
                }
                KeyCode::Right if self.page_view.can_pan_horizontal() => {
                    if let Some(facts) = facts {
                        let (dx, _) = self.page_view.pan_step();
                        self.page_view.pan_by(dx, 0, facts);
                    }
                    return ReaderAction::None;
                }
                KeyCode::Up | KeyCode::Down => {
                    if let Some(facts) = facts {
                        let (_, dy) = self.page_view.pan_step();
                        self.page_view.pan_by(
                            0,
                            if key == KeyCode::Down { dy } else { -dy },
                            facts,
                        );
                    }
                    return ReaderAction::None;
                }
                KeyCode::PageUp | KeyCode::PageDown => {
                    if self.page_view.can_pan_vertical() {
                        if let Some(facts) = facts {
                            let dy = self.page_view.page_pan_step();
                            self.page_view.pan_by(
                                0,
                                if key == KeyCode::PageDown { dy } else { -dy },
                                facts,
                            );
                        }
                    } else if key == KeyCode::PageUp && self.target > 0 {
                        self.go(self.target - 1);
                    } else if key == KeyCode::PageDown && self.target + 1 < count {
                        self.go(self.target + 1);
                    }
                    return ReaderAction::None;
                }
                KeyCode::Home | KeyCode::End => {
                    if let Some(facts) = facts {
                        self.page_view.pan_to_edge(key == KeyCode::End, facts);
                    }
                    return ReaderAction::None;
                }
                _ => {}
            }
        }
        match code {
            KeyCode::Left | KeyCode::Char('[') if self.target > 0 => self.go(self.target - 1),
            KeyCode::Right | KeyCode::Char(']') if self.target + 1 < count => {
                self.go(self.target + 1)
            }
            KeyCode::Up | KeyCode::Down => self.scroll(code == KeyCode::Down, 1),
            KeyCode::PageUp | KeyCode::PageDown => {
                self.scroll(code == KeyCode::PageDown, self.rows)
            }
            KeyCode::Home => self.top = 0,
            KeyCode::End => self.top = self.max_top,
            KeyCode::Char('v') if self.selection.is_some() => self.selection = None,
            KeyCode::Char('v') => {
                if let Some(page) = self.current_page() {
                    if let Some(sel) = SelectionState::enter(page, self.top) {
                        self.selection = Some(sel);
                    } else {
                        *notice = "No usable text on this page to select.".into();
                    }
                }
            }
            KeyCode::Char('N') => self.step_hit(false, notice),
            KeyCode::Char('n') if shift => {
                self.step_hit(false, notice);
            }
            KeyCode::Char('n') if !self.search.hits.is_empty() && self.selection.is_none() => {
                self.step_hit(true, notice)
            }
            KeyCode::Char('h') if !self.busy => {
                return ReaderAction::OpenCapture {
                    highlight_only: true,
                };
            }
            KeyCode::Char('n' | 'a') if !self.busy => {
                return ReaderAction::OpenCapture {
                    highlight_only: false,
                };
            }
            KeyCode::Char('q') if !self.busy => {
                return ReaderAction::QuoteIntoDraft;
            }
            KeyCode::Char('c') if !self.busy => {
                return ReaderAction::CiteThisPage;
            }
            KeyCode::Char('g') => self.panel = Some(Panel::Jump(Editor::from_text(""))),
            KeyCode::Char('b') => self.panel = Some(Panel::Bookmarks(0)),
            KeyCode::Char('B') if self.record.bookmarks.len() == BOOKMARKS => {
                *notice = format!("This PDF already has {BOOKMARKS} bookmarks.");
            }
            KeyCode::Char('B') if !self.busy => {
                if let Some(page) = self.current_page() {
                    let mut editor = Editor::from_text(&format!("Page {}", page.index + 1));
                    editor.scene_end();
                    self.panel = Some(Panel::Name(editor, None, page.index));
                }
            }
            _ => {}
        }
        ReaderAction::None
    }

    fn panel_key(&mut self, key: KeyCode, notice: &mut String) {
        let count = self.count.unwrap_or(1);
        let Some(panel) = self.panel.take() else {
            return;
        };
        self.panel = match (panel, key) {
            (Panel::Finding(_), KeyCode::Esc) => {
                if let Some(scan) = self.scan.take() {
                    scan.store(true, Ordering::Relaxed);
                }
                self.scan_id = self.scan_id.wrapping_add(1);
                if self.cache.get(self.target).is_some() {
                    self.busy = false;
                }
                None
            }
            (Panel::Search(..), KeyCode::Esc) => {
                self.search.cancel();
                None
            }
            (Panel::Name(_, Some(index), _) | Panel::Remove(index), KeyCode::Esc) => {
                Some(Panel::Bookmarks(index))
            }
            (_, KeyCode::Esc) => None,
            (Panel::Search(editor, selected), KeyCode::Enter) => {
                let query = editor.text().trim().to_owned();
                if query.is_empty() {
                    *notice = "Enter text to search for.".into();
                    Some(Panel::Search(editor, selected))
                } else if query == self.search.query && !self.search.hits.is_empty() {
                    let index = selected.min(self.search.hits.len().saturating_sub(1));
                    self.jump_to_hit(index);
                    None
                } else {
                    self.start_search(query);
                    Some(Panel::Search(editor, 0))
                }
            }
            (Panel::Search(editor, mut selected), key)
                if matches!(
                    key,
                    KeyCode::Up | KeyCode::Down | KeyCode::PageUp | KeyCode::PageDown
                ) =>
            {
                let len = self.search.hits.len();
                if len > 0 {
                    match key {
                        KeyCode::PageUp => selected = selected.saturating_sub(self.rows),
                        KeyCode::PageDown => {
                            selected = (selected + self.rows).min(len.saturating_sub(1));
                        }
                        _ => choose(&mut selected, len, key),
                    }
                }
                Some(Panel::Search(editor, selected))
            }
            (Panel::Jump(editor), KeyCode::Enter) => {
                let text = editor.text();
                let input = text.trim();
                if !input.is_empty() && input.bytes().all(|b| b.is_ascii_digit()) {
                    if let Ok(page) = input.parse::<u32>()
                        && (1..=count).contains(&page)
                    {
                        self.go(page - 1);
                        None
                    } else {
                        *notice = format!("Enter a file page from 1 to {count}.");
                        Some(Panel::Jump(editor))
                    }
                } else {
                    let label = text.strip_prefix("label:").unwrap_or(input);
                    if label.is_empty() {
                        *notice = "Enter a file page or PDF page label.".into();
                        Some(Panel::Jump(editor))
                    } else if self.busy {
                        *notice = "Wait for the PDF request to finish.".into();
                        Some(Panel::Jump(editor))
                    } else {
                        let stop = Arc::new(AtomicBool::new(false));
                        self.scan_id = self.scan_id.wrapping_add(1);
                        let id = self.scan_id;
                        self.busy = true;
                        if self.send(Job::Label(id, label.into(), Arc::clone(&stop))) {
                            self.scan = Some(stop);
                            Some(Panel::Finding(label.into()))
                        } else {
                            self.busy = false;
                            None
                        }
                    }
                }
            }
            (Panel::Matches(_, pages, index), KeyCode::Enter) => {
                self.go(pages[index]);
                None
            }
            (Panel::Matches(label, pages, mut index), key) => {
                choose(&mut index, pages.len(), key);
                Some(Panel::Matches(label, pages, index))
            }
            (Panel::Bookmarks(index), key)
                if index < self.record.bookmarks.len()
                    && matches!(key, KeyCode::Enter | KeyCode::Char('e') | KeyCode::Delete) =>
            {
                let bookmark = &self.record.bookmarks[index];
                match key {
                    KeyCode::Enter => {
                        self.go(bookmark.page);
                        None
                    }
                    KeyCode::Char('e') => {
                        let mut editor = Editor::from_text(&bookmark.name);
                        editor.scene_end();
                        Some(Panel::Name(editor, Some(index), bookmark.page))
                    }
                    _ => Some(Panel::Remove(index)),
                }
            }
            (Panel::Bookmarks(mut index), key) => {
                choose(&mut index, self.record.bookmarks.len(), key);
                Some(Panel::Bookmarks(index))
            }
            (Panel::Name(editor, index, page), KeyCode::Enter) => {
                let text = editor.text();
                let name = text.trim();
                if name.is_empty() {
                    *notice = "Enter a bookmark name.".into();
                    Some(Panel::Name(editor, index, page))
                } else {
                    if let Some(index) = index {
                        self.record.bookmarks[index].name = name.into();
                    } else {
                        self.record.bookmarks.push(Bookmark {
                            name: name.into(),
                            page,
                        });
                    }
                    self.dirty = true;
                    *notice = self.flush().unwrap_or_else(|| "PDF bookmark saved.".into());
                    index.map(Panel::Bookmarks)
                }
            }
            (Panel::Remove(index), KeyCode::Enter) => {
                self.record.bookmarks.remove(index);
                self.dirty = true;
                *notice = self
                    .flush()
                    .unwrap_or_else(|| "PDF bookmark removed.".into());
                Some(Panel::Bookmarks(
                    index.min(self.record.bookmarks.len().saturating_sub(1)),
                ))
            }
            (panel, _) => {
                self.panel = Some(panel);
                self.edit_field(key, None);
                return;
            }
        };
    }

    fn draw(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        theme: &Theme,
        pictures: Option<&mut crate::display::FramePictures>,
        visible: bool,
    ) {
        if area.is_empty() {
            self.page_view.retire();
            return;
        }
        self.graphical = pictures.is_some();
        if !visible || !self.graphical {
            self.page_view.retire();
        }
        let [head, position, label, rest] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(1),
        ])
        .areas(area);
        frame.render_widget(
            Paragraph::new(self.title.as_str()).style(Style::default().fg(theme.accent)),
            head,
        );
        if let Some(count) = self.count {
            frame.render_widget(Paragraph::new(file_page(self.target, count)), position);
        }
        if let Some(page) = self.cache.get(self.target)
            && let Some(text) = &page.label
        {
            frame.render_widget(Paragraph::new(format!("PDF page label · {text}")), label);
        }
        if let Some(form) = &mut self.capture {
            self.page_view.retire();
            form.draw(frame, rest, theme);
            return;
        }
        if self.panel.is_some() {
            self.page_view.retire();
            self.draw_panel(frame, rest, theme);
            return;
        }
        let show_original = visible && self.showing_original();
        let control_text = if self.reattach.is_some() {
            "Reattach Brain note · ←→ Page · v Select · Enter Confirm reattach · Esc Cancel"
        } else if show_original {
            "[] Page · +-0 Zoom · o Fitted text · Ctrl-F Find · v Select · a Note · c Cite · Esc Back"
        } else if self.selection.is_some() {
            "Shift+arrows Select · Ctrl-C Copy · h Highlight · a Note · q Quote · Esc Clear"
        } else {
            "←→ Page · Ctrl-F Find · v Select · a Note · c Cite · g Go to page · b Bookmarks · Esc Back · F1 Help"
        };
        let controls = Paragraph::new(control_text)
            .wrap(Wrap { trim: true })
            .style(Style::default().fg(theme.dim));
        let foot_rows = to_u16(controls.line_count(rest.width)).min(rest.height.saturating_sub(2));
        let [status, body, foot] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Min(1),
            Constraint::Length(foot_rows),
        ])
        .areas(rest);
        frame.render_widget(controls, foot);
        self.rows = usize::from(body.height).max(1);
        let mut tile_to_send = None;
        let detail;
        let notice = if let Some(error) = &self.error {
            error.as_str()
        } else if self.count.is_none() {
            "Opening PDF…"
        } else if self.busy && self.scan.is_none() {
            "Loading PDF page…"
        } else if let Some(page) = self.cache.get_mut(self.target) {
            page.ensure_wrapped(body.width);

            if self.resolved_marks_page != Some(page.index) {
                self.resolved_marks =
                    if self.marks.is_empty() || self.marks_page != Some(page.index) {
                        Vec::new()
                    } else {
                        page.mapped()
                            .map(|m| capture::mark_ranges_for_page(&m, &page.fitted, &self.marks))
                            .unwrap_or_default()
                    };
                self.resolved_marks_page = Some(page.index);
            }
            let marks = &self.resolved_marks;
            let overlays = if show_original {
                original_page_overlays(
                    page,
                    marks,
                    self.search.active_highlight,
                    self.selection.as_ref(),
                )
            } else {
                Vec::new()
            };
            if show_original && let (Some(facts), Some(layer)) = (&page.facts, pictures) {
                if let Some((scroll_page, unit_idx)) = self.pending_scroll_to
                    && scroll_page == page.index
                {
                    let (lo, hi) = self
                        .search
                        .active_highlight
                        .filter(|h| h.0 == page.index)
                        .map(|(_, s, e)| (s, e))
                        .or_else(|| {
                            self.selection
                                .as_ref()
                                .filter(|s| s.page == page.index)
                                .and_then(SelectionState::range)
                        })
                        .unwrap_or((unit_idx, unit_idx.saturating_add(1)));
                    if let Some(rect) = page.fitted.unit_bounds(&page.layer, lo, hi).next() {
                        let _ = self.page_view.pan_to_pdf_rect(rect, facts, body);
                    }
                    self.pending_scroll_to = None;
                }
                tile_to_send = self.page_view.frame(
                    page.index,
                    facts,
                    &page.layer.glyphs,
                    None,
                    self.selection
                        .as_ref()
                        .filter(|s| s.page == page.index && s.range().is_none())
                        .and_then(|s| page.fitted.units.get(s.caret)?.source_offset),
                    &overlays,
                    body,
                    layer,
                    self.busy,
                );
                let zoom = self.page_view.zoom_label();
                detail = if let Some(err) = &self.page_view.render_error {
                    format!("Original page · {zoom} · {err}")
                } else if self.page_view.budget_full {
                    format!("Original page · {zoom} · Image memory limit reached")
                } else if self.page_view.tile_pending() {
                    format!("Original page · {zoom} · Drawing…")
                } else {
                    format!("Original page · {zoom}")
                };
                detail.as_str()
            } else {
                if let Some((scroll_page, unit_idx)) = self.pending_scroll_to
                    && scroll_page == page.index
                {
                    self.pending_scroll_to = None;
                    let row = page.row_for_unit(unit_idx);
                    self.top = row.saturating_sub(self.rows / 3);
                }
                let total_rows = page.wrapped_lines().len();
                self.max_top = total_rows.saturating_sub(self.rows);
                self.top = self.top.min(self.max_top);
                let lines = render_page_lines(
                    page,
                    self.selection.as_ref(),
                    self.search.active_highlight,
                    marks,
                    theme,
                );
                frame.render_widget(Paragraph::new(lines).scroll((to_u16(self.top), 0)), body);
                if let Some(restored) = &self.restored_notice {
                    restored.as_str()
                } else if !self.marks.is_empty() {
                    detail = format!("{} · {} Brain marks", page.notice, self.marks.len());
                    detail.as_str()
                } else {
                    page.notice
                }
            }
        } else {
            "Loading PDF page…"
        };
        if self.error.is_some() {
            frame.render_widget(Paragraph::new(notice).wrap(Wrap { trim: true }), body);
        } else {
            frame.render_widget(Paragraph::new(notice), status);
        }
        if let Some(req) = tile_to_send {
            self.send(Job::Tile(req.page, req.tile, req.generation, req.cancel));
        }
    }

    fn draw_panel(&mut self, frame: &mut Frame, area: Rect, theme: &Theme) {
        let count = self.count.unwrap_or(1);
        let [head, body, foot] = panel_areas(area);
        let style = Style::default().fg(theme.text);
        let Some(panel) = self.panel.as_mut() else {
            return;
        };
        let (title, hint) = match panel {
            Panel::Search(editor, selected) => {
                let [input, summary, results] = Layout::vertical([
                    Constraint::Length(1),
                    Constraint::Length(1),
                    Constraint::Min(1),
                ])
                .areas(body);
                self.rows = usize::from(results.height).max(1);
                draw_draft(frame, editor, input, style, true);
                frame.render_widget(
                    Paragraph::new(self.search.summary_line())
                        .style(Style::default().fg(theme.dim)),
                    summary,
                );
                let chosen = (*selected).min(self.search.hits.len().saturating_sub(1));
                draw_choices(frame, results, theme, chosen, |i| {
                    self.search.row_label(i, count)
                });
                (
                    "Find in book…",
                    "Enter Search or jump · ↑↓ Choose · Esc Cancel",
                )
            }
            Panel::Jump(editor) => {
                draw_draft(frame, editor, body, style, true);
                (
                    "Go to page…",
                    "Enter file page or PDF label (label:12 for a numeric label) · Esc Cancel",
                )
            }
            Panel::Finding(label) => {
                frame.render_widget(Paragraph::new(label.as_str()), body);
                ("Looking for PDF page label…", "Esc Cancel")
            }
            Panel::Matches(label, pages, index) => {
                draw_choices(frame, body, theme, *index, |i| {
                    Some(format!(
                        "{} · PDF page label {label}",
                        file_page(*pages.get(i)?, count)
                    ))
                });
                (
                    "Choose a file page with this PDF label",
                    "↑↓ Choose · Enter Jump · Esc Cancel",
                )
            }
            Panel::Bookmarks(index) => {
                if self.record.bookmarks.is_empty() {
                    frame.render_widget(
                        Paragraph::new("No PDF bookmarks yet. Press Shift-B on a page to add one."),
                        body,
                    );
                } else {
                    draw_choices(frame, body, theme, *index, |i| {
                        let bookmark = self.record.bookmarks.get(i)?;
                        Some(format!(
                            "{} · {}",
                            file_page(bookmark.page, count),
                            bookmark.name
                        ))
                    });
                }
                (
                    "Bookmarks",
                    "↑↓ Choose · Enter Jump · e Rename · Delete Remove · Esc Back",
                )
            }
            Panel::Name(editor, index, _) => {
                draw_draft(frame, editor, body, style, true);
                (
                    if index.is_some() {
                        "Rename bookmark…"
                    } else {
                        "Add bookmark…"
                    },
                    "Enter Save · Esc Cancel",
                )
            }
            Panel::Remove(index) => {
                frame.render_widget(
                    Paragraph::new(self.record.bookmarks[*index].name.as_str()),
                    body,
                );
                ("Remove bookmark?", "Enter Remove · Esc Cancel")
            }
        };
        frame.render_widget(
            Paragraph::new(title).style(Style::default().fg(theme.accent)),
            head,
        );
        frame.render_widget(
            Paragraph::new(hint)
                .style(Style::default().fg(theme.dim))
                .wrap(Wrap { trim: true }),
            foot,
        );
    }
}

fn file_page(index: u32, count: u32) -> String {
    format!("File page {} of {count}", index + 1)
}

fn panel_areas(area: Rect) -> [Rect; 3] {
    Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(1),
        Constraint::Length(2),
    ])
    .areas(area)
}

fn choose(selected: &mut usize, len: usize, key: KeyCode) {
    let last = len.saturating_sub(1);
    match key {
        KeyCode::Down => *selected = (*selected + 1).min(last),
        KeyCode::Up => *selected = selected.saturating_sub(1),
        KeyCode::Home => *selected = 0,
        KeyCode::End => *selected = last,
        _ => {}
    }
}

fn draw_choices(
    frame: &mut Frame,
    area: Rect,
    theme: &Theme,
    selected: usize,
    choice: impl Fn(usize) -> Option<String>,
) {
    let visible = usize::from(area.height);
    let first = selected.saturating_add(1).saturating_sub(visible);
    let lines: Vec<_> = (first..first + visible)
        .map_while(|index| choice(index).map(|text| (index, text)))
        .map(|(index, text)| {
            let mark = if index == selected { '›' } else { ' ' };
            Line::styled(
                format!("{mark} {text}"),
                row_style(theme, index == selected),
            )
        })
        .collect();
    frame.render_widget(Paragraph::new(lines), area);
}

fn original_page_overlays(
    page: &CachedPage,
    marks: &[(usize, usize)],
    active_highlight: Option<(u32, usize, usize)>,
    selection: Option<&SelectionState>,
) -> Vec<PageOverlay> {
    const LIMIT: usize = 4096;

    // Reserve capacity for the active selection first, then the active search hit,
    // then spend the remaining allowance on saved marks so dense marks never hide
    // the writer's live selection.
    let sel_overlays: Vec<PageOverlay> = selection
        .filter(|s| s.page == page.index)
        .and_then(SelectionState::range)
        .map(|(lo, hi)| {
            page.fitted
                .unit_bounds(&page.layer, lo, hi)
                .take(LIMIT)
                .map(|rect| PageOverlay {
                    rect,
                    kind: page::OverlayKind::Selection,
                })
                .collect()
        })
        .unwrap_or_default();

    let hit_room = LIMIT.saturating_sub(sel_overlays.len());
    let hit_overlays: Vec<PageOverlay> = active_highlight
        .filter(|h| h.0 == page.index)
        .map(|(_, lo, hi)| {
            page.fitted
                .unit_bounds(&page.layer, lo, hi)
                .take(hit_room)
                .map(|rect| PageOverlay {
                    rect,
                    kind: page::OverlayKind::SearchHit,
                })
                .collect()
        })
        .unwrap_or_default();

    let mark_room = LIMIT.saturating_sub(sel_overlays.len() + hit_overlays.len());
    let mut overlays =
        Vec::with_capacity((sel_overlays.len() + hit_overlays.len() + mark_room).min(LIMIT));
    for &(lo, hi) in marks {
        let rem = mark_room.saturating_sub(overlays.len());
        if rem == 0 {
            break;
        }
        overlays.extend(
            page.fitted
                .unit_bounds(&page.layer, lo, hi)
                .take(rem)
                .map(|rect| PageOverlay {
                    rect,
                    kind: page::OverlayKind::SavedMark,
                }),
        );
    }
    overlays.extend(hit_overlays);
    overlays.extend(sel_overlays);
    overlays
}

/// Where the next pointer event starts from: the native drag in progress if
/// there is one, otherwise the selection's single source span.
fn pointer_start_selection(selection: Option<&SelectionState>) -> Option<Selection> {
    let state = selection?;
    if let Some((anchor, focus)) = state.pointer_drag {
        return Some(Selection { anchor, focus });
    }
    let (anchor, focus) = state.source_span?;
    if state.anchor.is_some_and(|a| a > state.caret) {
        Some(Selection {
            anchor: focus,
            focus: anchor,
        })
    } else {
        Some(Selection { anchor, focus })
    }
}

/// Turn a native pointer selection into the reader's fitted selection, keeping
/// the native anchor and focus so the drag survives a split into several
/// source spans.
fn selection_from_pointer(page: &CachedPage, sel: Selection) -> Option<SelectionState> {
    let mut state = SelectionState::enter(page, 0)?;
    let range = sel.range();
    state.source_spans = vec![range];
    state.source_span = Some(range);
    state.rehydrate(page);
    if sel.focus < sel.anchor
        && let Some(anchor) = state.anchor
    {
        state.anchor = Some(state.caret);
        state.caret = anchor;
    }
    state.pointer_drag = Some((sel.anchor, sel.focus));
    Some(state)
}

fn selection_snapshot(
    selection: Option<&SelectionState>,
    page: &CachedPage,
) -> Result<Option<capture::SelectionSnapshot>, capture::SnapshotError> {
    let Some(sel) = selection.filter(|sel| sel.page == page.index) else {
        return Ok(None);
    };
    let Some((anchor, focus)) = sel.range() else {
        return Ok(None);
    };
    let spans = page.fitted.source_spans(anchor, focus);
    let Some(mapped) = page.mapped() else {
        return Ok(None);
    };
    mapped
        .selection_snapshot(capture::TextSelection { anchor, focus }, &spans)
        .map(Some)
}

/// The highlight a reattach would save. `Ok(None)` means nothing is selected
/// on this page, so the note is deliberately reattached to the page alone.
/// `Err(())` means a passage is selected but cannot be saved as a highlight
/// (for example too many separate runs), so the reattach must not go ahead.
fn reattach_selection(
    selection: Option<&SelectionState>,
    page: &CachedPage,
) -> Result<Option<capture::SelectionSnapshot>, ()> {
    let selected = selection.is_some_and(|sel| sel.page == page.index && sel.range().is_some());
    match selection_snapshot(selection, page) {
        Ok(Some(snapshot)) => Ok(Some(snapshot)),
        Ok(None) if selected => Err(()),
        Ok(None) => Ok(None),
        Err(_) => Err(()),
    }
}

enum ReattachOutcome {
    Saved(String),
    Refused(String),
}

fn commit_pdf_reattach(
    store: &mut PagedBrain,
    reattach: &capture::ReattachPending,
    new_media_sha256: &str,
    page_index: u32,
    page_label: Option<String>,
    page_count: Option<u32>,
    selection: Option<capture::SelectionSnapshot>,
) -> anyhow::Result<ReattachOutcome> {
    let Some(body) = store.note(reattach.node).map_err(anyhow::Error::msg)? else {
        return Ok(ReattachOutcome::Refused(
            "That Brain note is gone, so there is no source to reattach.".into(),
        ));
    };
    let grimoire_brain::pdf_reference::ParsedNote::Valid {
        user_note,
        reference: current,
        ..
    } = grimoire_brain::pdf_reference::parse_note_body(&body)
    else {
        return Ok(ReattachOutcome::Refused(
            "That Brain note changed while you were choosing, so it was left alone.".into(),
        ));
    };
    if current.target != reattach.old_reference.target
        || current.anchor != reattach.old_reference.anchor
    {
        return Ok(ReattachOutcome::Refused(
            "That Brain note's PDF link changed while you were choosing, so it was left alone."
                .into(),
        ));
    }
    let mut updated = *current;
    updated.target.media_sha256 = new_media_sha256.to_owned();
    updated.target.page_index = page_index;
    updated.display.page_label = page_label;
    updated.display.page_count = page_count;
    let quote_shortened = if let Some(snap) = selection {
        capture::fit_reattach_highlight(&mut updated, snap)
    } else {
        updated.anchor = None;
        false
    };
    store
        .update_pdf_capture(reattach.node, &user_note, &updated)
        .map_err(anyhow::Error::msg)?;
    let notice = if quote_shortened {
        "Reattached Brain note to this PDF (quote shortened to fit the record limit).".into()
    } else {
        "Reattached Brain note to this PDF.".into()
    };
    Ok(ReattachOutcome::Saved(notice))
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use grimoire_brain::library::{Edition, Media, MediaKind, bibliography_for_work};
    use grimoire_brain::model::{Builtin, Place};

    use super::worker::JOB_QUEUE_CAPACITY;
    use super::*;
    use crate::pdf_reader::{PageFacts, Rect as PdfRect};

    fn dummy_facts() -> PageFacts {
        PageFacts {
            crop: PdfRect {
                left: 0.0,
                bottom: 0.0,
                right: 300.0,
                top: 400.0,
            },
            width: 300.0,
            height: 400.0,
            rotation: 0,
            label: None,
            images: false,
            other_content: false,
        }
    }

    #[test]
    fn cr262_4968535290_a_background_notice_reaches_the_reader() {
        let dir = tempfile::tempdir().unwrap();
        let mut store =
            PagedBrain::open_library(&dir.path().join("library"), &dir.path().join("cache"))
                .unwrap();
        let edition = store
            .create_work(
                Place::default(),
                Edition::new(bibliography_for_work(Builtin::Book, "Sample", &[]), 0),
            )
            .unwrap();
        let (mut reader, _jobs, events) = reader_with_mock_worker(dir.path(), edition);
        events
            .send(Event::Notice(
                grimoire_brain::bounded_store::READABLE_COPY_DIFFERS,
            ))
            .unwrap();
        assert_eq!(
            reader.poll(&mut store).as_deref(),
            Some(grimoire_brain::bounded_store::READABLE_COPY_DIFFERS)
        );
    }

    fn reader_with_mock_worker(
        dir: &Path,
        edition: EditionKey,
    ) -> (Reader, mpsc::Receiver<Job>, mpsc::SyncSender<Event>) {
        let (jobs_tx, jobs_rx) = mpsc::sync_channel(JOB_QUEUE_CAPACITY);
        let (events_tx, events_rx) = mpsc::sync_channel(32);
        let media = Media {
            kind: MediaKind::Pdf,
            name: "Sample.pdf".into(),
            sha256: "a".repeat(64),
            size: 1024,
        };
        let path = dir.join("sample-record.json");
        let record = Record::load(&path, media.sha256.clone());
        let reader = Reader {
            edition,
            media,
            title: "Sample.pdf".into(),
            worker: Some(Worker::from_channels(jobs_tx, events_rx)),
            count: None,
            target: 0,
            cache: PageCache::default(),
            search: SearchState::default(),
            selection: None,
            pending_scroll_to: None,
            busy: false,
            error: None,
            panel: None,
            capture: None,
            marks: Vec::new(),
            pending_restore: None,
            reattach: None,
            restored_notice: None,
            restored_quote: None,
            scan: None,
            scan_id: 0,
            top: 0,
            max_top: 0,
            rows: 20,
            path,
            record,
            dirty: false,
            page_view: PageView::default(),
            graphical: false,
            view_mode: ViewMode::Fitted,
            marks_page: None,
            resolved_marks: Vec::new(),
            resolved_marks_page: None,
            pending_page: None,
            pending_tile: None,
            pending_label: None,
            pending_search: None,
        };
        (reader, jobs_rx, events_tx)
    }

    #[test]
    fn cr261_review_end_caret_stays_in_a_one_row_pane() {
        let dir = tempfile::tempdir().unwrap();
        let mut store =
            PagedBrain::open_library(&dir.path().join("library"), &dir.path().join("cache"))
                .expect("open_library");
        let edition = store
            .create_work(
                Place::default(),
                Edition::new(bibliography_for_work(Builtin::Book, "Sample", &[]), 0),
            )
            .expect("create_work");
        let (mut reader, _jobs, _events) = reader_with_mock_worker(dir.path(), edition);
        let facts = PageFacts {
            width: 600.0,
            height: 800.0,
            crop: PdfRect {
                left: 0.0,
                bottom: 0.0,
                right: 600.0,
                top: 800.0,
            },
            rotation: 0,
            label: None,
            images: false,
            other_content: true,
        };
        let glyphs: Vec<crate::pdf_reader::Glyph> = "alpha beta gamma"
            .chars()
            .enumerate()
            .map(|(i, ch)| crate::pdf_reader::Glyph {
                offset: u32::try_from(i).unwrap(),
                value: ch,
                bounds: Some(PdfRect {
                    left: 20.0 + i as f32 * 8.0,
                    bottom: 700.0,
                    right: 27.0 + i as f32 * 8.0,
                    top: 712.0,
                }),
                generated: false,
            })
            .collect();
        let mut page = CachedPage::from_result(0, facts, Ok(glyphs));
        // Row 0: "alpha " (0..6), Row 1: "beta " (6..11), Row 2: "gamma".
        page.ensure_wrapped(10);
        reader.selection = SelectionState::enter(&page, 0);
        reader.cache.insert(page, 0, 0);
        reader.count = Some(1);
        reader.target = 0;
        reader.rows = 1;
        reader.top = 0;

        let mut notice = String::new();
        let _ = reader.key(KeyEvent::from(KeyCode::End), &mut notice);
        let sel = reader.selection.as_ref().expect("still selecting");
        assert_eq!(sel.caret, 6, "End lands at the end of row 0");
        let page = reader.cache.get(0).unwrap();
        assert_eq!(sel.caret_row(page), 0);
        assert_eq!(
            reader.top, 0,
            "the row that owns the End caret stays in view"
        );
    }

    fn reader_with_mock_worker(
        dir: &Path,
        edition: EditionKey,
    ) -> (Reader, mpsc::Receiver<Job>, mpsc::SyncSender<Event>) {
        let (jobs_tx, jobs_rx) = mpsc::sync_channel(JOB_QUEUE_CAPACITY);
        let (events_tx, events_rx) = mpsc::sync_channel(32);
        let media = Media {
            kind: MediaKind::Pdf,
            name: "Sample.pdf".into(),
            sha256: "a".repeat(64),
            size: 1024,
        };
        let path = dir.join("sample-record.json");
        let record = Record::load(&path, media.sha256.clone());
        let reader = Reader {
            edition,
            media,
            title: "Sample.pdf".into(),
            worker: Some(Worker::from_channels(jobs_tx, events_rx)),
            count: None,
            target: 0,
            cache: PageCache::default(),
            search: SearchState::default(),
            selection: None,
            pending_scroll_to: None,
            busy: false,
            error: None,
            panel: None,
            capture: None,
            marks: Vec::new(),
            pending_restore: None,
            reattach: None,
            restored_notice: None,
            restored_quote: None,
            scan: None,
            scan_id: 0,
            top: 0,
            max_top: 0,
            rows: 20,
            path,
            record,
            dirty: false,
            page_view: PageView::default(),
            graphical: false,
            view_mode: ViewMode::Fitted,
            marks_page: None,
            resolved_marks: Vec::new(),
            resolved_marks_page: None,
            pending_page: None,
            pending_tile: None,
            pending_label: None,
            pending_search: None,
        };
        (reader, jobs_rx, events_tx)
    }

    #[test]
    fn rc36_cr249_039_cancelled_label_lookup_does_not_complete_next_lookup() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut store =
            PagedBrain::open_library(&dir.path().join("library"), &dir.path().join("cache"))
                .expect("open_library");
        let edition = store
            .create_work(
                Place::default(),
                Edition::new(bibliography_for_work(Builtin::Book, "Sample", &[]), 0),
            )
            .expect("create_work");
        let (mut reader, jobs_rx, events_tx) = reader_with_mock_worker(dir.path(), edition);
        events_tx.send(Event::Opened(5)).expect("open");
        events_tx
            .send(Event::Page(0, Ok((dummy_facts(), Ok(Vec::new())))))
            .expect("page 0");
        let _ = reader.poll(&mut store);
        while jobs_rx.try_recv().is_ok() {}

        let mut notice = String::new();
        // Start label lookup A.
        let _ = reader.key(KeyEvent::from(KeyCode::Char('g')), &mut notice);
        let _ = reader.key(KeyEvent::from(KeyCode::Char('i')), &mut notice);
        let _ = reader.key(KeyEvent::from(KeyCode::Enter), &mut notice);
        let id_a = match jobs_rx.try_recv().expect("job A") {
            Job::Label(id, _, _) => id,
            _ => panic!("expected label job A"),
        };

        // Cancel A with Esc, then start label lookup B.
        let _ = reader.key(KeyEvent::from(KeyCode::Esc), &mut notice);
        let _ = reader.key(KeyEvent::from(KeyCode::Char('g')), &mut notice);
        let _ = reader.key(KeyEvent::from(KeyCode::Char('v')), &mut notice);
        let _ = reader.key(KeyEvent::from(KeyCode::Enter), &mut notice);
        let id_b = match jobs_rx.try_recv().expect("job B") {
            Job::Label(id, _, _) => id,
            _ => panic!("expected label job B"),
        };
        assert_ne!(id_a, id_b);

        // Stale reply from cancelled lookup A must not close lookup B.
        events_tx
            .send(Event::Labels(id_a, Ok(Vec::new())))
            .expect("stale A");
        let poll_notice = reader.poll(&mut store);
        assert!(poll_notice.is_none());
        assert!(matches!(reader.panel, Some(Panel::Finding(ref l)) if l == "v"));

        // Reply from lookup B completes it.
        events_tx
            .send(Event::Labels(id_b, Ok(vec![3])))
            .expect("reply B");
        let _ = reader.poll(&mut store);
        assert_eq!(reader.target, 3);
    }

    #[test]
    fn rc36_cr249_041_cancelled_search_ignores_in_flight_hits() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut store =
            PagedBrain::open_library(&dir.path().join("library"), &dir.path().join("cache"))
                .expect("open_library");
        let edition = store
            .create_work(
                Place::default(),
                Edition::new(bibliography_for_work(Builtin::Book, "Sample", &[]), 0),
            )
            .expect("create_work");
        let (mut reader, _jobs_rx, events_tx) = reader_with_mock_worker(dir.path(), edition);
        events_tx.send(Event::Opened(5)).expect("open");
        let _ = reader.poll(&mut store);

        reader.start_search("needle".into());
        let search_id = reader.search.id;
        assert!(reader.search.is_running());

        // Writer presses Esc to cancel the running search.
        let mut notice = String::new();
        let _ = reader.key(KeyEvent::from(KeyCode::Esc), &mut notice);
        assert!(!reader.search.is_running());

        // In-flight hits with the same search ID must be ignored after cancel.
        events_tx
            .send(Event::SearchHits {
                id: search_id,
                hits: vec![super::text::SearchHit {
                    page: 0,
                    label: None,
                    fitted_start: 0,
                    fitted_end: 6,
                    source_start: 0,
                    source_end: 5,
                    snippet: "needle".into(),
                }],
                skipped_no_text: 0,
                failed_pages: 0,
            })
            .expect("send hits");
        let _ = reader.poll(&mut store);
        assert!(
            reader.search.hits.is_empty(),
            "hits from a cancelled search must not be added"
        );
    }

    #[allow(clippy::cast_possible_truncation)] // small test fixtures
    #[test]
    fn rc36_cr249_006_late_source_page_reply_does_not_restore_selection_after_page_turn() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut store =
            PagedBrain::open_library(&dir.path().join("library"), &dir.path().join("cache"))
                .expect("open_library");
        let edition = store
            .create_work(
                Place::default(),
                Edition::new(bibliography_for_work(Builtin::Book, "Sample", &[]), 0),
            )
            .expect("create_work");
        let (mut reader, _jobs_rx, events_tx) = reader_with_mock_worker(dir.path(), edition);
        let facts = dummy_facts();
        let glyphs: Vec<crate::pdf_reader::Glyph> = "Hello world"
            .chars()
            .enumerate()
            .map(|(i, ch)| crate::pdf_reader::Glyph {
                offset: i as u32,
                value: ch,
                bounds: Some(PdfRect {
                    left: 10.0 + (i as f32) * 8.0,
                    bottom: 300.0,
                    right: 17.0 + (i as f32) * 8.0,
                    top: 312.0,
                }),
                generated: false,
            })
            .collect();
        reader.pending_restore = Some(capture::PendingRestore {
            reference: PdfSourceReference {
                version: grimoire_brain::pdf_reference::RECORD_VERSION,
                target: grimoire_brain::pdf_reference::PdfSourceTarget {
                    edition,
                    media_sha256: reader.media.sha256.clone(),
                    page_index: 0,
                },
                display: grimoire_brain::pdf_reference::PdfSourceDisplay {
                    title: "Sample".into(),
                    credits: String::new(),
                    page_label: None,
                    page_count: Some(5),
                    quote: Some("Hello".into()),
                },
                anchor: Some(grimoire_brain::pdf_reference::PdfHighlightAnchor {
                    anchor_version: grimoire_brain::pdf_reference::ANCHOR_VERSION,
                    text_layer_version: TEXT_LAYER_VERSION,
                    crop: grimoire_brain::pdf_reference::PdfRect {
                        left: 0.0,
                        bottom: 0.0,
                        right: 300.0,
                        top: 400.0,
                    },
                    rotation: 0,
                    rects: Vec::new(),
                    char_span: Some(grimoire_brain::pdf_reference::CharSpan { start: 0, end: 5 }),
                    char_spans: Vec::new(),
                    exact_quote: "Hello".into(),
                    prefix: String::new(),
                    suffix: " world".into(),
                }),
            },
        });
        events_tx.send(Event::Opened(5)).expect("open");
        let _ = reader.poll(&mut store);
        assert_eq!(reader.target, 0);

        // Writer turns to page 1 before page 0's reply arrives.
        let mut notice = String::new();
        let _ = reader.key(KeyEvent::from(KeyCode::Char(']')), &mut notice);
        assert_eq!(reader.target, 1);
        assert!(reader.pending_restore.is_none());

        // Late reply for page 0 arrives; selection must NOT be restored.
        events_tx
            .send(Event::Page(0, Ok((facts, Ok(glyphs)))))
            .expect("late page 0");
        let _ = reader.poll(&mut store);
        assert!(
            reader.selection.is_none(),
            "late page 0 reply must not install selection after writer turned to page 1"
        );
    }

    #[allow(clippy::cast_possible_truncation)] // small test fixtures
    #[test]
    fn rc36_cr249_007_resolved_brain_marks_are_cached_across_redraws() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut store =
            PagedBrain::open_library(&dir.path().join("library"), &dir.path().join("cache"))
                .expect("open_library");
        let edition = store
            .create_work(
                Place::default(),
                Edition::new(bibliography_for_work(Builtin::Book, "Sample", &[]), 0),
            )
            .expect("create_work");
        let (mut reader, _jobs_rx, events_tx) = reader_with_mock_worker(dir.path(), edition);
        let facts = dummy_facts();
        let glyphs: Vec<crate::pdf_reader::Glyph> = "Cached mark text"
            .chars()
            .enumerate()
            .map(|(i, ch)| crate::pdf_reader::Glyph {
                offset: i as u32,
                value: ch,
                bounds: Some(PdfRect {
                    left: 10.0 + (i as f32) * 8.0,
                    bottom: 300.0,
                    right: 17.0 + (i as f32) * 8.0,
                    top: 312.0,
                }),
                generated: false,
            })
            .collect();
        events_tx.send(Event::Opened(1)).expect("open");
        events_tx
            .send(Event::Page(0, Ok((facts, Ok(glyphs)))))
            .expect("page 0");
        let _ = reader.poll(&mut store);

        let backend = ratatui::backend::TestBackend::new(80, 24);
        let mut terminal = ratatui::Terminal::new(backend).expect("terminal");
        let theme = crate::theme::default_theme();
        assert_eq!(reader.resolved_marks_page, None);
        terminal
            .draw(|frame| reader.draw(frame, frame.area(), &theme, None, true))
            .expect("draw 1");
        assert_eq!(reader.resolved_marks_page, Some(0));

        // Seed a sentinel in the cache to verify the second draw reuses it without recomputing.
        reader.resolved_marks.push((0, 6));
        terminal
            .draw(|frame| reader.draw(frame, frame.area(), &theme, None, true))
            .expect("draw 2");
        assert_eq!(reader.resolved_marks, vec![(0, 6)]);

        // Refreshing marks invalidates the cached resolution.
        reader.refresh_marks(&mut store);
        assert_eq!(reader.resolved_marks_page, None);
        assert!(reader.resolved_marks.is_empty());
    }

    #[allow(clippy::cast_possible_truncation)] // small test fixtures
    #[test]
    fn rc36_cr249_008_original_view_pans_to_offscreen_search_hit_at_high_zoom() {
        // Draws real page tiles, so hold the shared bitmap budget like the page tests do.
        let _guard = crate::app::read::BITMAP_BUDGET_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().expect("tempdir");
        let mut store =
            PagedBrain::open_library(&dir.path().join("library"), &dir.path().join("cache"))
                .expect("open_library");
        let edition = store
            .create_work(
                Place::default(),
                Edition::new(bibliography_for_work(Builtin::Book, "Sample", &[]), 0),
            )
            .expect("create_work");
        let (mut reader, _jobs_rx, events_tx) = reader_with_mock_worker(dir.path(), edition);
        reader.view_mode = ViewMode::Original;
        let facts = dummy_facts();
        // Place a hit near the bottom of the 400pt page (low PDF y = 20..32).
        let glyphs: Vec<crate::pdf_reader::Glyph> = "needle"
            .chars()
            .enumerate()
            .map(|(i, ch)| crate::pdf_reader::Glyph {
                offset: i as u32,
                value: ch,
                bounds: Some(PdfRect {
                    left: 200.0 + (i as f32) * 8.0,
                    bottom: 20.0,
                    right: 207.0 + (i as f32) * 8.0,
                    top: 32.0,
                }),
                generated: false,
            })
            .collect();
        events_tx.send(Event::Opened(1)).expect("open");
        events_tx
            .send(Event::Page(0, Ok((facts.clone(), Ok(glyphs)))))
            .expect("page 0");
        let _ = reader.poll(&mut store);

        let backend = ratatui::backend::TestBackend::new(80, 24);
        let mut terminal = ratatui::Terminal::new(backend).expect("terminal");
        let theme = crate::theme::default_theme();
        let mut pics = crate::display::FramePictures::default();
        // Initial draw establishes viewport_area, then zoom in to 3x so the bottom is offscreen.
        terminal
            .draw(|frame| reader.draw(frame, frame.area(), &theme, Some(&mut pics), true))
            .expect("draw 1");
        reader.page_view.zoom_in(&facts);
        reader.page_view.zoom_in(&facts);
        reader.page_view.zoom_in(&facts);
        reader.page_view.zoom_in(&facts);
        // Zoom keeps the centre; go back to the top of the page so the hit is offscreen.
        reader.page_view.pan_by(-100_000, -100_000, &facts);
        assert_eq!(reader.page_view.pan_offset(), (0, 0));

        // Jump to the search hit at the bottom of the page.
        reader.search.hits.push(super::text::SearchHit {
            page: 0,
            label: None,
            fitted_start: 0,
            fitted_end: 6,
            source_start: 0,
            source_end: 5,
            snippet: "needle".into(),
        });
        reader.jump_to_hit(0);
        assert!(reader.pending_scroll_to.is_some());

        terminal
            .draw(|frame| reader.draw(frame, frame.area(), &theme, Some(&mut pics), true))
            .expect("draw 2");
        assert!(reader.pending_scroll_to.is_none());
        let (_, pan_y) = reader.page_view.pan_offset();
        assert!(
            pan_y > 0,
            "Original view must pan vertically to reveal an offscreen search hit"
        );
    }

    #[test]
    fn cr261_4967620966_search_hit_on_another_page_keeps_its_reveal() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut store =
            PagedBrain::open_library(&dir.path().join("library"), &dir.path().join("cache"))
                .expect("open_library");
        let edition = store
            .create_work(
                Place::default(),
                Edition::new(bibliography_for_work(Builtin::Book, "Sample", &[]), 0),
            )
            .expect("create_work");
        let (mut reader, _jobs_rx, events_tx) = reader_with_mock_worker(dir.path(), edition);
        events_tx.send(Event::Opened(3)).expect("open");
        events_tx
            .send(Event::Page(0, Ok((dummy_facts(), Ok(Vec::new())))))
            .expect("page 0");
        let _ = reader.poll(&mut store);
        assert_eq!(reader.target, 0);

        reader.search.hits.push(super::text::SearchHit {
            page: 2,
            label: None,
            fitted_start: 40,
            fitted_end: 46,
            source_start: 40,
            source_end: 46,
            snippet: "needle".into(),
        });
        reader.jump_to_hit(0);
        assert_eq!(reader.target, 2);
        assert_eq!(
            reader.pending_scroll_to,
            Some((2, 40)),
            "a search hit on another page must still be revealed once that page loads"
        );

        // A reveal left over from another page is still dropped on a page change.
        reader.pending_scroll_to = Some((2, 40));
        reader.go(1);
        assert!(reader.pending_scroll_to.is_none());
    }

    #[test]
    fn rc36_cr249_073_deferred_page_dispatches_on_poll_without_stale_page_reply() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut store =
            PagedBrain::open_library(&dir.path().join("library"), &dir.path().join("cache"))
                .expect("open_library");
        let edition = store
            .create_work(
                Place::default(),
                Edition::new(bibliography_for_work(Builtin::Book, "Sample", &[]), 0),
            )
            .expect("create_work");
        let (mut reader, jobs_rx, events_tx) = reader_with_mock_worker(dir.path(), edition);

        events_tx.send(Event::Opened(20)).expect("open");
        let _ = reader.poll(&mut store);

        let turns = u32::try_from(JOB_QUEUE_CAPACITY + 4).expect("turns");
        let mut notice = String::new();
        for _ in 0..turns {
            let _ = reader.key(KeyEvent::from(KeyCode::Char(']')), &mut notice);
        }
        assert_eq!(reader.target, turns);
        assert_eq!(reader.pending_page, Some(turns));

        // Drain the channel without sending any Event::Page(0) reply.
        while jobs_rx.try_recv().is_ok() {}

        // A single poll with no incoming worker events must dispatch the deferred target.
        let _ = reader.poll(&mut store);
        let sent = jobs_rx
            .try_recv()
            .expect("deferred page must be sent on poll");
        assert!(matches!(sent, Job::Page(p) if p == turns));
        assert_eq!(reader.pending_page, None);
    }

    #[test]
    fn rc36_cr249_004_enter_while_loading_keeps_reattach_pending() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut store =
            PagedBrain::open_library(&dir.path().join("library"), &dir.path().join("cache"))
                .expect("open_library");
        let edition = store
            .create_work(
                Place::default(),
                Edition::new(bibliography_for_work(Builtin::Book, "Sample", &[]), 0),
            )
            .expect("create_work");
        let (mut reader, _jobs_rx, _events_tx) = reader_with_mock_worker(dir.path(), edition);
        reader.reattach = Some(capture::ReattachPending {
            node: grimoire_brain::model::NodeId::Note(grimoire_brain::model::OpId {
                clock: 99,
                device: 1,
            }),
            user_note: "Note".into(),
            old_reference: PdfSourceReference {
                version: grimoire_brain::pdf_reference::RECORD_VERSION,
                target: grimoire_brain::pdf_reference::PdfSourceTarget {
                    edition,
                    media_sha256: "b".repeat(64),
                    page_index: 0,
                },
                display: grimoire_brain::pdf_reference::PdfSourceDisplay {
                    title: "Sample".into(),
                    credits: String::new(),
                    page_label: None,
                    page_count: Some(1),
                    quote: None,
                },
                anchor: None,
            },
        });
        let _app_dir = tempfile::tempdir().expect("tempdir");
        let mut app = App::with(
            grimoire_core::project::Project::load(_app_dir.path()).expect("project"),
            crate::app::Setup {
                music: Default::default(),
                theme: crate::theme::default_theme(),
                settings: Default::default(),
                background: false,
            },
        )
        .expect("app");
        app.commonplace.store = Some(store);
        app.commonplace.read.pdf.book = Some(reader);

        // Press Enter while page 0 is not loaded yet.
        assert!(app.on_read_pdf_key(KeyEvent::from(KeyCode::Enter)));
        assert!(
            app.commonplace
                .read
                .pdf
                .book
                .as_ref()
                .is_some_and(|b| b.reattach.is_some()),
            "reattach must stay pending while the destination page is still loading"
        );
    }

    #[test]
    fn rc36_cr249_005_reattach_rejects_cached_error_page_without_changing_note() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut store =
            PagedBrain::open_library(&dir.path().join("library"), &dir.path().join("cache"))
                .expect("open_library");
        let edition = store
            .create_work(
                Place::default(),
                Edition::new(bibliography_for_work(Builtin::Book, "Sample", &[]), 0),
            )
            .expect("create_work");
        let today = store
            .ensure_today(chrono::NaiveDate::from_ymd_opt(2026, 12, 11).expect("date"))
            .expect("today");
        let old_ref = PdfSourceReference {
            version: grimoire_brain::pdf_reference::RECORD_VERSION,
            target: grimoire_brain::pdf_reference::PdfSourceTarget {
                edition,
                media_sha256: "b".repeat(64),
                page_index: 0,
            },
            display: grimoire_brain::pdf_reference::PdfSourceDisplay {
                title: "Sample".into(),
                credits: String::new(),
                page_label: None,
                page_count: Some(1),
                quote: None,
            },
            anchor: None,
        };
        let node = store
            .save_pdf_capture(
                Place {
                    parent: Some(today),
                    after: None,
                },
                "Keep this note",
                &old_ref,
            )
            .expect("save note");
        let before = store.note(node).expect("read").expect("exists");

        let (mut reader, _jobs_rx, events_tx) = reader_with_mock_worker(dir.path(), edition);
        reader.reattach = Some(capture::ReattachPending {
            node,
            user_note: "Keep this note".into(),
            old_reference: old_ref,
        });
        events_tx.send(Event::Opened(1)).expect("open");
        events_tx
            .send(Event::Page(
                0,
                Err(Error::Pdf(crate::pdf_reader::Failure::InvalidPage)),
            ))
            .expect("page error");
        let _ = reader.poll(&mut store);
        assert!(reader.current_page().is_some_and(|p| p.facts.is_none()));

        let _app_dir = tempfile::tempdir().expect("tempdir");
        let mut app = App::with(
            grimoire_core::project::Project::load(_app_dir.path()).expect("project"),
            crate::app::Setup {
                music: Default::default(),
                theme: crate::theme::default_theme(),
                settings: Default::default(),
                background: false,
            },
        )
        .expect("app");
        app.commonplace.store = Some(store);
        app.commonplace.read.pdf.book = Some(reader);

        assert!(app.on_read_pdf_key(KeyEvent::from(KeyCode::Enter)));
        assert!(
            app.commonplace
                .read
                .pdf
                .book
                .as_ref()
                .is_some_and(|b| b.reattach.is_some()),
            "reattach must stay pending when destination page is an error entry"
        );
        let after = app
            .commonplace
            .store
            .as_mut()
            .expect("store")
            .note(node)
            .expect("read")
            .expect("exists");
        assert_eq!(after, before, "saved note must remain unchanged");
    }

    #[test]
    fn rc36_cr249_070_esc_cancelling_unsent_pending_label_releases_busy_and_scan() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut store =
            PagedBrain::open_library(&dir.path().join("library"), &dir.path().join("cache"))
                .expect("open_library");
        let edition = store
            .create_work(
                Place::default(),
                Edition::new(bibliography_for_work(Builtin::Book, "Sample", &[]), 0),
            )
            .expect("create_work");
        let (mut reader, jobs_rx, events_tx) = reader_with_mock_worker(dir.path(), edition);
        events_tx.send(Event::Opened(5)).expect("open");
        events_tx
            .send(Event::Page(0, Ok((dummy_facts(), Ok(Vec::new())))))
            .expect("page 0");
        let _ = reader.poll(&mut store);
        while jobs_rx.try_recv().is_ok() {}

        // Fill the worker queue with search submissions without setting reader.busy.
        for i in 0..JOB_QUEUE_CAPACITY {
            reader.start_search(format!("q{i}"));
        }
        assert!(!reader.busy);

        // Start a label lookup while the channel is full -> enters pending_label, sets busy & scan.
        let mut notice = String::new();
        let _ = reader.key(KeyEvent::from(KeyCode::Char('g')), &mut notice);
        let _ = reader.key(KeyEvent::from(KeyCode::Char('i')), &mut notice);
        let _ = reader.key(KeyEvent::from(KeyCode::Enter), &mut notice);
        assert!(reader.pending_label.is_some());
        assert!(reader.busy);
        assert!(reader.scan.is_some());

        // Press Esc to cancel the unsent label lookup, then flush_pending_jobs.
        let _ = reader.key(KeyEvent::from(KeyCode::Esc), &mut notice);
        while jobs_rx.try_recv().is_ok() {}
        let _ = reader.poll(&mut store);

        assert!(reader.pending_label.is_none());
        assert!(reader.scan.is_none());
        assert!(
            !reader.busy,
            "busy must be cleared after cancelling an unsent label lookup"
        );
    }

    #[test]
    fn rc36_cr249_071_highlight_reports_span_limit_for_65_interleaved_column_runs() {
        let crop = PdfRect {
            left: 0.0,
            bottom: 0.0,
            right: 600.0,
            top: 2000.0,
        };
        let facts = PageFacts {
            width: 600.0,
            height: 2000.0,
            crop,
            rotation: 0,
            label: Some("1".into()),
            images: false,
            other_content: true,
        };
        let mut glyphs = Vec::new();
        let mut offset = 0u32;
        let mut push_line = |text: &str, x0: f32, y0: f32| {
            for (i, ch) in text.chars().enumerate() {
                let left = x0 + (i as f32) * 8.0;
                glyphs.push(crate::pdf_reader::Glyph {
                    offset,
                    value: ch,
                    bounds: Some(PdfRect {
                        left,
                        bottom: y0,
                        right: left + 7.0,
                        top: y0 + 10.0,
                    }),
                    generated: false,
                });
                offset += 1;
            }
            glyphs.push(crate::pdf_reader::Glyph {
                offset,
                value: '\n',
                bounds: None,
                generated: true,
            });
            offset += 1;
        };
        for row in 0..65usize {
            let y = 1950.0 - (row as f32) * 20.0;
            push_line(&format!("L{row:02}."), 50.0, y);
            push_line(&format!("R{row:02}."), 350.0, y);
        }

        let dir = tempfile::tempdir().expect("tempdir");
        let mut store =
            PagedBrain::open_library(&dir.path().join("library"), &dir.path().join("cache"))
                .expect("open_library");
        let edition = store
            .create_work(
                Place::default(),
                Edition::new(bibliography_for_work(Builtin::Book, "Sample", &[]), 0),
            )
            .expect("create_work");
        let (mut reader, _jobs_rx, events_tx) = reader_with_mock_worker(dir.path(), edition);
        events_tx.send(Event::Opened(1)).expect("open");
        events_tx
            .send(Event::Page(0, Ok((facts, Ok(glyphs)))))
            .expect("page 0");
        let _ = reader.poll(&mut store);

        let page = reader.current_page().expect("page 0");
        let left_end = page
            .fitted
            .text
            .find("\n\nR00.")
            .expect("two-column separation");
        let left_units = page.fitted.text[..left_end].chars().count();
        let mut sel = SelectionState::enter(page, 0).expect("sel");
        sel.anchor = Some(0);
        sel.caret = left_units;
        sel.refresh_cached(page);
        assert!(matches!(
            selection_snapshot(Some(&sel), page),
            Err(capture::SnapshotError::TooManySpans {
                count: 65,
                limit: 64
            })
        ));

        reader.selection = Some(sel);
        let _app_dir = tempfile::tempdir().expect("tempdir");
        let mut app = App::with(
            grimoire_core::project::Project::load(_app_dir.path()).expect("project"),
            crate::app::Setup {
                music: Default::default(),
                theme: crate::theme::default_theme(),
                settings: Default::default(),
                background: false,
            },
        )
        .expect("app");
        app.commonplace.store = Some(store);
        app.commonplace.read.pdf.book = Some(reader);

        assert!(app.on_read_pdf_key(KeyEvent::from(KeyCode::Char('h'))));
        assert!(
            app.msg.contains("limit 64"),
            "expected highlight limit message, got: {}",
            app.msg
        );
        assert!(
            app.commonplace
                .read
                .pdf
                .book
                .as_ref()
                .is_some_and(|b| b.capture.is_none()),
            "capture form must not open when selection exceeds span limit"
        );
    }

    #[test]
    fn page_turns_filling_worker_queue_stay_open_and_land_on_latest_page() {
        let Ok(dir) = tempfile::tempdir() else {
            panic!("tempdir must succeed");
        };
        let Ok(mut store) =
            PagedBrain::open_library(&dir.path().join("library"), &dir.path().join("cache"))
        else {
            panic!("open_library must succeed");
        };
        let Ok(edition) = store.create_work(
            Place::default(),
            Edition::new(bibliography_for_work(Builtin::Book, "Sample", &[]), 0),
        ) else {
            panic!("create_work must succeed");
        };
        let (mut reader, jobs_rx, events_tx) = reader_with_mock_worker(dir.path(), edition);

        assert!(events_tx.send(Event::Opened(20)).is_ok());
        let _ = reader.poll(&mut store);
        assert_eq!(reader.count, Some(20));
        assert_eq!(reader.target, 0);

        // Worker is busy and does not drain jobs_rx while the writer presses `]` more
        // times than JOB_QUEUE_CAPACITY (8 slots).
        let Ok(turns) = u32::try_from(JOB_QUEUE_CAPACITY + 4) else {
            panic!("turn count must fit in u32");
        };
        let mut notice = String::new();
        for _ in 0..turns {
            let _ = reader.key(KeyEvent::from(KeyCode::Char(']')), &mut notice);
        }

        assert!(
            reader.worker.is_some(),
            "full worker channel must not tear down the PDF session: {:?}",
            reader.error
        );
        assert!(
            reader.error.is_none(),
            "unexpected error: {:?}",
            reader.error
        );
        assert_eq!(reader.target, turns);

        // Worker finishes page 0 and drains the queued jobs from the channel.
        let mut drained = 0usize;
        while jobs_rx.try_recv().is_ok() {
            drained += 1;
        }
        assert_eq!(drained, JOB_QUEUE_CAPACITY);

        assert!(
            events_tx
                .send(Event::Page(0, Ok((dummy_facts(), Ok(Vec::new())))))
                .is_ok()
        );
        let _ = reader.poll(&mut store);

        assert!(reader.worker.is_some());
        assert!(reader.error.is_none());

        // The reader must send the latest requested page now that the channel has room.
        let mut latest_sent = None;
        while let Ok(job) = jobs_rx.try_recv() {
            if let Job::Page(index) = job {
                latest_sent = Some(index);
            }
        }
        assert_eq!(latest_sent, Some(turns));

        assert!(
            events_tx
                .send(Event::Page(turns, Ok((dummy_facts(), Ok(Vec::new())))))
                .is_ok()
        );
        let _ = reader.poll(&mut store);

        assert!(reader.worker.is_some());
        assert!(reader.error.is_none());
        assert!(!reader.busy);
        assert_eq!(reader.target, turns);
        assert_eq!(reader.current_page().map(|p| p.index), Some(turns));

        // Actual worker disconnection must still tear down the session cleanly.
        drop(jobs_rx);
        let _ = reader.key(KeyEvent::from(KeyCode::Char(']')), &mut notice);
        assert!(reader.worker.is_none());
        assert!(reader.error.is_some());
    }

    #[allow(clippy::cast_possible_truncation)] // small test fixtures
    #[test]
    fn nrev_141_008_restore_scrolls_long_page_into_view_and_page_change_cancels() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut store =
            PagedBrain::open_library(&dir.path().join("library"), &dir.path().join("cache"))
                .expect("open_library");
        let edition = store
            .create_work(
                Place::default(),
                Edition::new(bibliography_for_work(Builtin::Book, "LongPage", &[]), 0),
            )
            .expect("create_work");
        let (mut reader, _jobs_rx, events_tx) = reader_with_mock_worker(dir.path(), edition);
        let facts = dummy_facts();

        // Build a 60-line page where line 50 (1-indexed) holds the target phrase.
        let mut glyphs = Vec::new();
        let mut offset = 0u32;
        let mut target_start = 0u32;
        let mut target_end = 0u32;
        for line_no in 1..=60u32 {
            let text = if line_no == 50 {
                "Line 50: TARGET RESTORED HIGHLIGHT PHRASE."
            } else {
                "Filler line of ordinary prose on this page."
            };
            let y = 780.0 - (line_no as f32) * 12.0;
            for (i, ch) in text.chars().enumerate() {
                if line_no == 50 && i == 9 {
                    target_start = offset;
                }
                glyphs.push(crate::pdf_reader::Glyph {
                    offset,
                    value: ch,
                    bounds: Some(PdfRect {
                        left: 10.0 + (i as f32) * 6.0,
                        bottom: y,
                        right: 15.0 + (i as f32) * 6.0,
                        top: y + 10.0,
                    }),
                    generated: false,
                });
                offset += 1;
                if line_no == 50 && i == 40 {
                    target_end = offset;
                }
            }
            if line_no < 60 {
                glyphs.push(crate::pdf_reader::Glyph {
                    offset,
                    value: '\n',
                    bounds: None,
                    generated: true,
                });
                offset += 1;
            }
        }

        reader.pending_restore = Some(capture::PendingRestore {
            reference: PdfSourceReference {
                version: grimoire_brain::pdf_reference::RECORD_VERSION,
                target: grimoire_brain::pdf_reference::PdfSourceTarget {
                    edition,
                    media_sha256: reader.media.sha256.clone(),
                    page_index: 0,
                },
                display: grimoire_brain::pdf_reference::PdfSourceDisplay {
                    title: "LongPage".into(),
                    credits: String::new(),
                    page_label: None,
                    page_count: Some(2),
                    quote: Some("TARGET RESTORED HIGHLIGHT PHRASE".into()),
                },
                anchor: Some(grimoire_brain::pdf_reference::PdfHighlightAnchor {
                    anchor_version: grimoire_brain::pdf_reference::ANCHOR_VERSION,
                    text_layer_version: TEXT_LAYER_VERSION,
                    crop: grimoire_brain::pdf_reference::PdfRect {
                        left: facts.crop.left,
                        bottom: facts.crop.bottom,
                        right: facts.crop.right,
                        top: facts.crop.top,
                    },
                    rotation: 0,
                    rects: Vec::new(),
                    char_span: Some(grimoire_brain::pdf_reference::CharSpan {
                        start: target_start,
                        end: target_end,
                    }),
                    char_spans: Vec::new(),
                    exact_quote: "TARGET RESTORED HIGHLIGHT PHRASE".into(),
                    prefix: "Line 50: ".into(),
                    suffix: ".".into(),
                }),
            },
        });

        events_tx.send(Event::Opened(2)).expect("open");
        let _ = reader.poll(&mut store);
        events_tx
            .send(Event::Page(0, Ok((facts, Ok(glyphs)))))
            .expect("page 0");
        let _ = reader.poll(&mut store);

        // Draw at 80x24: the first settled frame must reveal line 50's restored words.
        let theme = crate::theme::default_theme();
        let backend = ratatui::backend::TestBackend::new(80, 24);
        let mut terminal = ratatui::Terminal::new(backend).unwrap();
        terminal
            .draw(|f| {
                let area = f.area();
                reader.draw(f, area, &theme, None, true);
            })
            .unwrap();
        let buf = terminal.backend().buffer();
        let mut screen = String::new();
        for y in 0..buf.area.height {
            for x in 0..buf.area.width {
                screen.push_str(buf[(x, y)].symbol());
            }
            screen.push('\n');
        }
        assert!(
            screen.contains("TARGET RESTORED HIGHLIGHT PHRASE"),
            "restored selection on line 50 must be visible on the first 80x24 frame; top={}",
            reader.top
        );
        let copied = reader
            .selection
            .as_ref()
            .and_then(|s| s.copy_text(reader.cache.get(0)));
        assert_eq!(copied.as_deref(), Some("TARGET RESTORED HIGHLIGHT PHRASE"));

        // Changing pages before a queued scroll is drawn must cancel pending_scroll_to.
        reader.pending_scroll_to = Some((0, 0));
        reader.go(1);
        assert!(
            reader.pending_scroll_to.is_none(),
            "changing pages must cancel a queued scroll reveal"
        );
    }
}

#[cfg(test)]
mod overlay_tests {
    use super::*;
    use crate::pdf_reader::{Glyph, PageFacts, Rect as PdfRect};
    use grimoire_brain::pdf_reference::{PdfSourceDisplay, PdfSourceTarget, RECORD_VERSION};

    fn two_column_page() -> CachedPage {
        let crop = PdfRect {
            left: 0.0,
            bottom: 0.0,
            right: 600.0,
            top: 800.0,
        };
        let facts = PageFacts {
            width: 600.0,
            height: 800.0,
            crop,
            rotation: 0,
            label: Some("1".into()),
            images: false,
            other_content: true,
        };
        let mut glyphs = Vec::new();
        let mut offset = 0u32;
        let mut push_line = |text: &str, x0: f32, y0: f32, newline: bool| {
            for (i, ch) in text.chars().enumerate() {
                let left = x0 + (i as f32) * 8.0;
                glyphs.push(Glyph {
                    offset,
                    value: ch,
                    bounds: Some(PdfRect {
                        left,
                        bottom: y0,
                        right: left + 7.0,
                        top: y0 + 12.0,
                    }),
                    generated: false,
                });
                offset += 1;
            }
            if newline {
                glyphs.push(Glyph {
                    offset,
                    value: '\n',
                    bounds: None,
                    generated: true,
                });
                offset += 1;
            }
        };
        push_line("Left one.", 50.0, 700.0, true);
        push_line("Right one.", 350.0, 700.0, true);
        push_line("Left two.", 50.0, 680.0, true);
        push_line("Right two.", 350.0, 680.0, false);

        let mut page = CachedPage::from_result(0, facts, Ok(glyphs));
        page.ensure_wrapped(80);
        page
    }

    #[test]
    fn pointer_drag_across_columns_keeps_its_native_anchor_for_the_next_event() {
        let page = two_column_page();
        // Native order is L1, R1, L2, R2. "Left one.\n" takes offsets 0..=9,
        // so offset 14 is inside "Right one.". Reading order puts L2 between
        // them, which splits the fitted selection into several source spans.
        let drag = Selection {
            anchor: 0,
            focus: 14,
        };
        let state = selection_from_pointer(&page, drag).expect("usable page");
        assert!(state.range().is_some());
        assert!(
            state.source_span.is_none(),
            "this drag must split into several source spans: {:?}",
            state.source_spans
        );
        assert_eq!(pointer_start_selection(Some(&state)), Some(drag));

        // Dragging back the other way keeps the direction too.
        let back = Selection {
            anchor: 14,
            focus: 0,
        };
        let state = selection_from_pointer(&page, back).expect("usable page");
        assert_eq!(pointer_start_selection(Some(&state)), Some(back));

        // A keyboard edit ends the drag; the next pointer event then starts
        // from the single source span, as before.
        let mut keyed = selection_from_pointer(
            &page,
            Selection {
                anchor: 0,
                focus: 3,
            },
        )
        .expect("usable page");
        assert!(keyed.move_caret(&page, KeyCode::Right, true));
        assert!(keyed.pointer_drag.is_none());
        let span = keyed.source_span.expect("one source span");
        assert_eq!(
            pointer_start_selection(Some(&keyed)),
            Some(Selection {
                anchor: span.0,
                focus: span.1,
            })
        );
    }

    #[test]
    fn reattach_refuses_a_selection_that_cannot_be_saved_but_allows_page_only() {
        let page = two_column_page();

        // Nothing selected: a deliberate page-only reattach.
        assert!(matches!(reattach_selection(None, &page), Ok(None)));

        // A savable passage becomes the new highlight.
        let mut sel = SelectionState::enter(&page, 0).expect("usable page");
        sel.anchor = Some(0);
        sel.caret = "Left one.".chars().count();
        sel.refresh_cached(&page);
        assert!(matches!(
            reattach_selection(Some(&sel), &page),
            Ok(Some(snapshot)) if snapshot.raw_quote == "Left one."
        ));

        // A selection that capture refuses (here only the space in "Left one.")
        // must stop the reattach instead of silently dropping the highlight.
        let mut blank = SelectionState::enter(&page, 0).expect("usable page");
        blank.anchor = Some(4);
        blank.caret = 5;
        blank.refresh_cached(&page);
        assert!(blank.range().is_some());
        assert!(reattach_selection(Some(&blank), &page).is_err());
    }

    #[test]
    fn two_column_original_overlays_exclude_right_column_for_selection_search_and_marks() {
        let page = two_column_page();
        let l1_l2_len = "Left one.\nLeft two.".chars().count();

        // 1. Active selection L1..L2.
        let mut sel = SelectionState::enter(&page, 0).expect("usable page");
        sel.anchor = Some(0);
        sel.caret = l1_l2_len;
        sel.refresh_cached(&page);

        // 2. Search hit spanning L1 to L2.
        let hits = page.fitted.search("one. Left", 10);
        assert_eq!(hits.len(), 1);
        let active_hit = Some((0u32, hits[0].fitted_start, hits[0].fitted_end));

        // 3. Saved mark on L1..L2.
        let marks = vec![(0usize, l1_l2_len)];

        let overlays = original_page_overlays(&page, &marks, active_hit, Some(&sel));
        assert!(!overlays.is_empty());
        assert!(
            overlays
                .iter()
                .any(|o| o.kind == page::OverlayKind::SavedMark)
        );
        assert!(
            overlays
                .iter()
                .any(|o| o.kind == page::OverlayKind::SearchHit)
        );
        assert!(
            overlays
                .iter()
                .any(|o| o.kind == page::OverlayKind::Selection)
        );
        assert!(
            overlays.iter().all(|o| o.rect.right < 200.0),
            "right-column glyphs must never be highlighted in Original view: {overlays:?}"
        );
    }

    #[test]
    fn rc36_cr249_072_active_selection_remains_visible_when_saved_marks_fill_overlay_limit() {
        let page = two_column_page();
        let l1_len = "Left one.".chars().count();
        let mut sel = SelectionState::enter(&page, 0).expect("usable page");
        sel.anchor = Some(0);
        sel.caret = l1_len;
        sel.refresh_cached(&page);

        // Repeat saved marks enough times to exceed 4,096 glyph rectangles on their own.
        let dense_marks = vec![(0usize, l1_len); 600];
        let overlays = original_page_overlays(&page, &dense_marks, None, Some(&sel));
        assert_eq!(overlays.len(), 4096);
        let sel_count = overlays
            .iter()
            .filter(|o| o.kind == page::OverlayKind::Selection)
            .count();
        assert_eq!(
            sel_count, l1_len,
            "all active selection glyph rects must be preserved even when saved marks fill the cap"
        );
    }

    #[test]
    fn nrev_141_001_reattach_preserves_concurrent_edits_and_refuses_link_conflict() {
        let dir = tempfile::tempdir().unwrap();
        let mut store =
            PagedBrain::open_library(&dir.path().join("library"), &dir.path().join("cache"))
                .unwrap();
        let edition = store
            .create_work(
                grimoire_brain::model::Place::default(),
                grimoire_brain::library::Edition::new(
                    grimoire_brain::library::bibliography_for_work(
                        grimoire_brain::model::Builtin::Book,
                        "Original Title",
                        &[],
                    ),
                    0,
                ),
            )
            .unwrap();
        let old_ref = PdfSourceReference {
            version: RECORD_VERSION,
            target: PdfSourceTarget {
                edition,
                media_sha256: "1".repeat(64),
                page_index: 0,
            },
            display: PdfSourceDisplay {
                title: "Original Title".into(),
                credits: "Author".into(),
                page_label: Some("1".into()),
                page_count: Some(5),
                quote: Some("Old quote".into()),
            },
            anchor: None,
        };
        let today = store.ensure_today(Local::now().date_naive()).unwrap();
        let node = store
            .save_pdf_capture(
                grimoire_brain::model::Place {
                    parent: Some(today),
                    after: None,
                },
                "Original note",
                &old_ref,
            )
            .unwrap();
        let pending = capture::ReattachPending {
            node,
            user_note: "Original note".into(),
            old_reference: old_ref.clone(),
        };

        // Simulate Shift-E in Outline updating both user_note and display.title before confirm.
        let mut edited_ref = old_ref.clone();
        edited_ref.display.title = "Edited Title".into();
        store
            .update_pdf_capture(node, "Updated note wording", &edited_ref)
            .unwrap();

        let new_sha = "2".repeat(64);
        let outcome = commit_pdf_reattach(
            &mut store,
            &pending,
            &new_sha,
            3,
            Some("4".into()),
            Some(10),
            None,
        )
        .unwrap();
        assert!(matches!(outcome, ReattachOutcome::Saved(_)));

        let body = store.note(node).unwrap().unwrap();
        let grimoire_brain::pdf_reference::ParsedNote::Valid {
            user_note,
            reference,
            ..
        } = grimoire_brain::pdf_reference::parse_note_body(&body)
        else {
            panic!("expected valid PDF note");
        };
        assert_eq!(user_note, "Updated note wording");
        assert_eq!(reference.display.title, "Edited Title");
        assert_eq!(reference.target.media_sha256, new_sha);
        assert_eq!(reference.target.page_index, 3);

        // Now confirm with a stale pending whose target no longer matches: must refuse and keep saved link.
        let conflict = commit_pdf_reattach(
            &mut store,
            &pending,
            &"3".repeat(64),
            7,
            Some("8".into()),
            Some(10),
            None,
        )
        .unwrap();
        assert!(matches!(conflict, ReattachOutcome::Refused(_)));
        let body_after = store.note(node).unwrap().unwrap();
        let grimoire_brain::pdf_reference::ParsedNote::Valid {
            reference: after, ..
        } = grimoire_brain::pdf_reference::parse_note_body(&body_after)
        else {
            panic!("expected valid PDF note");
        };
        assert_eq!(after.target.media_sha256, new_sha);
        assert_eq!(after.target.page_index, 3);
    }

    #[test]
    fn nrev_141_003_reattach_applies_capture_budget_to_overlong_cjk_selection() {
        let dir = tempfile::tempdir().unwrap();
        let mut store =
            PagedBrain::open_library(&dir.path().join("library"), &dir.path().join("cache"))
                .unwrap();
        let edition = store
            .create_work(
                grimoire_brain::model::Place::default(),
                grimoire_brain::library::Edition::new(
                    grimoire_brain::library::bibliography_for_work(
                        grimoire_brain::model::Builtin::Book,
                        "CJK Book",
                        &[],
                    ),
                    0,
                ),
            )
            .unwrap();
        let old_ref = PdfSourceReference {
            version: RECORD_VERSION,
            target: PdfSourceTarget {
                edition,
                media_sha256: "1".repeat(64),
                page_index: 0,
            },
            display: PdfSourceDisplay {
                title: "CJK Book".into(),
                credits: String::new(),
                page_label: None,
                page_count: Some(5),
                quote: None,
            },
            anchor: None,
        };
        let today = store.ensure_today(Local::now().date_naive()).unwrap();
        let node = store
            .save_pdf_capture(
                grimoire_brain::model::Place {
                    parent: Some(today),
                    after: None,
                },
                "My note",
                &old_ref,
            )
            .unwrap();
        let pending = capture::ReattachPending {
            node,
            user_note: "My note".into(),
            old_reference: old_ref,
        };

        // 1,400 Chinese characters = 4,200 UTF-8 bytes (> MAX_QUOTE_BYTES = 4,096).
        let crop = grimoire_brain::pdf_reference::PdfRect {
            left: 0.0,
            bottom: 0.0,
            right: 612.0,
            top: 792.0,
        };
        let chars: Vec<capture::MappedChar> = (0..1400u32)
            .map(|i| {
                let row = i / 40;
                let col = i % 40;
                let y = 760.0 - (row as f32) * 14.0;
                capture::MappedChar {
                    ch: '中',
                    offset: i,
                    bounds: Some(grimoire_brain::pdf_reference::PdfRect {
                        left: 40.0 + (col as f32) * 12.0,
                        bottom: y,
                        right: 51.0 + (col as f32) * 12.0,
                        top: y + 12.0,
                    }),
                    discretionary_hyphen: false,
                }
            })
            .collect();
        let mapped = capture::MappedPage {
            crop,
            rotation: 0,
            chars,
        };
        let snap = mapped
            .selection_snapshot(
                capture::TextSelection {
                    anchor: 0,
                    focus: 1400,
                },
                &[(0, 1399)],
            )
            .expect("snapshot succeeds");
        assert_eq!(snap.raw_quote.len(), 4200);

        let new_sha = "4".repeat(64);
        let outcome = commit_pdf_reattach(
            &mut store,
            &pending,
            &new_sha,
            1,
            Some("2".into()),
            Some(5),
            Some(snap),
        )
        .expect("reattach must fit budget and save");
        let ReattachOutcome::Saved(notice) = outcome else {
            panic!("expected Saved outcome");
        };
        assert!(
            notice.contains("shortened"),
            "notice should mention quote shortening: {notice}"
        );

        let body = store.note(node).unwrap().unwrap();
        let grimoire_brain::pdf_reference::ParsedNote::Valid { reference, .. } =
            grimoire_brain::pdf_reference::parse_note_body(&body)
        else {
            panic!("stored reference must parse cleanly");
        };
        let quote = reference.display.quote.as_deref().expect("shortened quote");
        assert!(!quote.is_empty());
        assert!(quote.len() <= grimoire_brain::pdf_reference::MAX_QUOTE_BYTES);
        assert!(quote.chars().all(|c| c == '中'));
        assert_eq!(
            mapped.resolve_mark_spans(&reference),
            Some(vec![(0, 1399)]),
            "whole highlight span must still resolve"
        );
    }
}
