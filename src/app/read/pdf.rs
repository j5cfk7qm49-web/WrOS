//! Fitted text and physical page navigation for the Read desk.

use std::sync::atomic::{AtomicBool, Ordering};

use chrono::Local;
use grimoire_brain::library::{Media, MediaKind};
use grimoire_brain::model::Place;
use grimoire_brain::pdf_reference::{
    ANCHOR_VERSION, AnchorResolution, IndexedPdfReference, PdfHighlightAnchor, PdfSourceReference,
    TEXT_LAYER_VERSION, resolve_anchor,
};

use super::epub::edit;
use super::*;
use crate::pdf_reader::{Error, Glyph, PageFacts};
use state::{BOOKMARKS, Bookmark, NAME_CHARS, Record};
use worker::{Event, Job, Worker, message};

pub(in crate::app) mod capture;
mod page;mod text;pub(crate) mod review;pub(super) mod library;
mod state;
mod worker;

#[derive(Default)]
pub(in crate::app) struct ReadPdf {
    chooser: Option<Attachments>,
    book: Option<Reader>,
    #[cfg(test)]
    data: Option<PathBuf>,
}

struct Attachments {
    edition: EditionKey,
    files: Vec<Media>,
    selected: usize,
}

impl ReadPdf {
    pub(super) fn active(&self) -> bool {
        self.book.is_some() || self.chooser.is_some()
    }

    pub(super) fn has_panel(&self) -> bool {
        self.chooser.is_some()
            || self
                .book
                .as_ref()
                .is_some_and(|book| book.panel.is_some() || book.capture.is_some())
    }

    pub(super) fn editing(&self) -> bool {
        self.book.as_ref().is_some_and(|book| {
            book.capture.is_some() || matches!(book.panel, Some(Panel::Jump(_) | Panel::Name(..)))
        })
    }

    pub(super) fn paste(&mut self, text: &str) {
        if let Some(book) = &mut self.book {
            if let Some(form) = &mut book.capture {
                form.paste(text);
            } else {
                book.edit_field(KeyCode::Null, Some(text));
            }
        }
    }

    pub(super) fn edit_history(&mut self, redo: bool) {
        if let Some(book) = &mut self.book {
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
        if let Some(book) = &mut self.book {
            book.scroll(down, 1);
        }
    }

    pub(super) fn poll(&mut self, store: &mut PagedBrain) -> Option<String> {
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
        let mut reader = Reader::open(root, reference.target.edition, media, &data)?;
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
    ) -> anyhow::Result<()> {
        self.open(store, reattach.old_reference.target.edition, file)?;
        if let Some(book) = &mut self.book {
            book.reattach = Some(reattach);
        }
        Ok(())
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
        let page = book.page.as_ref()?;
        if page.index != book.target {
            return None;
        }
        let selection = book
            .selection
            .and_then(|sel| page.mapped.selection_snapshot(sel));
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
        self.book.as_ref().map(|book| book.title.as_str())
    }

    pub(in crate::app) fn clear(&mut self) {
        self.chooser = None;
        self.book = None;
    }

    fn open(
        &mut self,
        store: &mut PagedBrain,
        edition: EditionKey,
        file: &Media,
    ) -> anyhow::Result<()> {
        let edition_key = edition;
        let edition = store.edition(edition_key).map_err(anyhow::Error::msg)?;
        let media = edition
            .and_then(|edition| edition.files.into_iter().find(|media| media == file))
            .context("This PDF is no longer attached")?;
        let root = store.library_root().map_err(anyhow::Error::msg)?.to_owned();
        let data = grimoire_core::paths::data_dir();
        #[cfg(test)]
        let data = self.data.clone().unwrap_or(data);
        self.book = Some(Reader::open(root, edition_key, media, &data)?);
        Ok(())
    }

    pub(super) fn draw(&mut self, frame: &mut Frame, area: Rect, theme: &Theme) -> bool {
        if let Some(book) = &mut self.book {
            book.draw(frame, area, theme);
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
        self.commonplace.read.pdf.active()
    }

    #[cfg(test)]
    pub(crate) fn set_pdf_data_dir(&mut self, data: PathBuf) {
        self.commonplace.read.pdf.data = Some(data);
    }

    pub(in crate::app) fn pdf_book_open(&self) -> bool {
        self.commonplace.read.pdf.book.is_some()
    }

    pub(in crate::app) fn pdf_has_selection(&self) -> bool {
        self.commonplace.read.pdf.quote_context(true).is_some()
    }

    pub(in crate::app) fn pdf_quote_context(
        &self,
        require_selection: bool,
    ) -> Option<capture::PdfQuoteContext> {
        self.commonplace.read.pdf.quote_context(require_selection)
    }

    pub(in crate::app) fn clear_pdf_selection(&mut self) {
        self.commonplace.read.pdf.clear_selection();
    }

    pub(super) fn on_read_pdf_key(&mut self, key: KeyEvent) -> bool {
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
                ) && let Some(page) = &book.page
                    && page.index == book.target
                {
                    let selection = book
                        .selection
                        .and_then(|sel| page.mapped.selection_snapshot(sel));
                    if highlight_only && selection.is_none() {
                        self.msg = "Select words on this page first (v, then Shift+arrows).".into();
                    } else {
                        let edition = store.edition(book.edition).ok().flatten();
                        book.capture = Some(capture::CaptureForm::for_new_capture(
                            book.edition,
                            edition.as_ref(),
                            book.media.sha256.clone(),
                            &book.title,
                            page.index,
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
                ) && let Some(reattach) = book.reattach.take()
                    && let Some(page) = &book.page
                    && page.index == book.target
                {
                    let selection = book
                        .selection
                        .and_then(|sel| page.mapped.selection_snapshot(sel));
                    let mut updated = reattach.old_reference.clone();
                    updated.target.media_sha256 = book.media.sha256.clone();
                    updated.target.page_index = page.index;
                    updated.display.page_label = page.label.clone();
                    updated.display.page_count = book.count;
                    if let Some(snap) = selection {
                        updated.display.quote = Some(snap.raw_quote);
                        updated.anchor = Some(PdfHighlightAnchor {
                            anchor_version: ANCHOR_VERSION,
                            text_layer_version: TEXT_LAYER_VERSION,
                            crop: snap.crop,
                            rotation: snap.rotation,
                            rects: snap.rects,
                            char_span: snap.char_span,
                            exact_quote: snap.exact_quote,
                            prefix: snap.prefix,
                            suffix: snap.suffix,
                        });
                    } else {
                        updated.anchor = None;
                    }
                    match store.update_pdf_capture(reattach.node, &reattach.user_note, &updated) {
                        Ok(_) => {
                            book.selection = None;
                            book.refresh_marks(store);
                            self.msg = "Reattached Brain note to this PDF.".into();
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

fn open_notice(result: anyhow::Result<()>) -> String {
    result
        .err()
        .map_or_else(String::new, |error| format!("Could not open PDF · {error}"))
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
    page: Option<Page>,
    busy: bool,
    error: Option<String>,
    panel: Option<Panel>,
    capture: Option<capture::CaptureForm>,
    selection: Option<capture::TextSelection>,
    marks: Vec<IndexedPdfReference>,
    pending_restore: Option<capture::PendingRestore>,
    reattach: Option<capture::ReattachPending>,
    restored_notice: Option<String>,
    restored_quote: Option<String>,
    scan: Option<Arc<AtomicBool>>,
    top: usize,
    max_top: usize,
    rows: usize,
    path: PathBuf,
    record: Record,
    dirty: bool,
}

struct Page {
    index: u32,
    label: Option<String>,
    text: String,
    mapped: capture::MappedPage,
    notice: &'static str,
}

impl Page {
    fn new(index: u32, facts: PageFacts, text: Result<Vec<Glyph>, Error>) -> Self {
        let (text, mapped, notice) = match text {
            Ok(glyphs) => {
                let (text, mapped) = capture::MappedPage::from_page(&facts, &glyphs);
                let notice = if !text.trim().is_empty() {
                    if facts.images {
                        "Fitted text · This page also contains images."
                    } else {
                        "Fitted text"
                    }
                } else if facts.images && !facts.other_content {
                    "This appears to be an image-only page."
                } else if !facts.images && !facts.other_content {
                    "Blank page."
                } else {
                    "No usable text on this page."
                };
                (text, mapped, notice)
            }
            Err(error) => {
                let (_, mapped) = capture::MappedPage::from_page(&facts, &[]);
                (String::new(), mapped, message(error))
            }
        };
        Self {
            index,
            label: facts.label,
            text,
            mapped,
            notice,
        }
    }
}

enum Panel {
    Jump(Editor),
    Finding(String),
    Matches(String, Vec<u32>, usize),
    Bookmarks(usize),
    Name(Editor, Option<usize>, u32),
    Remove(usize),
}

impl Reader {
    fn open(root: PathBuf, edition: EditionKey, media: Media, data: &Path) -> anyhow::Result<Self> {
        let path = Record::path(data, &media.sha256).context("Invalid stored PDF identity")?;
        let record = Record::load(&path, media.sha256.clone());
        let title = media.name.clone();
        let worker = Some(Worker::start(root, media.clone())?);
        Ok(Self {
            edition,
            media,
            title,
            worker,
            count: None,
            target: 0,
            page: None,
            busy: false,
            error: None,
            panel: None,
            capture: None,
            selection: None,
            marks: Vec::new(),
            pending_restore: None,
            reattach: None,
            restored_notice: None,
            restored_quote: None,
            scan: None,
            top: 0,
            max_top: 0,
            rows: 1,
            path,
            record,
            dirty: false,
        })
    }

    fn refresh_marks(&mut self, store: &mut PagedBrain) {
        let page_index = self.page.as_ref().map_or(self.target, |p| p.index);
        self.marks = store
            .pdf_references_for_page(&self.media.sha256, page_index)
            .unwrap_or_default();
    }

    fn send(&mut self, job: Job) -> bool {
        if let Some(worker) = &self.worker
            && worker.jobs.try_send(job).is_ok()
        {
            self.busy = true;
            return true;
        }
        self.error = Some(message(Error::Exited).into());
        self.worker = None;
        false
    }

    fn go(&mut self, index: u32) {
        // Keep only the newest destination while the helper finishes its request.
        self.target = index;
        self.selection = None;
        self.restored_notice = None;
        if !self.busy {
            self.top = 0;
            self.error = None;
            self.send(Job::Page(index));
        }
    }

    fn poll(&mut self, store: &mut PagedBrain) -> Option<String> {
        let event = match self.worker.as_ref()?.events.try_recv() {
            Ok(event) => event,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => Event::Failed(message(Error::Exited).into()),
        };
        self.busy = false;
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
            Event::Page(index, result) => {
                let failure = match &result {
                    Err(error) | Ok((_, Err(error))) if !matches!(error, Error::Pdf(_)) => {
                        Some(*error)
                    }
                    _ => None,
                };
                if let Some(error) = failure {
                    self.worker = None;
                    self.error = Some(message(error).into());
                    self.page = None;
                    return None;
                }
                if index != self.target {
                    self.go(self.target);
                    return None;
                }
                let page = match result {
                    Ok((facts, text)) => Page::new(index, facts, text),
                    Err(error) => Page {
                        index,
                        label: None,
                        text: String::new(),
                        mapped: capture::MappedPage {
                            crop: grimoire_brain::pdf_reference::PdfRect {
                                left: 0.0,
                                bottom: 0.0,
                                right: 0.0,
                                top: 0.0,
                            },
                            rotation: 0,
                            chars: Vec::new(),
                        },
                        notice: message(error),
                    },
                };
                let mut restore_notice = None;
                if let Some(pending) = self.pending_restore.take()
                    && pending.reference.target.page_index == index
                    && let Some(anchor) = &pending.reference.anchor
                {
                    let chars = page.mapped.page_chars();
                    match resolve_anchor(
                        anchor,
                        page.mapped.crop,
                        page.mapped.rotation,
                        TEXT_LAYER_VERSION,
                        &chars,
                    ) {
                        AnchorResolution::Restored {
                            char_span: Some(span),
                            ..
                        }
                        | AnchorResolution::Relocated {
                            char_span: span, ..
                        } => {
                            if let Some((start, end)) = page.mapped.span_to_range(span) {
                                self.selection = Some(capture::TextSelection {
                                    anchor: start,
                                    focus: end,
                                });
                            } else {
                                let msg =
                                    "The saved text selection could not be restored on this page.";
                                self.restored_notice = Some(msg.into());
                                restore_notice = Some(msg.into());
                            }
                        }
                        AnchorResolution::Restored {
                            char_span: None, ..
                        } => {}
                        AnchorResolution::Unresolved { reason, .. } => {
                            self.restored_notice = Some(reason.into());
                            restore_notice = Some(reason.into());
                        }
                    }
                }
                self.page = Some(page);
                self.refresh_marks(store);
                if self.record.last != Some(index) {
                    self.record.last = Some(index);
                    self.dirty = true;
                    if let Some(err) = self.flush() {
                        return Some(err);
                    }
                }
                if restore_notice.is_some() {
                    return restore_notice;
                }
            }
            Event::Labels(result) => {
                self.scan = None;
                if let Some(Panel::Finding(label)) = &self.panel {
                    let label = label.clone();
                    self.panel = None;
                    match result {
                        Ok(pages) if pages.is_empty() => {
                            return Some("No such PDF page label.".into());
                        }
                        Ok(pages) if pages.len() == 1 => self.go(pages[0]),
                        Ok(pages) => self.panel = Some(Panel::Matches(label, pages, 0)),
                        Err(error) => return Some(error),
                    }
                } else if self
                    .page
                    .as_ref()
                    .is_none_or(|page| page.index != self.target)
                {
                    self.go(self.target);
                }
            }
            Event::Failed(error) => {
                self.worker = None;
                self.error = Some(error);
            }
        }
        None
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
        if !key.modifiers.difference(KeyModifiers::SHIFT).is_empty() {
            return ReaderAction::None;
        }
        let shift = key.modifiers.contains(KeyModifiers::SHIFT);
        let code = key.code;
        if self.panel.is_some() {
            self.panel_key(code, notice);
            return ReaderAction::None;
        }
        if code == KeyCode::Esc {
            if self.selection.take().is_some() {
                return ReaderAction::None;
            }
            return ReaderAction::Close;
        }
        let Some(count) = self.count else {
            return ReaderAction::None;
        };
        if let Some(mut sel) = self.selection
            && let Some(page) = &self.page
            && page.index == self.target
        {
            let len = page.mapped.len();
            let moved = match code {
                KeyCode::Left => Some(sel.focus.saturating_sub(1)),
                KeyCode::Right => Some((sel.focus + 1).min(len)),
                KeyCode::Up => Some(capture::move_vertical(&page.mapped, sel.focus, false)),
                KeyCode::Down => Some(capture::move_vertical(&page.mapped, sel.focus, true)),
                KeyCode::Home => Some(0),
                KeyCode::End => Some(len),
                _ => None,
            };
            if let Some(next) = moved {
                if shift && next == sel.focus && matches!(code, KeyCode::Left | KeyCode::Right) {
                    *notice = "Selections stay within one PDF page.".into();
                }
                sel.focus = next;
                if !shift {
                    sel.anchor = next;
                }
                self.selection = Some(sel);
                return ReaderAction::None;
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
            KeyCode::Char('v') if !self.busy => {
                if self.selection.take().is_none()
                    && let Some(page) = &self.page
                    && page.index == self.target
                    && page.mapped.len() > 0
                {
                    self.selection = Some(capture::TextSelection {
                        anchor: 0,
                        focus: 0,
                    });
                }
            }
            KeyCode::Char('h') if !self.busy => {
                return ReaderAction::OpenCapture {
                    highlight_only: true,
                };
            }
            KeyCode::Char('n') if !self.busy => {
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
                if let Some(page) = &self.page {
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
                if let Some(scan) = &self.scan {
                    scan.store(true, Ordering::Relaxed);
                }
                None
            }
            (Panel::Name(_, Some(index), _) | Panel::Remove(index), KeyCode::Esc) => {
                Some(Panel::Bookmarks(index))
            }
            (_, KeyCode::Esc) => None,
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
                        if self.send(Job::Label(label.into(), Arc::clone(&stop))) {
                            self.scan = Some(stop);
                            Some(Panel::Finding(label.into()))
                        } else {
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

    fn draw(&mut self, frame: &mut Frame, area: Rect, theme: &Theme) {
        if area.is_empty() {
            return;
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
        if let Some(page) = &self.page
            && page.index == self.target
            && let Some(text) = &page.label
        {
            frame.render_widget(Paragraph::new(format!("PDF page label · {text}")), label);
        }
        if let Some(form) = &mut self.capture {
            form.draw(frame, rest, theme);
            return;
        }
        if self.panel.is_some() {
            self.draw_panel(frame, rest, theme);
            return;
        }
        let control_text = if self.reattach.is_some() {
            "Reattach Brain note · ←→ Page · v Select · Enter Confirm reattach · Esc Cancel"
        } else if self.selection.is_some() {
            "Arrows Caret · Shift+arrows Select (page limit) · h Highlight · n Note · q Quote · c Cite · Esc Clear"
        } else {
            "←→ Page · ↑↓ Scroll · v Select · n Note · c Cite · g Go to page · b Bookmarks · Esc Back · F1 Help"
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
        let status_line: String = if let Some(error) = &self.error {
            error.clone()
        } else if self.count.is_none() {
            "Opening PDF…".into()
        } else if self.busy && self.scan.is_none() {
            "Loading PDF page…".into()
        } else if let Some(page) = &self.page
            && page.index == self.target
        {
            let mark_ranges = capture::mark_ranges_for_page(&page.mapped, &self.marks);
            let text = if self.selection.is_some() || !mark_ranges.is_empty() {
                let lines =
                    capture::styled_fitted_lines(&page.mapped, self.selection, &mark_ranges, theme);
                Paragraph::new(lines).wrap(Wrap { trim: false })
            } else {
                Paragraph::new(page.text.as_str()).wrap(Wrap { trim: false })
            };
            self.max_top = text.line_count(body.width).saturating_sub(self.rows);
            self.top = self.top.min(self.max_top);
            frame.render_widget(text.scroll((to_u16(self.top), 0)), body);
            if let Some(restored) = &self.restored_notice {
                if let Some(quote) = &self.restored_quote {
                    format!("{restored} Saved quote: {quote}")
                } else {
                    restored.clone()
                }
            } else if !self.marks.is_empty() {
                let n = self.marks.len();
                let word = if n == 1 { "Brain mark" } else { "Brain marks" };
                format!("{} · {n} {word}", page.notice)
            } else {
                page.notice.into()
            }
        } else {
            "Loading PDF page…".into()
        };
        if self.error.is_some() {
            let full = if let Some(quote) = &self.restored_quote {
                format!("{status_line}\n\nSaved quote: {quote}")
            } else {
                status_line
            };
            frame.render_widget(Paragraph::new(full).wrap(Wrap { trim: true }), body);
        } else {
            frame.render_widget(Paragraph::new(status_line), status);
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
