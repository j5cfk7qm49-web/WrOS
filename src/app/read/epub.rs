//! EPUB attachment selection and review in the read desk.

use std::ffi::OsStr;

use grimoire_brain::bounded_store::{EpubAttachment, EpubDestination, EpubImport, EpubPaths};
use grimoire_brain::library::epub::{StagedEpub, is_download_ticket, is_epub};
use grimoire_core::epub::display_label;
use serde_json::json;

use crate::app::{outline::DeskView, pair::Mode};

use super::*;

#[derive(Clone)]
pub(in crate::app) struct Target {
    project: PathBuf,
    purpose: Purpose,
}

#[derive(Clone)]
enum Purpose {
    Add(Option<EditionKey>),
    Repair(EditionKey, String),
}

#[derive(Default)]
pub(super) struct ReadEpub {
    drop_entry: Option<crate::app::overlays::import::inbox::DropEntry>,
    dialog: Option<Dialog>,
    pub(crate) book: Option<super::reader::Reader>,
    /// **Save highlight to Brain** or **Add note to Brain…** over the book.
    pub(super) capture: Option<super::reader::capture::EpubCaptureForm>,
    #[cfg(test)]
    pub(super) test_data: Option<PathBuf>,
    pub(super) project: PathBuf,
    selected: usize,
    /// The destination filter changed where no store was at hand (paste, undo, redo).
    refresh: bool,
}

enum Dialog {
    Files(EditionKey, Vec<EpubAttachment>),
    Repair(EditionKey, MediaToRepair),
    Destination(StagedEpub, Editor, Vec<(EditionKey, Edition)>),
    Review(StagedEpub, EpubDestination, Option<Editor>),
    Duplicate(StagedEpub, EpubDestination, EditionKey, String),
    Correct(EditionKey, Edition, EpubPaths),
}

struct MediaToRepair {
    hash: String,
    name: String,
    error: String,
}

impl ReadEpub {
    pub(super) fn active(&self) -> bool {
        self.dialog.is_some()
    }

    fn editor(&mut self) -> Option<&mut Editor> {
        match self.dialog.as_mut()? {
            Dialog::Destination(_, editor, _) | Dialog::Review(_, _, Some(editor)) => Some(editor),
            _ => None,
        }
    }

    pub(super) fn editing(&self) -> bool {
        if self.capture.is_some() {
            return true;
        }
        if self.dialog.is_some() {
            return matches!(
                self.dialog,
                Some(Dialog::Destination(..) | Dialog::Review(_, _, Some(_)))
            );
        }
        if let Some(book) = &self.book {
            return book.editing();
        }
        false
    }

    pub(super) fn paste(&mut self, text: &str) -> bool {
        if let Some(form) = &mut self.capture {
            form.paste(text);
            return true;
        }
        if self.dialog.is_some() {
            if let Some(editor) = self.editor() {
                let text: String = text
                    .chars()
                    .filter(|ch| !ch.is_control())
                    .take(4096)
                    .collect();
                editor.insert_str(&text);
                self.refresh |= matches!(self.dialog, Some(Dialog::Destination(..)));
            }
            return true;
        }
        if let Some(book) = &mut self.book {
            book.edit_field(KeyCode::Null, Some(text));
            return true;
        }
        false
    }

    /// Search the editions again for the destination filter after paste, undo
    /// or redo, and keep the open book's Brain marks in step with Brain.
    pub(super) fn refresh_destination(&mut self, store: &mut PagedBrain) -> anyhow::Result<()> {
        if let Some(book) = &mut self.book {
            book.sync_marks(store);
        }
        if !self.refresh {
            return Ok(());
        }
        if let Some(Dialog::Destination(_, editor, editions)) = &mut self.dialog {
            *editions = store
                .find_editions(&editor.text(), 120)
                .map_err(anyhow::Error::msg)?;
            self.selected = 0;
        }
        self.refresh = false;
        Ok(())
    }

    pub(super) fn edit_history(&mut self, redo: bool) -> bool {
        if let Some(form) = &mut self.capture {
            let (editor, _) = form.active_editor();
            if redo {
                editor.redo();
            } else {
                editor.undo();
            }
            return true;
        }
        if self.dialog.is_some() {
            let destination = matches!(self.dialog, Some(Dialog::Destination(..)));
            if let Some(editor) = self.editor() {
                if redo {
                    editor.redo();
                } else {
                    editor.undo();
                }
                self.refresh |= destination;
            }
            return true;
        }
        if let Some(book) = &mut self.book {
            book.field_history(redo);
            return true;
        }
        false
    }

    pub(super) fn close_dialog(&mut self) {
        self.dialog = None;
    }

    fn show(&mut self, dialog: Dialog) {
        self.dialog = Some(dialog);
        self.selected = 0;
    }

    pub(super) fn draw(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        theme: &Theme,
        pictures: Option<&mut crate::display::FramePictures>,
        visible: bool,
    ) -> bool {
        if let (Some(form), Some(_)) = (&mut self.capture, &self.book) {
            form.draw(frame, area, theme);
            return true;
        }
        if self.dialog.is_none() {
            if let Some(book) = &mut self.book {
                book.draw(frame, area, theme, pictures, visible);
                return true;
            }
            return false;
        }
        if let Some(book) = &mut self.book {
            book.retire_pictures();
        }
        let Some(dialog) = &self.dialog else {
            return false;
        };
        let (title, options, footer): (&str, Vec<String>, &str) = match dialog {
            Dialog::Files(_, files) => (
                "Choose an EPUB",
                files
                    .iter()
                    .map(|file| {
                        let name = file
                            .filed_path
                            .as_deref()
                            .and_then(|path| path.rsplit('/').next());
                        name.map_or_else(
                            || display_label(&file.media.name),
                            |name| {
                                format!("{name} · Original: {}", display_label(&file.media.name))
                            },
                        )
                    })
                    .collect(),
                "↑↓ Choose · Enter Open · Esc Back",
            ),
            Dialog::Repair(_, media) => (
                "Find the EPUB again…",
                vec![
                    format!("{} · {}", media.name, media.error),
                    "Use the Commonplace backup link".into(),
                    "Locate the original EPUB…".into(),
                ],
                "↑↓ Choose · Enter Confirm · Esc Back",
            ),
            Dialog::Destination(_, _, editions) => (
                "Add an EPUB to…",
                std::iter::once("New work and edition".into())
                    .chain(
                        editions
                            .iter()
                            .map(|(_, edition)| format!("{} · {}", edition.title(), edition.label)),
                    )
                    .collect(),
                "Type to filter editions · ↑↓ Choose · Enter Continue · Esc Cancel",
            ),
            Dialog::Review(staged, EpubDestination::Existing(_), _) => (
                "Add an EPUB",
                vec![
                    format!("Original: {}", display_label(&staged.media().name)),
                    "Attach to the selected edition".into(),
                ],
                "Enter Attach · Esc Cancel",
            ),
            Dialog::Review(staged, EpubDestination::New(edition), edit) => {
                let [authors, year, publisher] = review_fields(&edition.bibliography);
                (
                    "Review the new EPUB edition",
                    vec![
                        format!("Title · {}", edition.title()),
                        format!("Authors · {authors}"),
                        format!("Year · {year}"),
                        format!("Publisher · {publisher}"),
                        format!("Edition · {}", edition.label),
                        format!("Original · {}", display_label(&staged.media().name)),
                    ],
                    if edit.is_some() {
                        "Enter Apply field · Esc Back"
                    } else {
                        "E Edit details · Enter Add EPUB · Esc Cancel"
                    },
                )
            }
            Dialog::Duplicate(_, _, _, title) => (
                "This EPUB is already in Commonplace",
                vec![
                    format!("Open {title}"),
                    "Attach a reference to the same file".into(),
                ],
                "↑↓ Choose · Enter Confirm · Esc Cancel",
            ),
            Dialog::Correct(_, _, proposed) => (
                "Save edition details and rename EPUBs?",
                proposed.proposed().map(str::to_owned).collect(),
                "Enter Save · Esc Cancel",
            ),
        };
        let [head, body, field, foot] = Layout::vertical([
            Constraint::Length(2),
            Constraint::Min(1),
            Constraint::Length(u16::from(self.editing())),
            Constraint::Length(2),
        ])
        .areas(area);
        frame.render_widget(
            Paragraph::new(title).style(Style::default().fg(theme.accent)),
            head,
        );
        let selectable = matches!(
            dialog,
            Dialog::Files(..)
                | Dialog::Destination(..)
                | Dialog::Duplicate(..)
                | Dialog::Repair(..)
        );
        let offset = matches!(dialog, Dialog::Repair(..)) as usize;
        let position = self.selected + offset;
        let room = usize::from(body.height).max(1);
        let start = position.saturating_add(1).saturating_sub(room);
        let lines: Vec<_> = options
            .into_iter()
            .enumerate()
            .skip(start)
            .take(room)
            .map(|(index, line)| {
                let style = if selectable && index == position {
                    Style::default().fg(theme.accent).bg(theme.sel)
                } else {
                    Style::default().fg(theme.text)
                };
                Line::styled(line, style)
            })
            .collect();
        frame.render_widget(Paragraph::new(lines), body);
        frame.render_widget(
            Paragraph::new(footer)
                .wrap(Wrap { trim: true })
                .style(Style::default().fg(theme.dim)),
            foot,
        );
        if let Some(editor) = self.editor() {
            draw_draft(frame, editor, field, Style::default().fg(theme.text), true);
        }
        true
    }
}

impl ReadDesk {
    pub(super) fn preview_epub_correction(
        &mut self,
        store: &mut PagedBrain,
        key: EditionKey,
        edition: &Edition,
    ) -> anyhow::Result<bool> {
        let paths = store
            .preview_epub_edition(key, edition)
            .map_err(anyhow::Error::msg)?;
        if paths.proposed().next().is_none() {
            return Ok(false);
        }
        self.epub.show(Dialog::Correct(key, edition.clone(), paths));
        Ok(true)
    }

    pub(super) fn select_epub_edition(
        &mut self,
        store: &mut PagedBrain,
        key: EditionKey,
    ) -> anyhow::Result<()> {
        let edition = store
            .edition(key)
            .map_err(anyhow::Error::msg)?
            .context("The selected edition is gone")?;
        self.open = Some((key.work, edition.title().into()));
        self.refresh(store)?;
        self.edition = self
            .editions
            .iter()
            .position(|(id, _)| *id == key)
            .unwrap_or(0);
        Ok(())
    }

    pub(super) fn open_attached_epub(
        &mut self,
        store: &mut PagedBrain,
        key: EditionKey,
        file: &EpubAttachment,
    ) -> String {
        if self.is_coming(store, &file.media.sha256) {
            return super::STILL_THERE.into();
        }
        match store.open_epub_file_with_notice(key, &file.media.sha256) {
            Ok((source, notice)) => {
                let data = grimoire_core::paths::data_dir();
                #[cfg(test)]
                let data = self.epub.test_data.clone().unwrap_or(data);
                match super::reader::Reader::open(
                    key,
                    source,
                    file.media.sha256.clone(),
                    file.media.name.clone(),
                    &data,
                ) {
                    Ok(book) => {
                        self.epub.book = Some(book);
                        notice.unwrap_or_default()
                    }
                    Err(error) => format!("Could not open EPUB · {error}"),
                }
            }
            Err(error) => {
                self.epub.show(Dialog::Repair(
                    key,
                    MediaToRepair {
                        hash: file.media.sha256.clone(),
                        name: display_label(&file.media.name),
                        error: error.to_string(),
                    },
                ));
                String::new()
            }
        }
    }

    pub(super) fn open_epub_from_attachments(
        &mut self,
        store: &mut PagedBrain,
        key: EditionKey,
        media: &grimoire_brain::library::Media,
    ) -> String {
        match store.epub_attachments(key) {
            Ok(files) => files.iter().find(|file| file.media == *media).map_or_else(
                || "This EPUB is no longer attached.".into(),
                |file| self.open_attached_epub(store, key, file),
            ),
            Err(error) => error.to_string(),
        }
    }
}

impl App {
    pub(crate) fn retire_paired_reader_pictures(&mut self) {
        if let Some(reader) = &mut self.commonplace.read.epub.book {
            reader.retire_pictures();
        }
        self.commonplace.read.pdf.retire_tiles();
    }

    pub(crate) fn paired_epub_hash(&self) -> Option<String> {
        self.commonplace
            .read
            .epub
            .book
            .as_ref()
            .map(|reader| reader.media_hash().to_owned())
    }

    pub(crate) fn active_layout_includes_read(&self) -> bool {
        self.pair.saved.as_ref().is_some_and(|layout| {
            layout.contains(DeskView::Read)
                && (self.pair.mode != Mode::Solo
                    || self.desk_view == DeskView::Read && !layout.is_multi())
        })
    }

    pub(crate) fn save_paired_epub_place(&mut self) -> Result<(), String> {
        self.commonplace.read.suspend_epub().map_or(Ok(()), Err)
    }

    pub(crate) fn paired_epub_blocks_setup_restore(&self) -> bool {
        self.commonplace.read.epub.active()
            || self.commonplace.read.epub.capture.is_some()
            || self
                .commonplace
                .read
                .epub
                .book
                .as_ref()
                .is_some_and(super::reader::Reader::has_panel)
            || matches!(&self.overlay, crate::app::Overlay::ProjectSources(dialog) if dialog.is_quote())
    }

    pub(crate) fn restore_paired_epub(&mut self, hash: Option<&str>) {
        let read = &mut self.commonplace.read;
        read.epub.book = None;
        read.epub.dialog = None;
        let (Some(store), Some(hash)) = (&mut self.commonplace.store, hash) else {
            return;
        };
        let restore = (|| -> anyhow::Result<String> {
            let edition = store
                .edition_with_epub(hash)
                .map_err(anyhow::Error::msg)?
                .context("The EPUB from the saved pair is missing. Choose a book in read.")?;
            let file = store
                .epub_attachments(edition)
                .map_err(anyhow::Error::msg)?
                .into_iter()
                .find(|file| file.media.sha256 == hash)
                .context("Choose a book in read.")?;
            read.select_epub_edition(store, edition)?;
            Ok(read.open_attached_epub(store, edition, &file))
        })();
        self.msg = restore.unwrap_or_else(|error| error.to_string());
    }

    pub(in crate::app) fn add_an_epub(&mut self) {
        self.overlay = crate::app::Overlay::None;
        if self.desk_view != DeskView::Read && self.pair.mode != Mode::Solo && self.pair_modal() {
            self.msg = "Finish the open edit before adding an EPUB.".into();
            return;
        }
        self.switch_desk_view(DeskView::Read);
        if self.desk_view != DeskView::Read {
            return;
        }
        if self.commonplace.store.is_none() {
            return;
        }
        if self.pdf_book_open() {
            self.msg = "Return to Library before adding an EPUB.".into();
            return;
        }
        if let Some(notice) = self.commonplace.read.suspend_epub() {
            self.msg = notice;
            return;
        }
        self.commonplace.read.epub.dialog = None;
        let read = &self.commonplace.read;
        let key = read.editions.get(read.edition).map(|(key, _)| *key);
        self.pick_epub(self.epub_target_for(Purpose::Add(key)));
    }

    pub(in crate::app) fn epub_read_help(&self) -> bool {
        self.commonplace.read.epub.book.is_some()
            || self.commonplace.read.epub.active()
            || matches!(self.commonplace.read.prompt, Some((Input::Attach(_), _)))
            || (self.commonplace.read.prompt.is_none() && self.commonplace.read.import.is_none())
    }

    pub(crate) fn epub_book_open(&self) -> bool {
        self.commonplace.read.epub.book.is_some()
    }

    pub(crate) fn epub_has_selection(&self) -> bool {
        self.commonplace
            .read
            .epub
            .book
            .as_ref()
            .is_some_and(super::reader::Reader::has_selection)
    }

    #[cfg(test)]
    pub(crate) fn epub_selection_text(&self) -> Option<(String, String)> {
        let (_, model, _, start, end) = self
            .commonplace
            .read
            .epub
            .book
            .as_ref()?
            .selection_context()?;
        if start.block_index != end.block_index {
            return None;
        }
        let block = grimoire_core::epub::reading::block_text(&model.blocks[start.block_index]);
        // The caret sits on the last selected character, as in a saved capture.
        use grimoire_core::unicode_segmentation::UnicodeSegmentation;
        let end_byte = block
            .get(end.byte_offset..)?
            .graphemes(true)
            .next()
            .map_or(end.byte_offset, |last| end.byte_offset + last.len());
        let selected = block.get(start.byte_offset..end_byte)?.to_string();
        Some((block, selected))
    }

    #[cfg(test)]
    pub(crate) fn epub_layout_measure(&self) -> Option<usize> {
        self.commonplace
            .read
            .epub
            .book
            .as_ref()
            .and_then(super::reader::Reader::layout_measure)
    }

    #[cfg(test)]
    pub(crate) fn epub_is_loading(&self) -> bool {
        self.commonplace
            .read
            .epub
            .book
            .as_ref()
            .is_some_and(super::reader::Reader::is_loading)
    }

    pub(in crate::app) fn epub_quote_context(
        &self,
    ) -> Option<(
        EditionKey,
        String,
        &grimoire_core::epub::Package,
        &grimoire_core::epub::ChapterStream,
        usize,
        grimoire_core::epub::LogicalPosition,
        grimoire_core::epub::LogicalPosition,
    )> {
        let book = self.commonplace.read.epub.book.as_ref()?;
        let (package, chapter, spine_index, start, end) = book.selection_context()?;
        Some((
            book.edition(),
            book.media_hash().to_owned(),
            package,
            chapter,
            spine_index,
            start,
            end,
        ))
    }

    pub(in crate::app) fn clear_epub_selection(&mut self) {
        if let Some(book) = &mut self.commonplace.read.epub.book {
            book.clear_selection();
        }
    }

    pub(in crate::app) fn defer_epub_quote(&mut self) -> bool {
        self.commonplace
            .read
            .epub
            .book
            .as_mut()
            .is_some_and(super::reader::Reader::defer_quote)
    }

    pub(in crate::app) fn poll_epub_quote(&mut self) {
        if self
            .commonplace
            .read
            .epub
            .book
            .as_mut()
            .is_some_and(super::reader::Reader::take_ready_quote)
        {
            self.open_quote_into_draft();
        }
    }

    fn epub_target_for(&self, purpose: Purpose) -> Target {
        Target {
            project: self.project.root.clone(),
            purpose,
        }
    }

    pub(in crate::app) fn review_drop_epub(
        &mut self,
        entry: crate::app::overlays::import::inbox::DropEntry,
        staged: StagedEpub,
    ) {
        self.review_staged_epub(self.epub_target_for(Purpose::Add(None)), staged);
        self.commonplace.read.epub.drop_entry = Some(entry);
    }
    pub(in crate::app) fn review_staged_epub(&mut self, target: Target, staged: StagedEpub) {
        if target.project != self.project.root {
            self.msg = "Project changed. EPUB import cancelled.".into();
            return;
        }
        let Some(store) = &mut self.commonplace.store else {
            return;
        };
        let read = &mut self.commonplace.read;
        read.epub.drop_entry = None;
        read.epub.project = target.project;
        self.msg = match target.purpose {
            Purpose::Add(Some(key)) => {
                read.epub
                    .show(Dialog::Review(staged, EpubDestination::Existing(key), None));
                String::new()
            }
            Purpose::Add(None) => match store.find_editions("", 120) {
                Ok(editions) => {
                    read.epub
                        .show(Dialog::Destination(staged, Editor::from_text(""), editions));
                    String::new()
                }
                Err(error) => error.to_string(),
            },
            Purpose::Repair(key, hash) => match store.restore_epub(key, &hash, Some(&staged)) {
                Ok(()) => "EPUB restored".into(),
                Err(error) => error.to_string(),
            },
        };
    }

    pub(super) fn on_read_epub_key(&mut self, key: KeyEvent) -> bool {
        if self.commonplace.read.epub.capture.is_some() {
            self.on_epub_capture_key(key);
            return true;
        }
        if self.commonplace.read.epub.active() {
            if !key.modifiers.difference(KeyModifiers::SHIFT).is_empty() {
                return false;
            }
            self.msg = self
                .epub_dialog_key(key.code)
                .unwrap_or_else(|error| error.to_string());
            return true;
        }
        if let Some(book) = &self.commonplace.read.epub.book
            && key.modifiers.difference(KeyModifiers::SHIFT).is_empty()
            && key.code == KeyCode::Char('q')
            && !book.has_panel()
            && book.can_request_quote()
        {
            self.open_quote_into_draft();
            return true;
        }
        if let Some(book) = &mut self.commonplace.read.epub.book {
            self.msg.clear();
            let close = book.key(key, &mut self.msg);
            if !close && let Some(retarget) = book.take_retarget() {
                self.save_epub_retarget(retarget);
                return true;
            }
            if !close && let Some(node) = book.take_open_note() {
                self.open_epub_note(node);
                return true;
            }
            if close {
                if let Some(notice) = book.suspend() {
                    self.msg = notice;
                } else {
                    self.commonplace.read.epub.book = None;
                    if self.active_layout_includes_read() {
                        self.pair.remember_book(None);
                    }
                }
            }
            return true;
        }
        if !key.modifiers.difference(KeyModifiers::SHIFT).is_empty() {
            return false;
        }
        let read = &mut self.commonplace.read;
        if key.code == KeyCode::Enter && matches!(read.prompt, Some((Input::Edit(_), _))) {
            read.epub.project = self.project.root.clone();
        }
        if key.code == KeyCode::Enter
            && let Some((Input::Attach(key), editor)) = &read.prompt
        {
            let path = PathBuf::from(editor.text().trim());
            if path.is_absolute() && (is_epub(&path) || is_download_ticket(&path)) {
                let key = *key;
                read.prompt = None;
                self.copy_epub_at_path(self.epub_target_for(Purpose::Add(Some(key))), path);
                return true;
            }
        }
        if read.has_input() || read.import.is_some() || self.commonplace.store.is_none() {
            return false;
        }
        if key.code == KeyCode::Char('a') {
            self.add_an_epub();
            return true;
        }
        let Some(edition) = read.editions.get(read.edition).map(|(id, _)| *id) else {
            return false;
        };
        if key.code != KeyCode::Enter {
            return false;
        }
        let Some(store) = &mut self.commonplace.store else {
            return false;
        };
        read.epub.project = self.project.root.clone();
        match store.epub_attachments(edition) {
            Ok(files) if files.is_empty() => {
                self.pick_epub(self.epub_target_for(Purpose::Add(Some(edition))))
            }
            Ok(files) if files.len() == 1 => {
                self.msg = read.open_attached_epub(store, edition, &files[0])
            }
            Ok(files) => read.epub.show(Dialog::Files(edition, files)),
            Err(error) => self.msg = error.to_string(),
        }
        true
    }

    fn epub_dialog_key(&mut self, key: KeyCode) -> anyhow::Result<String> {
        let read = &mut self.commonplace.read;
        let Some(dialog) = read.epub.dialog.take() else {
            return Ok(String::new());
        };
        if !read.epub.project.as_os_str().is_empty() && read.epub.project != self.project.root {
            return Ok("Project changed. EPUB action cancelled.".into());
        }
        let Some(store) = self.commonplace.store.as_mut() else {
            // What was chosen or typed here stays until it can be saved. Esc still goes back.
            read.epub.dialog = match (dialog, key) {
                (Dialog::Review(staged, destination, Some(_)), KeyCode::Esc) => {
                    Some(Dialog::Review(staged, destination, None))
                }
                (_, KeyCode::Esc) => None,
                (dialog, _) => Some(dialog),
            };
            anyhow::bail!("Commonplace is unavailable");
        };
        let selected = read.epub.selected;
        let mut msg = String::new();
        let next = match (dialog, key) {
            (Dialog::Review(staged, destination, Some(_)), KeyCode::Esc) => {
                Some(Dialog::Review(staged, destination, None))
            }
            (_, KeyCode::Esc) => None,
            (Dialog::Files(id, files), KeyCode::Enter) => {
                if let Some(file) = files.get(selected) {
                    msg = read.open_attached_epub(store, id, file);
                }
                read.epub.dialog.take()
            }
            (Dialog::Repair(id, repair), KeyCode::Enter) if selected == 1 => {
                self.pick_epub(self.epub_target_for(Purpose::Repair(id, repair.hash)));
                None
            }
            (Dialog::Repair(id, repair), KeyCode::Enter) => {
                match store.restore_epub(id, &repair.hash, None) {
                    Ok(()) => {
                        msg = "EPUB restored".into();
                        None
                    }
                    Err(error) => {
                        msg = error.to_string();
                        Some(Dialog::Repair(id, repair))
                    }
                }
            }
            (Dialog::Destination(staged, editor, editions), KeyCode::Enter) => {
                if selected > 0 && read.epub.refresh {
                    match store.find_editions(&editor.text(), 120) {
                        Ok(fresh) => {
                            read.epub.refresh = false;
                            read.epub.selected = 0;
                            msg = "Edition list updated. Choose an edition again.".into();
                            Some(Dialog::Destination(staged, editor, fresh))
                        }
                        Err(error) => {
                            msg = error.to_string();
                            Some(Dialog::Destination(staged, editor, editions))
                        }
                    }
                } else {
                    let destination = if selected == 0 {
                        EpubDestination::New(suggest_edition(&staged))
                    } else {
                        EpubDestination::Existing(
                            editions.get(selected - 1).context("Choose an edition")?.0,
                        )
                    };
                    read.epub.refresh = false;
                    read.epub.selected = 0;
                    Some(Dialog::Review(staged, destination, None))
                }
            }
            (Dialog::Review(staged, mut destination, Some(editor)), KeyCode::Enter) => {
                if let EpubDestination::New(edition) = &mut destination
                    && let Err(error) = update_metadata(edition, &editor.text())
                {
                    msg = error.to_string();
                    read.epub.dialog = Some(Dialog::Review(staged, destination, Some(editor)));
                    return Ok(msg);
                }
                Some(Dialog::Review(staged, destination, None))
            }
            (
                Dialog::Review(staged, destination @ EpubDestination::New(_), None),
                KeyCode::Char('e'),
            ) => Some(Dialog::Review(
                staged,
                destination,
                Some(Editor::from_text("")),
            )),
            (Dialog::Duplicate(staged, _, id, _), KeyCode::Enter) if selected == 0 => {
                read.epub.book = None;
                read.select_epub_edition(store, id)?;
                if let Some(entry) = read.epub.drop_entry.take() {
                    entry.record_saved(store, &staged.media().sha256);
                }
                msg = "Opened the edition that already has this EPUB".into();
                None
            }
            (dialog @ (Dialog::Review(_, _, None) | Dialog::Duplicate(..)), KeyCode::Enter) => {
                let (staged, destination, duplicate) = match dialog {
                    Dialog::Review(staged, destination, _) => (staged, destination, None),
                    Dialog::Duplicate(staged, destination, key, title) => {
                        (staged, destination, Some((key, title)))
                    }
                    _ => unreachable!(),
                };
                match store.import_epub(destination.clone(), &staged, selected == 1) {
                    Ok(EpubImport::Saved {
                        key,
                        media,
                        already_attached,
                    }) => {
                        if let Some(entry) = read.epub.drop_entry.take() {
                            entry.record_saved(store, &media.sha256);
                        }
                        read.epub.book = None;
                        read.select_epub_edition(store, key)?;
                        if already_attached {
                            let file = store
                                .epub_attachments(key)
                                .map_err(anyhow::Error::msg)?
                                .into_iter()
                                .find(|file| file.media.sha256 == media.sha256)
                                .context("This EPUB is no longer attached")?;
                            msg = read.open_attached_epub(store, key, &file);
                            read.epub.dialog.take()
                        } else {
                            msg = format!("EPUB saved · {}", display_label(&media.name));
                            None
                        }
                    }
                    Ok(EpubImport::Duplicate { key, title }) => {
                        read.epub.selected = 0;
                        Some(Dialog::Duplicate(staged, destination, key, title))
                    }
                    Err(error) => {
                        msg = error.to_string();
                        Some(match duplicate {
                            Some((key, title)) => {
                                Dialog::Duplicate(staged, destination, key, title)
                            }
                            None => Dialog::Review(staged, destination, None),
                        })
                    }
                }
            }
            (Dialog::Correct(id, edition, paths), KeyCode::Enter) => {
                match store.confirm_epub_edition(id, edition.clone(), paths.clone()) {
                    Ok(()) => {
                        read.refresh(store)?;
                        msg = "Edition details and EPUB filenames saved".into();
                        None
                    }
                    Err(error) => {
                        msg = error.to_string();
                        Some(Dialog::Correct(id, edition, paths))
                    }
                }
            }
            (dialog, key @ (KeyCode::Up | KeyCode::Down)) => {
                let len = match &dialog {
                    Dialog::Files(_, files) => files.len(),
                    Dialog::Destination(_, _, editions) => editions.len() + 1,
                    Dialog::Duplicate(..) | Dialog::Repair(..) => 2,
                    _ => 1,
                };
                read.epub.selected = if key == KeyCode::Up {
                    selected.saturating_sub(1)
                } else {
                    (selected + 1).min(len.saturating_sub(1))
                };
                Some(dialog)
            }
            (Dialog::Destination(staged, mut editor, old_editions), key) => {
                edit(&mut editor, key);
                read.epub.selected = 0;
                match store.find_editions(&editor.text(), 120) {
                    Ok(editions) => {
                        read.epub.refresh = false;
                        Some(Dialog::Destination(staged, editor, editions))
                    }
                    Err(error) => {
                        msg = error.to_string();
                        read.epub.refresh = true;
                        Some(Dialog::Destination(staged, editor, old_editions))
                    }
                }
            }
            (Dialog::Review(staged, destination, Some(mut editor)), key) => {
                edit(&mut editor, key);
                Some(Dialog::Review(staged, destination, Some(editor)))
            }
            (dialog, _) => Some(dialog),
        };
        self.commonplace.read.epub.dialog = next;
        Ok(msg)
    }
}

/// Authors, year and publisher for the review box. A book may lack any of them.
fn review_fields(record: &serde_json::Map<String, serde_json::Value>) -> [String; 3] {
    let field = |key: &str| record.get(key).unwrap_or(&serde_json::Value::Null);
    let authors = field("author")
        .as_array()
        .into_iter()
        .flatten()
        .map(|name| {
            if let Some(literal) = name["literal"].as_str() {
                literal.to_owned()
            } else {
                format!(
                    "{} {}",
                    name["given"].as_str().unwrap_or_default(),
                    name["family"].as_str().unwrap_or_default()
                )
                .trim()
                .to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    let year = field("issued")["date-parts"][0][0]
        .as_i64()
        .map_or_else(String::new, |year| year.to_string());
    let publisher = field("publisher").as_str().unwrap_or_default().to_owned();
    [authors, year, publisher]
}

pub(super) fn edit(editor: &mut Editor, key: KeyCode) {
    match key {
        KeyCode::Char(ch) if !ch.is_control() => editor.insert(ch),
        KeyCode::Backspace => editor.backspace(),
        KeyCode::Delete => editor.delete(),
        KeyCode::Left => editor.left(),
        KeyCode::Right => editor.right(),
        KeyCode::Home => editor.scene_start(),
        KeyCode::End => editor.scene_end(),
        _ => {}
    }
}

fn suggest_edition(staged: &StagedEpub) -> Edition {
    let metadata = &staged.package.metadata;
    let title = metadata
        .titles
        .iter()
        .find(|title| !title.trim().is_empty())
        .map(String::as_str)
        .or_else(|| {
            Path::new(&staged.media().name)
                .file_stem()
                .and_then(OsStr::to_str)
        })
        .unwrap_or("Untitled");
    let title = display_label(title);
    let title = if title.is_empty() { "Untitled" } else { &title };
    let mut record = bibliography_for_work(Builtin::Book, title, &[]);
    let authors: Vec<_> = metadata
        .creators
        .iter()
        .filter(|creator| {
            creator
                .role
                .as_deref()
                .is_none_or(|role| role == "aut" || role.ends_with("/aut"))
        })
        .map(|creator| {
            let mut author = json!({ "literal": creator.name });
            if let Some(sort) = &creator.file_as {
                author["x-wros-sort-name"] = json!(sort);
            }
            author
        })
        .collect();
    if !authors.is_empty() {
        record.insert("author".into(), json!(authors));
    }
    if let Some(year) = metadata
        .date
        .as_deref()
        .and_then(|date| date.get(..4))
        .and_then(|year| year.parse::<i32>().ok())
    {
        record.insert("issued".into(), json!({ "date-parts": [[year]] }));
    }
    if let Some(publisher) = &metadata.publisher {
        record.insert("publisher".into(), json!(publisher));
    }
    if let Some(isbn) = metadata
        .identifiers
        .iter()
        .find_map(|id| id.strip_prefix("urn:isbn:"))
    {
        record.insert("ISBN".into(), json!(isbn));
    }
    Edition::new(record, Utc::now().timestamp())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desk_round8_setup_restore_waits_for_epub_files_and_repair() {
        use crate::app::{Setup, layout::Layout, outline::DeskView};
        use crate::display::desk::Desk;
        use grimoire_core::project::Project;

        let id = EditionKey {
            work: NodeId::Builtin(grimoire_brain::model::Builtin::Book),
            edition: grimoire_brain::model::OpId {
                clock: 1,
                device: 1,
            },
        };
        for dialog in [
            Dialog::Files(id, Vec::new()),
            Dialog::Repair(
                id,
                MediaToRepair {
                    hash: "a".repeat(64),
                    name: "Tide".into(),
                    error: "File is missing".into(),
                },
            ),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let mut app = App::with(
                Project::load(dir.path()).unwrap(),
                Setup {
                    music: Default::default(),
                    theme: crate::theme::default_theme(),
                    settings: Default::default(),
                    background: false,
                },
            )
            .unwrap();
            app.commonplace
                .set_paths(dir.path().join("library"), dir.path().join("cache"));
            app.commonplace
                .set_epub_data_dir(dir.path().join("profile"));
            app.pair.set_record_dir(dir.path().join("profile"));
            app.pair
                .use_project(&app.project.root, "laptop:1280x800".into());
            app.pair.saved = Some(Layout::pair(DeskView::Read, DeskView::Write));
            app.commonplace.read.epub.show(dialog);
            let mut desk = Desk::default();
            assert!(
                !desk
                    .load_project(&mut app, "dock:1920x1080".into())
                    .unwrap()
            );
            assert!(app.commonplace.read.epub.active());
            assert_eq!(app.pair.setup_key, "laptop:1280x800");
            app.commonplace.read.epub.dialog = None;
            desk.tick_state(&mut app);
            assert_eq!(app.pair.setup_key, "dock:1920x1080");
        }
    }

    #[test]
    fn a_visible_epub_dialog_keeps_paste_and_history_out_of_a_hidden_prompt() {
        let mut read = ReadDesk::default();
        read.prompt(Input::New, "");
        read.prompt.as_mut().unwrap().1.insert_str("Tide");
        let id = EditionKey {
            work: NodeId::Builtin(grimoire_brain::model::Builtin::Book),
            edition: grimoire_brain::model::OpId {
                clock: 1,
                device: 1,
            },
        };
        read.epub.show(Dialog::Files(id, Vec::new()));
        read.edit_history(false);
        read.paste("wrong");
        assert_eq!(read.prompt.as_ref().unwrap().1.text(), "Tide");
    }

    #[test]
    fn the_review_box_copes_with_a_book_that_has_no_creator_date_or_publisher() {
        let bare = json!({ "id": "source", "type": "book", "title": "Tide" });
        assert_eq!(
            review_fields(bare.as_object().unwrap()),
            [String::new(), String::new(), String::new()]
        );
        let full = json!({
            "author": [{ "family": "Rao", "given": "Mira" }],
            "issued": { "date-parts": [[2019]] }, "publisher": "Press"
        });
        assert_eq!(
            review_fields(full.as_object().unwrap()),
            ["Mira Rao".to_owned(), "2019".to_owned(), "Press".to_owned()]
        );
    }

    fn build_test_epub_file(dir: &std::path::Path) -> std::path::PathBuf {
        use grimoire_core::export::{ExportOptions, Scope, export};
        use grimoire_core::project::Project;
        let draft = dir.join("epub-draft");
        let chapter = draft.join("manuscript/01-Part/01-Chapter");
        std::fs::create_dir_all(&chapter).unwrap();
        std::fs::write(draft.join("novel.toml"), "title = \"Test Tide\"").unwrap();
        std::fs::write(chapter.join("01-Scene.md"), "Hello tide world.\n").unwrap();
        let report = export(
            &Project::load(&draft).unwrap(),
            &ExportOptions {
                docx: false,
                pdf: false,
                epub: true,
                markdown: false,
                paperback: false,
                paperback_pdf: false,
                trim: None,
                parts: None,
                scope: Scope::Whole,
            },
        )
        .unwrap();
        report
            .files
            .into_iter()
            .find(|path| path.extension().is_some_and(|ext| ext == "epub"))
            .unwrap()
    }

    fn make_test_app(dir: &std::path::Path) -> App {
        use crate::app::Setup;
        use grimoire_core::project::Project;
        let mut app = App::with(
            Project::load(dir).unwrap(),
            Setup {
                music: Default::default(),
                theme: crate::theme::default_theme(),
                settings: Default::default(),
                background: false,
            },
        )
        .unwrap();
        app.commonplace
            .set_paths(dir.join("library"), dir.join("cache"));
        app.commonplace.set_epub_data_dir(dir.join("profile"));
        app.pair.set_record_dir(dir.join("profile"));
        let _ = app.commonplace.store_for_test();
        app
    }

    fn stage_test_epub(dir: &std::path::Path, store: &mut PagedBrain) -> StagedEpub {
        let epub_path = build_test_epub_file(dir);
        let cancel = std::sync::atomic::AtomicBool::new(false);
        grimoire_brain::library::epub::stage_local(
            store.library_root().unwrap(),
            dir,
            &epub_path,
            &cancel,
            |_, _| {},
        )
        .unwrap()
    }

    #[test]
    fn rc36_cr242_014_setup_restore_waits_for_epub_quote_confirmation() {
        use crate::app::{layout::Layout, outline::DeskView};
        use crate::display::desk::Desk;
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("manuscript/01-Part/01-Chapter")).unwrap();
        std::fs::write(
            dir.path().join("novel.toml"),
            "title = \"Test\"\nauthor = \"A\"\n",
        )
        .unwrap();
        std::fs::write(
            dir.path().join("manuscript/01-Part/01-Chapter/01-Scene.md"),
            "Draft text.\n",
        )
        .unwrap();
        let mut app = make_test_app(dir.path());
        app.pair
            .use_project(&app.project.root, "laptop:1280x800".into());
        app.pair.saved = Some(Layout::pair(DeskView::Read, DeskView::Write));

        let store = app.commonplace.store.as_mut().unwrap();
        let staged = stage_test_epub(dir.path(), store);
        let ed = suggest_edition(&staged);
        let key = match store
            .import_epub(EpubDestination::New(ed), &staged, false)
            .unwrap()
        {
            EpubImport::Saved { key, .. } => key,
            _ => panic!("expected Saved"),
        };
        let file = store
            .epub_attachments(key)
            .unwrap()
            .into_iter()
            .next()
            .unwrap();
        app.commonplace
            .read
            .select_epub_edition(store, key)
            .unwrap();
        app.commonplace.read.open_attached_epub(store, key, &file);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while std::time::Instant::now() < deadline {
            if let Some(book) = &mut app.commonplace.read.epub.book {
                book.tick();
                if book.can_request_quote() {
                    break;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        if let Some(book) = &mut app.commonplace.read.epub.book {
            let mut msg = String::new();
            book.key(
                KeyEvent::new(KeyCode::Char('v'), KeyModifiers::NONE),
                &mut msg,
            );
            book.key(KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT), &mut msg);
            book.key(KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT), &mut msg);
        }
        if app.open.is_none()
            && let Some(i) = app
                .project
                .nodes
                .iter()
                .position(|n| !n.read_only && n.path.extension().is_some_and(|e| e == "md"))
        {
            app.open = Some(i);
        }
        app.focus = crate::app::Focus::Editor;
        app.open_quote_into_draft();
        assert!(
            matches!(&app.overlay, crate::app::Overlay::ProjectSources(d) if d.is_quote()),
            "expected ProjectSources quote overlay, got msg={:?}",
            app.msg
        );

        let mut desk = Desk::default();
        assert!(
            !desk
                .load_project(&mut app, "dock:1920x1080".into())
                .unwrap(),
            "setup restore must wait while EPUB quote confirmation overlay is open"
        );
    }

    #[test]
    fn nrev_140_005_setup_restore_waits_for_epub_brain_note_draft() {
        use crate::app::{layout::Layout, outline::DeskView};
        use crate::display::desk::Desk;
        for save in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let mut app = make_test_app(dir.path());
            app.pair
                .use_project(&app.project.root, "laptop:1280x800".into());
            app.pair.saved = Some(Layout::pair(DeskView::Read, DeskView::Write));

            let store = app.commonplace.store.as_mut().unwrap();
            let staged = stage_test_epub(dir.path(), store);
            let ed = suggest_edition(&staged);
            let key = match store
                .import_epub(EpubDestination::New(ed), &staged, false)
                .unwrap()
            {
                EpubImport::Saved { key, .. } => key,
                _ => panic!("expected Saved"),
            };
            let file = store
                .epub_attachments(key)
                .unwrap()
                .into_iter()
                .next()
                .unwrap();
            app.commonplace
                .read
                .select_epub_edition(store, key)
                .unwrap();
            app.commonplace.read.open_attached_epub(store, key, &file);
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
            while std::time::Instant::now() < deadline {
                if let Some(book) = &mut app.commonplace.read.epub.book {
                    book.tick();
                    if book.can_request_quote() {
                        break;
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            if let Some(book) = &mut app.commonplace.read.epub.book {
                let mut msg = String::new();
                book.key(
                    KeyEvent::new(KeyCode::Char('v'), KeyModifiers::NONE),
                    &mut msg,
                );
                book.key(KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT), &mut msg);
                book.key(KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT), &mut msg);
            }
            app.open_epub_capture(false);
            assert!(
                app.commonplace.read.epub.capture.is_some(),
                "expected EPUB Brain note capture form, got msg={:?}",
                app.msg
            );
            for ch in "My note".chars() {
                app.on_epub_capture_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
            }
            assert!(!app.commonplace.read.epub.book.as_ref().unwrap().has_panel());

            let mut desk = Desk::default();
            assert!(
                !desk
                    .load_project(&mut app, "dock:1920x1080".into())
                    .unwrap(),
                "setup restore must wait while an EPUB Brain note draft is open (save={save})"
            );
            assert_eq!(app.pair.setup_key, "laptop:1280x800");
            assert!(app.commonplace.read.epub.book.is_some());
            app.on_epub_capture_key(KeyEvent::new(KeyCode::Char('!'), KeyModifiers::NONE));
            assert_eq!(
                app.commonplace
                    .read
                    .epub
                    .capture
                    .as_ref()
                    .unwrap()
                    .reference()
                    .0,
                "My note!"
            );

            let finish = if save {
                KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL)
            } else {
                KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)
            };
            app.on_epub_capture_key(finish);
            assert!(
                app.commonplace.read.epub.capture.is_none(),
                "expected capture form to close (save={save}, msg={:?})",
                app.msg
            );
            desk.tick_state(&mut app);
            assert_eq!(
                app.pair.setup_key, "dock:1920x1080",
                "pending setup must apply after capture form closes (save={save})"
            );
        }
    }

    #[test]
    fn rc36_cr249_003_duplicate_open_existing_records_drop_inbox_receipt() {
        use crate::app::overlays::import::inbox::{DropEntry, DropKind, DropSource, DropStatus};
        let dir = tempfile::tempdir().unwrap();
        let mut app = make_test_app(dir.path());
        let store = app.commonplace.store.as_mut().unwrap();
        let staged = stage_test_epub(dir.path(), store);
        let key = match store
            .import_epub(
                EpubDestination::New(suggest_edition(&staged)),
                &staged,
                false,
            )
            .unwrap()
        {
            EpubImport::Saved { key, .. } => key,
            _ => panic!("expected Saved"),
        };
        drop(staged);
        let staged2 = stage_test_epub(dir.path(), store);
        let epub_path = dir.path().join("test.epub");
        let entry = DropEntry {
            source: DropSource::Local,
            name: "test.epub".into(),
            path: epub_path,
            kind: DropKind::Epub,
            size: 100,
            status: DropStatus::Ready,
            local: None,
            drive: None,
        };
        let lib_root = store.library_root().unwrap().to_path_buf();
        app.commonplace.read.epub.drop_entry = Some(entry);
        app.commonplace.read.epub.show(Dialog::Duplicate(
            staged2,
            EpubDestination::Existing(key),
            key,
            "Test Tide".into(),
        ));
        app.commonplace.read.epub.selected = 0;
        let _ = app.epub_dialog_key(KeyCode::Enter).unwrap();
        assert!(
            app.commonplace.read.epub.drop_entry.is_none(),
            "drop_entry should be consumed"
        );
        let receipt_file = lib_root.join(".wros-inbox-receipts-v1.json");
        assert!(
            receipt_file.exists(),
            "opening existing edition from Duplicate dialog should record drop inbox receipt"
        );
    }

    #[test]
    fn an_import_waits_while_the_library_is_closed() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = make_test_app(dir.path());
        let staged = stage_test_epub(dir.path(), app.commonplace.store.as_mut().unwrap());
        let target = EpubDestination::New(suggest_edition(&staged));
        let editor = Editor::from_text("title: Test Tide, corrected");
        let read = &mut app.commonplace.read;
        read.epub.show(Dialog::Review(staged, target, Some(editor)));
        app.commonplace.store = None;
        for key in [KeyCode::Char('a'), KeyCode::Enter] {
            assert!(app.epub_dialog_key(key).is_err());
            let Some(Dialog::Review(_, _, Some(editor))) = &app.commonplace.read.epub.dialog else {
                panic!("the import is gone");
            };
            assert_eq!(editor.text(), "title: Test Tide, corrected");
        }
        // Esc goes back one step at a time, as ever.
        let _ = app.epub_dialog_key(KeyCode::Esc);
        assert!(matches!(
            app.commonplace.read.epub.dialog,
            Some(Dialog::Review(_, _, None))
        ));
        let _ = app.epub_dialog_key(KeyCode::Esc);
        assert!(app.commonplace.read.epub.dialog.is_none());
    }

    #[test]
    fn rc36_cr214_029_destination_search_error_keeps_staged_epub_dialog() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = make_test_app(dir.path());
        let store = app.commonplace.store.as_mut().unwrap();
        let staged = stage_test_epub(dir.path(), store);
        let ed = suggest_edition(&staged);
        let lib_root = store.library_root().unwrap().to_path_buf();
        app.commonplace.read.epub.show(Dialog::Destination(
            staged,
            Editor::from_text(""),
            Vec::new(),
        ));
        let _ = std::fs::remove_dir_all(&lib_root);
        let _ = app.commonplace.store.as_mut().unwrap().create_work(
            grimoire_brain::model::Place {
                parent: None,
                after: None,
            },
            ed,
        );
        assert!(
            app.commonplace
                .store
                .as_mut()
                .unwrap()
                .find_editions("a", 120)
                .is_err(),
            "store must fail find_editions to exercise the error path"
        );
        let msg = app
            .epub_dialog_key(KeyCode::Char('a'))
            .expect("find_editions error should stay handled in the dialog");
        assert!(
            !msg.is_empty(),
            "failed filter search must return an error message"
        );
        assert!(
            app.commonplace.read.epub.refresh,
            "failed filter search must mark destination list dirty for refresh"
        );
        assert!(
            matches!(
                app.commonplace.read.epub.dialog,
                Some(Dialog::Destination(..))
            ),
            "staged EPUB destination dialog must stay open when find_editions fails"
        );
    }

    #[test]
    fn rc36_cr214_028_failed_destination_refresh_blocks_stale_edition_accept() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = make_test_app(dir.path());
        let store = app.commonplace.store.as_mut().unwrap();
        let staged = stage_test_epub(dir.path(), store);
        let ed = suggest_edition(&staged);
        let key = match store
            .import_epub(EpubDestination::New(ed.clone()), &staged, false)
            .unwrap()
        {
            EpubImport::Saved { key, .. } => key,
            _ => panic!("expected Saved"),
        };
        drop(staged);
        let staged2 = stage_test_epub(dir.path(), store);
        let lib_root = store.library_root().unwrap().to_path_buf();
        app.commonplace.read.epub.show(Dialog::Destination(
            staged2,
            Editor::from_text(""),
            vec![(key, ed.clone())],
        ));
        app.commonplace.read.epub.paste("nonexistent");
        let _ = std::fs::remove_dir_all(&lib_root);
        let _ = app.commonplace.store.as_mut().unwrap().create_work(
            grimoire_brain::model::Place {
                parent: None,
                after: None,
            },
            ed.clone(),
        );
        assert!(
            app.commonplace
                .read
                .epub
                .refresh_destination(app.commonplace.store.as_mut().unwrap())
                .is_err()
        );
        app.commonplace.read.epub.selected = 1;
        let _ = app.epub_dialog_key(KeyCode::Enter);
        assert!(
            matches!(
                app.commonplace.read.epub.dialog,
                Some(Dialog::Destination(..))
            ),
            "stale destination row must not be accepted after failed refresh"
        );
    }

    #[test]
    fn rc36_cr214_041_add_an_epub_preserves_open_book_until_import_commits() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = make_test_app(dir.path());
        let store = app.commonplace.store.as_mut().unwrap();
        let staged = stage_test_epub(dir.path(), store);
        let key = match store
            .import_epub(
                EpubDestination::New(suggest_edition(&staged)),
                &staged,
                false,
            )
            .unwrap()
        {
            EpubImport::Saved { key, .. } => key,
            _ => panic!("expected Saved"),
        };
        let file = store
            .epub_attachments(key)
            .unwrap()
            .into_iter()
            .next()
            .unwrap();
        app.commonplace
            .read
            .select_epub_edition(store, key)
            .unwrap();
        app.commonplace.read.open_attached_epub(store, key, &file);
        assert!(app.commonplace.read.epub.book.is_some());

        app.add_an_epub();
        assert!(
            app.commonplace.read.epub.book.is_some(),
            "add_an_epub must keep the currently open book intact while picking/staging another EPUB"
        );
    }

    #[test]
    fn cr259_6385627282_wheel_scroll_blocked_behind_epub_dialog_and_resumes_after_close() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = make_test_app(dir.path());
        let store = app.commonplace.store.as_mut().unwrap();
        let staged = stage_test_epub(dir.path(), store);
        let ed = suggest_edition(&staged);
        let key = match store
            .import_epub(EpubDestination::New(ed.clone()), &staged, false)
            .unwrap()
        {
            EpubImport::Saved { key, .. } => key,
            _ => panic!("expected Saved"),
        };
        drop(staged);
        let file = store
            .epub_attachments(key)
            .unwrap()
            .into_iter()
            .next()
            .unwrap();
        app.commonplace
            .read
            .select_epub_edition(store, key)
            .unwrap();
        app.commonplace.read.open_attached_epub(store, key, &file);
        let settle_book = |app: &mut App| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
            while std::time::Instant::now() < deadline {
                let book = app.commonplace.read.epub.book.as_mut().unwrap();
                let _ = book.tick();
                if book.settled_for_test() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        };
        settle_book(&mut app);
        // Step past any 1-line front-matter section until we are on a scrollable section.
        let mut msg = String::new();
        for _ in 0..4 {
            if app
                .commonplace
                .read
                .epub
                .book
                .as_ref()
                .unwrap()
                .lines_len_for_test()
                > 1
            {
                break;
            }
            app.commonplace
                .read
                .epub
                .book
                .as_mut()
                .unwrap()
                .key(KeyEvent::from(KeyCode::Char(']')), &mut msg);
            settle_book(&mut app);
        }
        assert!(
            app.commonplace
                .read
                .epub
                .book
                .as_ref()
                .unwrap()
                .lines_len_for_test()
                > 1,
            "expected a scrollable EPUB section"
        );
        let staged2 = stage_test_epub(dir.path(), app.commonplace.store.as_mut().unwrap());
        app.commonplace
            .read
            .epub
            .show(Dialog::Review(staged2, EpubDestination::New(ed), None));
        let top_before = app
            .commonplace
            .read
            .epub
            .book
            .as_ref()
            .unwrap()
            .top_for_test();
        app.commonplace.read.scroll(true);
        assert_eq!(
            app.commonplace
                .read
                .epub
                .book
                .as_ref()
                .unwrap()
                .top_for_test(),
            top_before,
            "wheel input must not scroll the hidden book while an EPUB dialog is open"
        );
        app.commonplace.read.epub.close_dialog();
        app.commonplace.read.scroll(true);
        assert!(
            app.commonplace
                .read
                .epub
                .book
                .as_ref()
                .unwrap()
                .top_for_test()
                > top_before,
            "wheel input must scroll the book normally once the EPUB dialog closes"
        );
    }
}
