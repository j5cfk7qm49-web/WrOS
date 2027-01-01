//! The EPUB reading view. Its worker owns the open archive and never touches the UI.

use std::collections::VecDeque;
use std::fs::File;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use grimoire_core::epub::reading::{self, Hit, Place};
use grimoire_core::epub::{
    ChapterLayout, ChapterStream, LinkTarget, LogicalPosition, display_label, reading_measure,
};
use ratatui::style::Modifier;

use super::epub::edit;
use super::*;
use state::{BOOKMARKS, LABEL_GRAPHEMES, Record};
use worker::{Event, Info, Worker};

pub(super) mod capture;
mod marks;
mod pictures;
mod state;
mod worker;

const HISTORY: usize = 16;
const MAX_PENDING_GESTURES: usize = 64;
const SAVE_DELAY: Duration = Duration::from_millis(450);
const SAVE_RETRY: Duration = Duration::from_secs(10);

pub(super) struct Reader {
    edition: EditionKey,
    worker: Worker,
    info: Option<Info>,
    chapter: Option<Chapter>,
    index: usize,
    loading: Option<Pending>,
    selection_move: Option<(KeyEvent, Option<usize>)>,
    gestures: VecDeque<Gesture>,
    quote_requested: bool,
    pin_end: bool,
    error: Option<String>,
    top: usize,
    width: usize,
    rows: usize,
    panel: Option<Panel>,
    history: Vec<(Target, Option<Place>)>,
    link: Option<usize>,
    caret: Option<LogicalPosition>,
    selection: Option<LogicalPosition>,
    search: SearchState,
    record: Record,
    path: PathBuf,
    dirty: Option<Instant>,
    save_notice: Option<String>,
    /// Where Shift-B was pressed, kept while the name box is open.
    draft: Option<Place>,
    open_reference: Option<String>,
    pictures: pictures::Pictures,
    /// A Brain capture being opened, kept until its passage is shown or the
    /// writer leaves the recovery flow. The saved record is never changed here.
    source: Option<capture::SourceRecovery>,
    /// A `begin_source` arrived while a chapter load was already in flight.
    pending_source: bool,
    /// Choosing a new target for `source`: Enter asks the app to save it.
    retarget: bool,
    confirm_retarget: bool,
    /// Brain notes saved on this file and edition, and the store version
    /// they were read at.
    marks: Vec<capture::SavedMark>,
    marks_version: Option<String>,
    /// Where each mark falls in the chapter text it was found in.
    placed: Option<(Arc<ChapterStream>, Vec<capture::MarkPlace>)>,
    /// A Brain note the writer asked to see in Outline.
    open_note: Option<grimoire_brain::model::NodeId>,
}

struct Chapter {
    model: Arc<ChapterStream>,
    layout: ChapterLayout,
    heading: Option<String>,
    note: bool,
    total_rows: usize,
}

#[derive(Clone)]
struct Target {
    index: usize,
    fragment: Option<String>,
}

struct ContentsRow {
    label: String,
    target: Option<Target>,
}

enum Landing {
    Start,
    Last(Place),
    Bookmark(Place),
    Back(Option<Place>),
    Hit(Hit),
    Link,
    Source(Box<grimoire_brain::epub_reference::EpubLocator>),
}

enum Navigation {
    Chapter(Target, Landing),
    Row(usize),
    End,
    Reflow(Option<LogicalPosition>),
}

enum Pending {
    Chapter(Target),
    Window(Arc<ChapterStream>),
}

enum Gesture {
    Scroll { down: bool, step: usize },
    Select(KeyEvent),
}

impl Chapter {
    // Picture placeholders are added to display rows on the UI. The worker
    // uses the underlying text-row coordinate system, independent of probes.
    fn base_row(&self, local: usize) -> usize {
        let extra: usize = self
            .layout
            .figures
            .iter()
            .map(|figure| local.saturating_sub(figure.start_line).min(figure.height))
            .sum();
        self.layout.row_range.start.saturating_add(local - extra)
    }

    fn has_more(&self) -> bool {
        self.layout.row_range.end < self.total_rows
    }
}

enum Panel {
    Contents(usize),
    Search(Editor, usize),
    Bookmarks(usize),
    Label(Editor, Option<usize>),
    Remove(usize),
    /// The saved passage could not be shown. Offer Contents or a new target.
    Recover,
    /// The Brain notes saved on this book, in reading order.
    Marks(usize),
}

#[derive(Default)]
struct SearchState {
    query: String,
    hits: Vec<(usize, Hit)>,
    current: Option<usize>,
    running: Option<Arc<AtomicBool>>,
    partial: bool,
    more: bool,
}

impl Reader {
    pub(super) fn open(
        edition: EditionKey,
        file: File,
        hash: String,
        title: String,
        data: &Path,
    ) -> anyhow::Result<Self> {
        let path = state::path(data, &hash).context("Invalid stored EPUB identity")?;
        let record = Record::load(&path, hash);
        Ok(Self {
            edition,
            worker: Worker::spawn(file, title)?,
            info: None,
            chapter: None,
            index: 0,
            loading: None,
            selection_move: None,
            gestures: VecDeque::new(),
            quote_requested: false,
            pin_end: false,
            error: None,
            top: 0,
            width: 76,
            rows: 1,
            panel: None,
            history: Vec::new(),
            link: None,
            caret: None,
            selection: None,
            search: SearchState::default(),
            record,
            path,
            dirty: None,
            save_notice: None,
            draft: None,
            open_reference: None,
            pictures: pictures::Pictures::default(),
            source: None,
            pending_source: false,
            retarget: false,
            confirm_retarget: false,
            marks: Vec::new(),
            marks_version: None,
            placed: None,
            open_note: None,
        })
    }

    pub(super) fn title(&self) -> &str {
        self.info
            .as_ref()
            .map_or("Opening EPUB…", |book| &book.title)
    }

    pub(crate) fn edition(&self) -> EditionKey {
        self.edition
    }

    pub(crate) fn has_selection(&self) -> bool {
        self.selection.is_some() && self.caret.is_some()
    }

    #[cfg(test)]
    pub(crate) fn layout_measure(&self) -> Option<usize> {
        self.chapter.as_ref().map(|ch| ch.layout.measure)
    }

    #[cfg(test)]
    pub(crate) fn is_loading(&self) -> bool {
        self.loading.is_some()
    }

    pub(crate) fn has_panel(&self) -> bool {
        self.panel.is_some()
    }

    pub(crate) fn clear_selection(&mut self) {
        self.caret = None;
        self.selection = None;
        self.selection_move = None;
        self.gestures
            .retain(|gesture| !matches!(gesture, Gesture::Select(_)));
        self.quote_requested = false;
    }

    fn selection_pending(&self) -> bool {
        self.selection_move.is_some()
            || self
                .gestures
                .iter()
                .any(|gesture| matches!(gesture, Gesture::Select(_)))
    }

    pub(super) fn defer_quote(&mut self) -> bool {
        if self.selection_pending() {
            self.quote_requested = true;
            true
        } else {
            false
        }
    }

    pub(super) fn can_request_quote(&self) -> bool {
        self.has_selection() || self.selection_pending()
    }

    pub(super) fn take_ready_quote(&mut self) -> bool {
        self.panel.is_none()
            && !self.selection_pending()
            && std::mem::take(&mut self.quote_requested)
    }

    pub(crate) fn selection_context(
        &self,
    ) -> Option<(
        &grimoire_core::epub::Package,
        &ChapterStream,
        usize,
        LogicalPosition,
        LogicalPosition,
    )> {
        let info = self.info.as_ref()?;
        // A window change drops the old layout before building its replacement.
        // The selection and its source still refer to the same chapter text.
        let model = match (&self.chapter, &self.loading) {
            (Some(chapter), _) => &chapter.model,
            (_, Some(Pending::Window(model))) => model,
            _ => return None,
        };
        let a = self.selection.as_ref()?;
        let b = self.caret.as_ref()?;
        let (start, end) = if position_order(model, a) <= position_order(model, b) {
            (a.clone(), b.clone())
        } else {
            (b.clone(), a.clone())
        };
        Some((&info.package, model, self.index, start, end))
    }

    pub(super) fn picture_pending(&self) -> bool {
        self.pictures.busy()
    }

    pub(crate) fn media_hash(&self) -> &str {
        &self.record.hash
    }

    pub(super) fn retire_pictures(&mut self) {
        self.pictures.cancel();
    }

    fn contents(&self) -> Vec<ContentsRow> {
        let Some(info) = &self.info else {
            return Vec::new();
        };
        if !info.contents.is_empty() {
            return info
                .contents
                .iter()
                .map(|row| ContentsRow {
                    label: row.label.clone(),
                    target: row.target.clone(),
                })
                .collect();
        }
        info.linear
            .iter()
            .enumerate()
            .filter(|(_, linear)| **linear)
            .map(|(index, _)| ContentsRow {
                label: self.section(index),
                target: Some(Target {
                    index,
                    fragment: None,
                }),
            })
            .collect()
    }

    fn section(&self, index: usize) -> String {
        if let Some(row) = self.info.as_ref().and_then(|book| {
            book.contents
                .iter()
                .find(|row| row.target.as_ref().is_some_and(|t| t.index == index))
        }) {
            return row.label.trim_start().to_owned();
        }
        if index == self.index
            && let Some(heading) = self.chapter.as_ref().and_then(|c| c.heading.clone())
        {
            return heading;
        }
        format!("Section {}", index + 1)
    }

    fn find_href(&self, href: &str) -> Option<usize> {
        self.info
            .as_ref()?
            .paths
            .iter()
            .position(|path| path == href)
    }

    fn load(&mut self, target: Target, landing: Landing) -> bool {
        if self.request(
            Navigation::Chapter(target.clone(), landing),
            Pending::Chapter(target),
        ) {
            self.clear_selection();
            self.gestures.clear();
            true
        } else {
            false
        }
    }

    fn move_window(&mut self, navigation: Navigation) -> bool {
        let Some(chapter) = &self.chapter else {
            return false;
        };
        self.request(navigation, Pending::Window(Arc::clone(&chapter.model)))
    }

    fn request(&mut self, navigation: Navigation, pending: Pending) -> bool {
        if self.loading.is_some() {
            return false;
        }
        self.pictures.cancel();
        let pin_end = matches!(navigation, Navigation::End);
        let Some(start) = self.worker.load(navigation, self.width, self.rows) else {
            return false;
        };
        self.save_place();
        self.capture_place();
        if matches!(pending, Pending::Chapter(_))
            && let Some(notice) = self.flush_if_dirty()
        {
            self.save_notice = Some(notice);
        }
        self.loading = Some(pending);
        self.pin_end = pin_end;
        self.chapter = None;
        self.link = None;
        self.top = 0;
        self.error = None;
        let _ = start.send(());
        true
    }

    fn initial_chapter(&mut self) {
        if self.open_source() {
            return;
        }
        if let Some(last) = self.record.last.clone()
            && let Some(index) = self.find_href(&last.href)
        {
            self.load(
                Target {
                    index,
                    fragment: None,
                },
                Landing::Last(last),
            );
            return;
        }
        let index = self
            .info
            .as_ref()
            .and_then(|info| info.linear.iter().position(|on| *on))
            .unwrap_or(0);
        self.load(
            Target {
                index,
                fragment: None,
            },
            Landing::Start,
        );
    }

    pub(super) fn tick(&mut self) -> Option<String> {
        let mut notice = None;
        while let Ok(event) = self.worker.results.try_recv() {
            match event {
                Event::Opened(Ok(info)) => {
                    self.info = Some(*info);
                    self.initial_chapter();
                }
                Event::Opened(Err(error)) => self.error = Some(error.to_string()),
                Event::Chapter(result) => {
                    if let Some(pending) = self.loading.take() {
                        if let Pending::Chapter(target) = pending {
                            self.index = target.index;
                            self.open_reference = target.fragment;
                        }
                        match result {
                            Ok(rendered) => {
                                self.chapter = Some(rendered.chapter);
                                self.pictures.new_chapter();
                                self.top = rendered.top;
                                self.fit_window();
                                self.save_place();
                                notice = rendered.notice.or(notice);
                                if let Some(found) = rendered.source
                                    && self.source.is_some()
                                    && !self.pending_source
                                {
                                    notice = self.show_source(found).or(notice);
                                }
                            }
                            Err(error) => {
                                self.clear_selection();
                                self.gestures.clear();
                                self.error = Some(error.to_string());
                            }
                        }
                        if self.loading.is_none()
                            && std::mem::take(&mut self.pending_source)
                            && self.source.is_some()
                            && !self.open_source()
                        {
                            self.panel = Some(Panel::Recover);
                        }
                    }
                }
                Event::Hits(token, hits, index) => {
                    if self
                        .search
                        .running
                        .as_ref()
                        .is_some_and(|current| Arc::ptr_eq(current, &token))
                    {
                        self.search
                            .hits
                            .extend(hits.into_iter().map(|hit| (index, hit)));
                    }
                }
                Event::Searched(token, partial, more) => {
                    if self
                        .search
                        .running
                        .as_ref()
                        .is_some_and(|current| Arc::ptr_eq(current, &token))
                    {
                        self.search.running = None;
                        self.search.partial = partial;
                        self.search.more = more;
                    }
                }
                Event::PictureSize(job, size) => self.pictures.probe(&job, size),
                Event::Picture(job, result) => self.pictures.complete(job, result),
            }
        }
        self.replay_gestures();
        if self.dirty.is_some_and(|when| when.elapsed() >= SAVE_DELAY) {
            notice = combine_notices(notice, self.flush_if_dirty());
        }
        combine_notices(notice, self.save_notice.take())
    }

    fn place(&self) -> Option<Place> {
        let chapter = self.chapter.as_ref()?;
        Place::capture(
            &chapter.model,
            &chapter.layout.first_visible_position(self.top)?,
        )
    }

    fn save_place(&mut self) {
        if self.chapter.as_ref().is_some_and(|chapter| !chapter.note) {
            let now = Instant::now();
            self.dirty = Some(self.dirty.map_or(now, |pending| pending.max(now)));
        }
    }

    fn capture_place(&mut self) {
        if self.chapter.as_ref().is_some_and(|chapter| !chapter.note)
            && let Some(place) = self.place()
        {
            self.record.last = Some(place);
        }
    }

    fn flush_if_dirty(&mut self) -> Option<String> {
        self.dirty?;
        self.capture_place();
        match self.record.save(&self.path) {
            Ok(()) => {
                self.dirty = None;
                None
            }
            Err(error) => {
                // Keep the change pending, and wait much longer than the usual
                // delay before the next try, so a dead disk is not hammered.
                self.dirty = Some(Instant::now() + SAVE_RETRY - SAVE_DELAY);
                Some(format!("Could not save reading places · {error}"))
            }
        }
    }

    pub(super) fn suspend(&mut self) -> Option<String> {
        self.quote_requested = false;
        self.pictures.cancel();
        self.cancel_search();
        self.save_place();
        self.flush_if_dirty()
    }

    fn cancel_search(&mut self) {
        if let Some(cancel) = self.search.running.take() {
            cancel.store(true, Ordering::Relaxed);
            self.search.partial = true;
        }
    }

    fn step_chapter(&mut self, forward: bool) {
        let Some(info) = &self.info else { return };
        let index = if forward {
            (self.index + 1..info.linear.len()).find(|&i| info.linear[i])
        } else {
            (0..self.index).rev().find(|&i| info.linear[i])
        };
        if let Some(index) = index
            && self.load(
                Target {
                    index,
                    fragment: None,
                },
                Landing::Start,
            )
        {
            // A step the reader could not start keeps the way back from a note.
            self.history.clear();
        }
    }

    fn jump(&mut self, target: Target) -> bool {
        let place = self.place();
        let origin = Target {
            index: self.index,
            fragment: self.open_reference.clone(),
        };
        if !self.load(target, Landing::Link) {
            return false;
        }
        if self.history.len() == HISTORY {
            self.history.remove(0);
        }
        self.history.push((origin, place));
        true
    }

    fn back(&mut self) -> bool {
        let Some((target, place)) = self.history.last().cloned() else {
            return false;
        };
        if self.load(target, Landing::Back(place)) {
            self.history.pop();
        }
        true
    }

    fn visible_links(&self) -> Vec<Arc<LinkTarget>> {
        let Some(chapter) = &self.chapter else {
            return Vec::new();
        };
        let mut links = Vec::new();
        for span in chapter
            .layout
            .lines
            .iter()
            .skip(self.top)
            .take(self.rows)
            .flat_map(|line| &line.spans)
        {
            if let Some(link) = &span.link
                && !links.contains(link)
            {
                links.push(link.clone());
            }
        }
        links
    }

    fn focus_link(&mut self, forward: bool) {
        let count = self.visible_links().len();
        if count > 0 {
            self.link = Some(match self.link {
                Some(index) if forward => (index + 1) % count,
                Some(index) => (index + count - 1) % count,
                None if forward => 0,
                None => count - 1,
            });
        }
    }

    #[cfg(test)]
    pub(super) fn top_for_test(&self) -> usize {
        self.top
    }

    #[cfg(test)]
    pub(super) fn settled_for_test(&self) -> bool {
        self.chapter.is_some() && self.loading.is_none()
    }

    #[cfg(test)]
    pub(super) fn lines_len_for_test(&self) -> usize {
        self.chapter
            .as_ref()
            .map_or(0, |chapter| chapter.layout.lines.len())
    }

    pub(super) fn scroll(&mut self, down: bool, page: bool) {
        // The wheel must not move the chapter behind an open panel or name box.
        if self.panel.is_some() {
            return;
        }
        let step = if page {
            self.rows.saturating_sub(1).max(1)
        } else {
            1
        };
        self.gesture(Gesture::Scroll { down, step });
    }

    fn gesture(&mut self, gesture: Gesture) {
        if self.quote_requested {
            return;
        }
        if self.loading.is_some() || self.selection_move.is_some() || !self.gestures.is_empty() {
            if !matches!(self.loading, Some(Pending::Chapter(_)))
                && self.gestures.len() < MAX_PENDING_GESTURES
            {
                self.gestures.push_back(gesture);
            }
        } else {
            self.apply_gesture(gesture);
        }
    }

    fn apply_gesture(&mut self, gesture: Gesture) {
        self.pin_end = false;
        match gesture {
            Gesture::Scroll { down, step } => self.scroll_rows(down, step),
            Gesture::Select(key) => self.move_selection(key),
        }
    }

    fn replay_gestures(&mut self) {
        while self.loading.is_none() && self.panel.is_none() {
            if let Some((key, col)) = self.selection_move.take() {
                let col = col.or_else(|| self.caret_column()).unwrap_or(0);
                self.continue_selection(key, col);
            } else if let Some(gesture) = self.gestures.pop_front() {
                self.apply_gesture(gesture);
            } else {
                break;
            }
        }
    }

    fn scroll_rows(&mut self, down: bool, step: usize) {
        let Some(chapter) = &self.chapter else { return };
        if !down && step > self.top && chapter.layout.row_range.start > 0 {
            self.move_window(Navigation::Row(
                chapter
                    .layout
                    .row_range
                    .start
                    .saturating_sub(step - self.top),
            ));
            return;
        }
        let top = if down {
            let next = self.top.saturating_add(step);
            if chapter.has_more() && next.saturating_add(self.rows) > chapter.layout.lines.len() {
                self.move_window(Navigation::Row(chapter.base_row(next)));
                return;
            }
            next.min(chapter.layout.lines.len().saturating_sub(1))
        } else {
            self.top.saturating_sub(step)
        };
        self.top = top;
        self.link = None;
        self.save_place();
    }

    pub(super) fn editing(&self) -> bool {
        matches!(self.panel, Some(Panel::Search(..) | Panel::Label(..)))
    }

    fn field(&mut self) -> Option<(&mut Editor, usize)> {
        match &mut self.panel {
            Some(Panel::Search(editor, _)) => Some((editor, reading::MAX_QUERY_GRAPHEMES)),
            Some(Panel::Label(editor, _)) => Some((editor, LABEL_GRAPHEMES)),
            _ => None,
        }
    }

    /// Undo or redo in the open search or bookmark field.
    pub(super) fn field_history(&mut self, redo: bool) -> bool {
        let Some((field, cap)) = self.field() else {
            return false;
        };
        let mut next = field.clone();
        let changed = if redo { next.redo() } else { next.undo() };
        if changed && reading::valid_label(&next.text(), cap) {
            *field = next;
        }
        true
    }

    pub(super) fn edit_field(&mut self, key: KeyCode, paste: Option<&str>) -> bool {
        let Some((field, cap)) = self.field() else {
            return false;
        };
        // Edit a copy so the field keeps its undo history when the edit is refused.
        let mut next = field.clone();
        if let Some(text) = paste {
            if text.len() > 1024 {
                return true;
            }
            next.insert_str(&display_label(text));
        } else {
            edit(&mut next, key);
        }
        if reading::valid_label(&next.text(), cap) {
            *field = next;
        }
        true
    }

    fn search_jump(&mut self, position: usize) {
        if let Some((index, hit)) = self.search.hits.get(position).cloned()
            && self.load(
                Target {
                    index,
                    fragment: None,
                },
                Landing::Hit(hit),
            )
        {
            self.search.current = Some(position);
            self.panel = None;
        }
    }

    fn next_hit(&mut self, forward: bool) {
        let count = self.search.hits.len();
        if count != 0 {
            let position = match self.search.current {
                Some(i) if forward => (i + 1) % count,
                Some(i) => (i + count - 1) % count,
                None if forward => 0,
                None => count - 1,
            };
            self.search_jump(position);
        }
    }

    fn start_search(&mut self, editor: Editor) {
        let query = reading::query(&editor.text());
        if query.is_empty() {
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        if self.worker.search(query, Arc::clone(&cancel)) {
            self.cancel_search();
            self.search = SearchState {
                query: editor.text(),
                running: Some(cancel),
                ..Default::default()
            };
        }
    }

    /// Returns true to close the book and go back to its edition.
    pub(super) fn key(&mut self, key: KeyEvent, msg: &mut String) -> bool {
        if key.modifiers == KeyModifiers::CONTROL && key.code == KeyCode::Char('f') {
            if matches!(self.panel, Some(Panel::Search(..))) {
                self.panel = None;
            } else {
                self.panel = Some(Panel::Search(
                    Editor::from_text(&self.search.query),
                    self.search.current.unwrap_or(0),
                ));
            }
            return false;
        }
        if !key.modifiers.difference(KeyModifiers::SHIFT).is_empty() {
            return false;
        }
        if matches!(self.panel, Some(Panel::Recover)) {
            self.recover_key(key.code, msg);
            return false;
        }
        if self.panel.is_some() {
            self.panel_key(key.code, msg);
            return false;
        }
        if self.caret.is_some() && self.selection_key(key) {
            return false;
        }
        if self.retarget {
            match key.code {
                KeyCode::Enter if self.link.is_none() => {
                    self.confirm_retarget = true;
                    return false;
                }
                KeyCode::Esc => {
                    self.retarget = false;
                    self.source = None;
                    self.pending_source = false;
                    *msg = "Kept the saved source as it was.".into();
                    return false;
                }
                _ => {}
            }
        }
        match key.code {
            KeyCode::Esc => {
                if self.search.running.is_some() {
                    self.cancel_search();
                } else {
                    return !self.back();
                }
            }
            KeyCode::Backspace => {
                self.back();
            }
            KeyCode::Up => self.scroll(false, false),
            KeyCode::Down => self.scroll(true, false),
            KeyCode::PageUp => self.scroll(false, true),
            KeyCode::PageDown => self.scroll(true, true),
            KeyCode::End => {
                if self.move_window(Navigation::End) {
                    self.clear_selection();
                    self.gestures.clear();
                } else if matches!(self.loading, Some(Pending::Window(_))) {
                    self.pin_end = true;
                    self.clear_selection();
                    self.gestures.clear();
                }
            }
            KeyCode::Char('[') => self.step_chapter(false),
            KeyCode::Char(']') => self.step_chapter(true),
            KeyCode::Char('t') => self.panel = Some(Panel::Contents(0)),
            KeyCode::Char('b') => self.panel = Some(Panel::Bookmarks(0)),
            KeyCode::Char('B') => {
                if self.record.bookmarks.len() >= BOOKMARKS {
                    *msg = "This book has 128 bookmarks. Remove one to add another.".into();
                } else if let Some(place) = self.place()
                    && self.chapter.as_ref().is_some_and(|c| !c.note)
                {
                    let label = reading::short_label(
                        &format!("{} · {}", self.section(self.index), place.excerpt()),
                        LABEL_GRAPHEMES,
                    );
                    self.draft = Some(place);
                    self.panel = Some(Panel::Label(Editor::from_text(&label), None));
                }
            }
            KeyCode::Tab => self.focus_link(true),
            KeyCode::BackTab => self.focus_link(false),
            KeyCode::Enter => {
                if let Some(link) = self
                    .link
                    .and_then(|selected| self.visible_links().get(selected).cloned())
                {
                    if let Some(index) = self.find_href(&link.path) {
                        self.jump(Target {
                            index,
                            fragment: link.fragment.clone(),
                        });
                    } else {
                        *msg = "That link does not lead to a chapter in this book.".into();
                    }
                }
            }
            KeyCode::Char('n') => self.next_hit(true),
            KeyCode::Char('N') => self.next_hit(false),
            KeyCode::Char('m') => self.open_marks(msg),
            KeyCode::Char('o') if self.retarget => {
                *msg =
                    "Finish choosing the new target first. Enter saves it, Esc keeps the old one."
                        .into();
            }
            KeyCode::Char('o') => self.open_note = self.mark_at_caret(),
            KeyCode::Char('v') => {
                self.caret = self
                    .chapter
                    .as_ref()
                    .and_then(|c| c.layout.first_visible_position(self.top));
            }
            _ => {}
        }
        false
    }

    fn panel_key(&mut self, key: KeyCode, msg: &mut String) {
        if key == KeyCode::Esc {
            self.cancel_search();
            self.panel = None;
            return;
        }
        if let Some(Panel::Marks(selected)) = self.panel {
            self.marks_key(key, selected, msg);
            return;
        }
        if let Some(Panel::Contents(selected)) = self.panel {
            let items = self.contents();
            if key == KeyCode::Enter {
                if let Some(target) = items.get(selected).and_then(|row| row.target.clone())
                    && self.jump(target)
                {
                    self.panel = None;
                }
            } else {
                self.panel = Some(Panel::Contents(move_row(
                    key,
                    selected,
                    items.len(),
                    self.rows,
                )));
            }
            return;
        }
        if self.editing() {
            let panel = self.panel.take();
            match panel {
                Some(Panel::Search(editor, pos)) if key == KeyCode::Enter => {
                    if editor.text() == self.search.query && !self.search.hits.is_empty() {
                        self.panel = Some(Panel::Search(editor, pos));
                        self.search_jump(pos);
                    } else {
                        self.start_search(Editor::from_text(&editor.text()));
                        self.panel = Some(Panel::Search(editor, 0));
                    }
                }
                Some(Panel::Search(editor, pos))
                    if matches!(
                        key,
                        KeyCode::Up | KeyCode::Down | KeyCode::PageUp | KeyCode::PageDown
                    ) =>
                {
                    let shown = if editor.text() == self.search.query {
                        self.search.hits.len()
                    } else {
                        0
                    };
                    self.panel = Some(Panel::Search(editor, move_row(key, pos, shown, self.rows)));
                }
                Some(Panel::Label(editor, at))
                    if key == KeyCode::Enter && !editor.text().trim().is_empty() =>
                {
                    let label = display_label(editor.text().trim());
                    if let Some(bookmark) =
                        at.and_then(|index| self.record.bookmarks.get_mut(index))
                    {
                        bookmark.label = label;
                        self.panel = Some(Panel::Bookmarks(at.unwrap_or(0)));
                    } else if let Some(place) = self.draft.take() {
                        // The passage Shift-B was pressed on, not wherever the view is now.
                        self.record.bookmarks.push(state::Bookmark { label, place });
                    }
                    self.dirty = Some(Instant::now());
                    *msg = self
                        .flush_if_dirty()
                        .unwrap_or_else(|| "Bookmark saved".into());
                }
                other => {
                    self.panel = other;
                    self.edit_field(key, None);
                }
            }
            return;
        }
        if let Some(Panel::Remove(selected)) = self.panel {
            if key == KeyCode::Enter {
                self.record.bookmarks.remove(selected);
                self.dirty = Some(Instant::now());
                *msg = self
                    .flush_if_dirty()
                    .unwrap_or_else(|| "Bookmark removed".into());
                self.panel = Some(Panel::Bookmarks(selected.saturating_sub(1)));
            }
            return;
        }
        if let Some(Panel::Bookmarks(selected)) = self.panel {
            let bookmark = self.record.bookmarks.get(selected);
            match (key, bookmark) {
                (KeyCode::Enter, Some(bookmark)) => {
                    let place = bookmark.place.clone();
                    if let Some(index) = self.find_href(&place.href) {
                        if self.load(
                            Target {
                                index,
                                fragment: None,
                            },
                            Landing::Bookmark(place),
                        ) {
                            self.panel = None;
                        }
                    } else {
                        *msg =
                            "This bookmark's chapter is missing. Open Contents to find your place."
                                .into();
                    }
                }
                (KeyCode::Char('e'), Some(bookmark)) => {
                    self.panel = Some(Panel::Label(
                        Editor::from_text(&bookmark.label),
                        Some(selected),
                    ))
                }
                (KeyCode::Delete, Some(_)) => self.panel = Some(Panel::Remove(selected)),
                _ => {
                    self.panel = Some(Panel::Bookmarks(move_row(
                        key,
                        selected,
                        self.record.bookmarks.len(),
                        self.rows,
                    )))
                }
            }
        }
    }

    fn selection_key(&mut self, key: KeyEvent) -> bool {
        if key.code == KeyCode::Esc {
            self.clear_selection();
            return true;
        }
        if !matches!(
            key.code,
            KeyCode::Left | KeyCode::Right | KeyCode::Up | KeyCode::Down
        ) {
            return false;
        }
        self.gesture(Gesture::Select(key));
        true
    }

    fn move_selection(&mut self, key: KeyEvent) {
        if let Some(column) = self.caret_column() {
            self.continue_selection(key, column);
        } else if let Some(caret) = self.caret.clone()
            && self.move_window(Navigation::Reflow(Some(caret)))
        {
            self.selection_move = Some((key, None));
        }
    }

    fn fit_window(&mut self) {
        let Some(chapter) = &self.chapter else {
            return;
        };
        if self.pin_end {
            let first = chapter.total_rows.saturating_sub(self.rows);
            if chapter.layout.measure != self.width
                || chapter.has_more()
                || first < chapter.layout.row_range.start
            {
                self.move_window(Navigation::End);
            } else {
                let top = chapter.layout.lines.len().saturating_sub(self.rows);
                if self.top != top {
                    self.top = top;
                    self.save_place();
                }
            }
        } else if chapter.layout.measure != self.width {
            let pos = chapter.layout.first_visible_position(self.top);
            self.move_window(Navigation::Reflow(pos));
        } else if chapter.has_more() && self.top + self.rows > chapter.layout.lines.len() {
            self.move_window(Navigation::Row(chapter.base_row(self.top)));
        }
    }

    fn caret_column(&self) -> Option<usize> {
        self.chapter
            .as_ref()?
            .layout
            .cell_for_position(self.caret.as_ref()?)
            .map(|(_, column)| column)
    }

    fn continue_selection(&mut self, key: KeyEvent, column: usize) {
        let (Some(chapter), Some(caret)) = (&self.chapter, &self.caret) else {
            return;
        };
        let layout = &chapter.layout;
        let model = &chapter.model;
        let order = position_order(model, caret);
        let row = layout.cell_for_position(caret).map(|(line, _)| line);
        let backward = matches!(key.code, KeyCode::Up | KeyCode::Left);
        let next = match key.code {
            KeyCode::Up | KeyCode::Down => {
                let range = if backward {
                    0..row.unwrap_or(layout.lines.len())
                } else {
                    row.map_or(0, |line| line + 1)..layout.lines.len()
                };
                let find = |line: &grimoire_core::epub::DisplayLine| {
                    line.cells.iter().any(|cell| {
                        let cell_pos = capture::cell_point(
                            model,
                            line.block_index,
                            line.cell_anchor(cell),
                            cell.byte_offset(),
                        );
                        row.is_some() || (cell_pos < order) == backward && cell_pos != order
                    })
                };
                let lines = &layout.lines[range];
                let line = if backward {
                    lines.iter().rfind(|line| find(line))
                } else {
                    lines.iter().find(|line| find(line))
                };
                line.and_then(|line| {
                    line.cells
                        .iter()
                        .min_by_key(|c| c.start_cell().abs_diff(column))
                        .map(|cell| line.logical_position(cell))
                })
            }
            _ => {
                let range = if backward {
                    0..row.map_or(layout.lines.len(), |line| line + 1)
                } else {
                    row.unwrap_or(0)..layout.lines.len()
                };
                let cells = layout.lines[range]
                    .iter()
                    .flat_map(|line| line.cells.iter().map(move |cell| (line, cell)));
                let cell_order = |(line, cell): &(
                    &grimoire_core::epub::DisplayLine,
                    &grimoire_core::epub::CellMapping,
                )| {
                    capture::cell_point(
                        model,
                        line.block_index,
                        line.cell_anchor(cell),
                        cell.byte_offset(),
                    )
                };
                let candidate = if backward {
                    cells
                        .filter(|cell| cell_order(cell) < order)
                        .max_by_key(cell_order)
                } else {
                    cells
                        .filter(|cell| cell_order(cell) > order)
                        .min_by_key(cell_order)
                };
                candidate.map(|(line, cell)| line.logical_position(cell))
            }
        };
        if let Some(next) = next {
            if key.modifiers.contains(KeyModifiers::SHIFT) {
                self.selection.get_or_insert_with(|| caret.clone());
            } else {
                self.selection = None;
            }
            if let Some(line) = layout.line_for_position(&next) {
                self.top = self
                    .top
                    .clamp(line.saturating_add(1).saturating_sub(self.rows), line);
            }
            self.caret = Some(next);
            self.save_place();
        } else {
            let next = if backward {
                (layout.row_range.start > 0)
                    .then(|| layout.row_range.start.saturating_sub(self.rows))
            } else {
                chapter.has_more().then_some(layout.row_range.end)
            };
            if let Some(row) = next {
                if self.move_window(Navigation::Row(row)) {
                    self.selection_move = Some((key, Some(column)));
                }
            } else if key.modifiers.contains(KeyModifiers::SHIFT) {
                self.selection.get_or_insert_with(|| caret.clone());
            }
        }
    }

    pub(super) fn draw(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        theme: &Theme,
        pictures: Option<&mut crate::display::FramePictures>,
        visible: bool,
    ) {
        if area.is_empty() {
            return;
        }
        let [head, author, body, status, foot] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(1),
            Constraint::Length(1),
            Constraint::Length(2),
        ])
        .areas(area);
        self.rows = usize::from(body.height.max(1));
        self.width = reading_measure(usize::from(area.width.saturating_sub(2)));
        self.fit_window();
        if let (Some(layer), Some(chapter)) = (pictures, &mut self.chapter) {
            self.pictures.frame(
                chapter,
                &mut self.top,
                body,
                self.pin_end,
                layer,
                (visible && self.panel.is_none()).then_some(&self.worker),
            );
        } else {
            self.pictures.cancel();
        }
        let title = match self.panel {
            Some(Panel::Contents(_)) => "Contents",
            Some(Panel::Search(..)) => "Find in book…",
            Some(Panel::Bookmarks(_)) => "Bookmarks",
            Some(Panel::Label(_, Some(_))) => "Rename bookmark…",
            Some(Panel::Label(_, None)) => "Add bookmark…",
            Some(Panel::Remove(_)) => "Remove bookmark?",
            Some(Panel::Recover) => "Open source",
            Some(Panel::Marks(_)) => "Brain marks",
            None if self.chapter.as_ref().is_some_and(|c| c.note) => "Note",
            None => self.title(),
        };
        frame.render_widget(
            Paragraph::new(title).centered().style(
                Style::default()
                    .fg(theme.accent)
                    .add_modifier(Modifier::BOLD),
            ),
            head,
        );
        if let Some(info) = &self.info {
            frame.render_widget(
                Paragraph::new(info.author.as_str())
                    .centered()
                    .style(Style::default().fg(theme.dim)),
                author,
            );
        }
        self.place_marks();
        if self.panel.is_some() {
            self.draw_panel(frame, body, foot, theme);
            return;
        }
        if let Some(error) = &self.error {
            frame.render_widget(
                Paragraph::new(error.as_str())
                    .wrap(Wrap { trim: true })
                    .style(Style::default().fg(theme.text)),
                body,
            );
        } else if let Some(chapter) = &self.chapter {
            self.draw_text(frame, body, theme, chapter);
        } else {
            frame.render_widget(
                Paragraph::new("Opening EPUB…").style(Style::default().fg(theme.dim)),
                body,
            );
        }
        if let Some(info) = &self.info {
            let mut line = format!(
                "{} · Section {} of {}",
                self.section(self.index),
                self.index + 1,
                info.paths.len()
            );
            if let Some(marks) = self.mark_status() {
                line.push_str(" · ");
                line.push_str(&marks);
            }
            frame.render_widget(
                Paragraph::new(line).style(Style::default().fg(theme.dim)),
                status,
            );
        }
        let hint = if self.retarget && self.caret.is_none() {
            "Choose a new target · t Contents · v Select · Enter Save new target · Esc Keep the old one"
        } else if self.chapter.as_ref().is_some_and(|c| c.note) {
            "↑↓ Scroll · Backspace or Esc Return from note"
        } else if !self.retarget && self.selection.is_some() && self.mark_at_caret().is_some() {
            "Arrows Move caret · Shift+arrows Select · q Quote into draft · Esc Clear selection\no Open note in Outline"
        } else if self.selection.is_some() {
            "Arrows Move caret · Shift+arrows Select · q Quote into draft · Esc Clear selection"
        } else if !self.retarget && self.caret.is_some() && self.mark_at_caret().is_some() {
            "Arrows Move caret · Shift+arrows Select · Esc Clear selection\no Open note in Outline"
        } else if self.caret.is_some() {
            "Arrows Move caret · Shift+arrows Select · Esc Clear selection"
        } else {
            "t Contents · Ctrl-F Find in book · b Bookmarks · Shift-B Add bookmark\n[ Previous section · ] Next section · Tab Links · v Select · Esc Back"
        };
        frame.render_widget(
            Paragraph::new(hint).style(Style::default().fg(theme.dim)),
            foot,
        );
    }

    fn draw_text(&self, frame: &mut Frame, body: Rect, theme: &Theme, chapter: &Chapter) {
        let gutter = body.width.saturating_sub(to_u16(chapter.layout.measure)) / 2;
        let linked = self
            .link
            .and_then(|index| self.visible_links().get(index).cloned());
        let selection = self
            .selection
            .as_ref()
            .zip(self.caret.as_ref())
            .map(|(a, b)| {
                let (a, b) = (
                    position_order(&chapter.model, a),
                    position_order(&chapter.model, b),
                );
                a.min(b)..=a.max(b)
            });
        let marks = self.shown_marks();
        let mark_style = Style::default()
            .fg(theme.accent)
            .add_modifier(Modifier::UNDERLINED);
        let buf = frame.buffer_mut();
        for (row, line) in chapter
            .layout
            .lines
            .iter()
            .skip(self.top)
            .take(usize::from(body.height))
            .enumerate()
        {
            let y = body.y + to_u16(row);
            let start = body.x + gutter;
            for span in &line.spans {
                let x = start.saturating_add(to_u16(span.start_cell));
                let mut style = Style::default().fg(if span.style.is_notice {
                    theme.dim
                } else {
                    theme.text
                });
                if span.style.bold {
                    style = style.add_modifier(Modifier::BOLD);
                }
                if span.style.italic {
                    style = style.add_modifier(Modifier::ITALIC);
                }
                if span.style.underline {
                    style = style.add_modifier(Modifier::UNDERLINED);
                }
                if linked.is_some() && linked == span.link {
                    style = style.bg(theme.sel);
                }
                buf.set_stringn(
                    x,
                    y,
                    &span.text,
                    usize::from(body.right().saturating_sub(x)),
                    style,
                );
            }
            let mut marked = false;
            for cell in &line.cells {
                let pos = capture::cell_point(
                    &chapter.model,
                    line.block_index,
                    line.cell_anchor(cell),
                    cell.byte_offset(),
                );
                if marks.iter().any(|range| range.contains(&pos)) {
                    marked = true;
                    let x = start.saturating_add(to_u16(cell.start_cell()));
                    if x < body.right() {
                        buf.set_style(
                            Rect::new(x, y, to_u16(cell.cell_width()).min(body.right() - x), 1),
                            mark_style,
                        );
                    }
                }
                if self
                    .caret
                    .as_ref()
                    .is_some_and(|caret| position_order(&chapter.model, caret) == pos)
                    || selection.as_ref().is_some_and(|range| range.contains(&pos))
                {
                    let x = start.saturating_add(to_u16(cell.start_cell()));
                    if x < body.right() {
                        buf.set_style(
                            Rect::new(x, y, to_u16(cell.cell_width()).min(body.right() - x), 1),
                            Style::default().bg(theme.sel),
                        );
                    }
                }
            }
            // The non-colour cue: a bar in the margin, for the console too.
            if marked && gutter > 0 {
                let x = start.saturating_sub(gutter.min(2));
                buf.set_string(x, y, marks::MARK, Style::default().fg(theme.accent));
            }
        }
    }

    /// The matches to list while the field holds `field`. They belong to the
    /// submitted query, not to new text typed over it.
    fn search_rows(&self, field: &str) -> Vec<String> {
        if field != self.search.query {
            return Vec::new();
        }
        self.search
            .hits
            .iter()
            .map(|(index, hit)| format!("{} · {}", self.section(*index), hit.excerpt))
            .collect()
    }

    fn draw_panel(&mut self, frame: &mut Frame, body: Rect, foot: Rect, theme: &Theme) {
        let (rows, selected, hint): (Vec<String>, usize, &str) = match &self.panel {
            Some(Panel::Contents(at)) => (
                self.contents().into_iter().map(|row| row.label).collect(),
                *at,
                "↑↓ Choose · Enter Jump · Esc Back",
            ),
            Some(Panel::Search(editor, at)) => (
                self.search_rows(&editor.text()),
                *at,
                if editor.text() != self.search.query {
                    "Enter Search · Esc Back"
                } else if self.search.running.is_some() {
                    "Searching… · Esc Cancel"
                } else if self.search.more {
                    "First 200 matches. Narrow your search."
                } else if self.search.partial {
                    "Partial results. Some sections could not be searched."
                } else {
                    "Enter Search or jump · ↑↓ Choose · Esc Back"
                },
            ),
            Some(Panel::Bookmarks(at)) => (
                self.record
                    .bookmarks
                    .iter()
                    .map(|b| display_label(&b.label))
                    .collect(),
                *at,
                "Enter Jump · e Rename · Delete Remove · Esc Back",
            ),
            Some(Panel::Label(..)) => (Vec::new(), 0, "Enter Save · Esc Cancel"),
            Some(Panel::Recover) => {
                self.draw_recover(frame, body, foot, theme);
                return;
            }
            Some(Panel::Marks(at)) => {
                let at = *at;
                self.draw_marks(frame, body, foot, theme, at);
                return;
            }
            Some(Panel::Remove(at)) => (
                self.record
                    .bookmarks
                    .get(*at)
                    .map(|b| vec![display_label(&b.label)])
                    .unwrap_or_default(),
                0,
                "Enter Remove · Esc Cancel",
            ),
            None => return,
        };
        let editor_rows = u16::from(self.editing());
        let [field, list] =
            Layout::vertical([Constraint::Length(editor_rows), Constraint::Min(0)]).areas(body);
        let room = usize::from(list.height.max(1));
        let start = selected.saturating_add(1).saturating_sub(room);
        let lines: Vec<_> = rows
            .into_iter()
            .enumerate()
            .skip(start)
            .take(room)
            .map(|(index, label)| {
                Line::styled(
                    label,
                    if selected == index {
                        Style::default().fg(theme.accent).bg(theme.sel)
                    } else {
                        Style::default().fg(theme.text)
                    },
                )
            })
            .collect();
        frame.render_widget(Paragraph::new(lines), list);
        frame.render_widget(
            Paragraph::new(hint)
                .wrap(Wrap { trim: true })
                .style(Style::default().fg(theme.dim)),
            foot,
        );
        if let Some(Panel::Search(editor, _) | Panel::Label(editor, _)) = &mut self.panel {
            draw_draft(frame, editor, field, Style::default().fg(theme.text), true);
        }
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        self.suspend();
    }
}

fn position_order(chapter: &ChapterStream, position: &LogicalPosition) -> capture::SpanPoint {
    capture::point(chapter, position)
}

fn combine_notices(primary: Option<String>, secondary: Option<String>) -> Option<String> {
    match (primary, secondary) {
        (Some(a), Some(b)) if a != b => Some(format!("{a} · {b}")),
        (Some(a), _) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    }
}

fn move_row(key: KeyCode, position: usize, len: usize, page: usize) -> usize {
    let last = len.saturating_sub(1);
    match key {
        KeyCode::Up => position.saturating_sub(1),
        KeyCode::Down => (position + 1).min(last),
        KeyCode::PageUp => position.saturating_sub(page),
        KeyCode::PageDown => (position + page).min(last),
        _ => position,
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use grimoire_core::export::{ExportOptions, Scope, export};
    use grimoire_core::project::Project;

    use super::*;

    const HASH: &str = "0000000000000000000000000000000000000000000000000000000000000000";

    fn open(temp: &Path) -> Reader {
        let text: String = (1..=80)
            .map(|n| format!("Paragraph number {n} of the tide.\n\n"))
            .collect();
        open_text(temp, &text)
    }

    fn open_text(temp: &Path, text: &str) -> Reader {
        let project = temp.join("draft");
        let chapter = project.join("manuscript/01-Part/01-Chapter");
        std::fs::create_dir_all(&chapter).unwrap();
        std::fs::write(project.join("novel.toml"), "title = \"Tide\"").unwrap();
        std::fs::write(chapter.join("01-Scene.md"), text).unwrap();
        let report = export(
            &Project::load(&project).unwrap(),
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
        let epub = report
            .files
            .into_iter()
            .find(|path| path.extension().is_some_and(|ext| ext == "epub"))
            .unwrap();
        let mut reader = Reader::open(
            EditionKey {
                work: grimoire_brain::model::NodeId::Builtin(grimoire_brain::model::Builtin::Book),
                edition: grimoire_brain::model::OpId {
                    clock: 1,
                    device: 1,
                },
            },
            File::open(epub).unwrap(),
            HASH.into(),
            "Tide".into(),
            &temp.join("data"),
        )
        .unwrap();
        settle(&mut reader);
        // The export has front matter and a part page before the manuscript.
        let index = reader
            .info
            .as_ref()
            .unwrap()
            .paths
            .iter()
            .position(|path| path.ends_with("/chapter-01.xhtml"))
            .unwrap();
        assert!(reader.load(
            Target {
                index,
                fragment: None
            },
            Landing::Start,
        ));
        settle(&mut reader);
        assert_eq!(reader.index, index);
        reader
    }

    fn settle(reader: &mut Reader) {
        for _ in 0..6_000 {
            reader.tick();
            if reader.loading.is_none() && reader.chapter.is_some() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("the reader did not open its chapter");
    }

    fn press(reader: &mut Reader, code: KeyCode, modifiers: KeyModifiers) -> String {
        let mut msg = String::new();
        reader.key(KeyEvent::new(code, modifiers), &mut msg);
        msg
    }

    #[test]
    fn a_new_target_refuses_a_selection_it_cannot_save_and_keeps_the_old_one() {
        let temp = tempfile::tempdir().unwrap();
        let long = "The tide ran long. ".repeat(160);
        let mut reader = open_text(temp.path(), &format!("{long}\n\nQuiet water.\n"));
        let old = reader.capture(false).unwrap();
        let reference = grimoire_brain::epub_reference::EpubSourceReference {
            version: grimoire_brain::epub_reference::RECORD_VERSION,
            target: grimoire_brain::epub_reference::EpubSourceTarget {
                edition: reader.edition,
                media_sha256: HASH.into(),
            },
            display: grimoire_brain::epub_reference::EpubSourceDisplay {
                title: "Tide".into(),
                credits: String::new(),
                section: None,
                quote: None,
            },
            locator: old.locator.clone(),
            capture: "c0ffee".into(),
        };
        reader.source = Some(capture::SourceRecovery {
            node: grimoire_brain::model::NodeId::Builtin(grimoire_brain::model::Builtin::Book),
            reference,
            reason: capture::Recovery::Open,
        });
        reader.retarget = true;

        // More than 2 KB selected: refused, and the old target is kept.
        let model = Arc::clone(&reader.chapter.as_ref().unwrap().model);
        let (block, text) = model
            .blocks
            .iter()
            .enumerate()
            .map(|(index, block)| (index, grimoire_core::epub::reading::block_text(block)))
            .find(|(_, text)| text.len() > 2500)
            .unwrap();
        let at = |byte_offset| LogicalPosition {
            block_index: block,
            anchor: model.blocks[block].anchor.clone(),
            byte_offset,
        };
        reader.selection = Some(at(0));
        reader.caret = Some(at(text.len() - 1));
        press(&mut reader, KeyCode::Enter, KeyModifiers::NONE);
        assert_eq!(
            reader.take_retarget().map(|result| result.map(|_| ())),
            Some(Err(capture::REFUSED_SELECTION))
        );
        assert!(reader.retarget);
        assert!(reader.source.is_some());

        // Esc clears the selection; Enter then saves the place only.
        press(&mut reader, KeyCode::Esc, KeyModifiers::NONE);
        assert!(reader.retarget && reader.selection.is_none());
        press(&mut reader, KeyCode::Enter, KeyModifiers::NONE);
        let (source, reference) = reader.take_retarget().unwrap().unwrap();
        assert_eq!(
            source.node,
            grimoire_brain::model::NodeId::Builtin(grimoire_brain::model::Builtin::Book)
        );
        assert!(!reference.is_highlight());
        assert_eq!(reference.capture, "c0ffee");
    }

    fn retarget_reference(reader: &Reader) -> grimoire_brain::epub_reference::EpubSourceReference {
        let old = reader.capture(false).unwrap();
        grimoire_brain::epub_reference::EpubSourceReference {
            version: grimoire_brain::epub_reference::RECORD_VERSION,
            target: grimoire_brain::epub_reference::EpubSourceTarget {
                edition: reader.edition,
                media_sha256: HASH.into(),
            },
            display: grimoire_brain::epub_reference::EpubSourceDisplay {
                title: "Tide".into(),
                credits: String::new(),
                section: None,
                quote: None,
            },
            locator: old.locator,
            capture: "c0ffee".into(),
        }
    }

    #[test]
    fn retargeting_into_a_long_section_heading_produces_a_valid_record() {
        let temp = tempfile::tempdir().unwrap();
        let mut reader = open_text(temp.path(), "Quiet water along the bank.\n");
        let long_heading = "Chapter ".to_owned() + &"VeryLongHeading ".repeat(20);
        assert!(long_heading.len() > grimoire_brain::epub_reference::MAX_SECTION_BYTES);
        reader.chapter.as_mut().unwrap().heading = Some(long_heading);
        if let Some(info) = &mut reader.info {
            info.contents.clear();
        }
        let reference = retarget_reference(&reader);
        reader.source = Some(capture::SourceRecovery {
            node: grimoire_brain::model::NodeId::Builtin(grimoire_brain::model::Builtin::Book),
            reference,
            reason: capture::Recovery::Open,
        });
        reader.retarget = true;
        press(&mut reader, KeyCode::Enter, KeyModifiers::NONE);
        let (_, updated) = reader.take_retarget().unwrap().unwrap();
        assert!(
            updated.validate().is_ok(),
            "retargeted record invalid: {:?}",
            updated.validate()
        );
    }

    #[test]
    fn pressing_o_on_a_mark_during_retarget_does_not_leave_retarget_mode() {
        let temp = tempfile::tempdir().unwrap();
        let mut reader = open_text(temp.path(), "The tide turned along the bank.\n");
        let node = grimoire_brain::model::NodeId::Builtin(grimoire_brain::model::Builtin::Book);
        let reference = retarget_reference(&reader);
        reader.marks = vec![capture::SavedMark {
            node,
            user_note: "Tide note".into(),
            reference: reference.clone(),
        }];
        reader.place_marks();
        reader.source = Some(capture::SourceRecovery {
            node,
            reference,
            reason: capture::Recovery::Open,
        });
        reader.retarget = true;
        press(&mut reader, KeyCode::Char('v'), KeyModifiers::NONE);
        assert_eq!(reader.mark_at_caret(), Some(node));
        let msg = press(&mut reader, KeyCode::Char('o'), KeyModifiers::NONE);
        assert!(
            reader.take_open_note().is_none(),
            "pressing o during retarget must not jump to Outline"
        );
        assert!(
            msg.contains("Finish choosing the new target first"),
            "{msg}"
        );
    }

    #[test]
    fn a_failed_section_save_reports_the_error_and_scroll_keeps_the_retry() {
        let temp = tempfile::tempdir().unwrap();
        let mut reader = open(temp.path());
        reader.flush_if_dirty();
        let blocked = temp.path().join("blocked");
        std::fs::write(&blocked, "file in place of a directory").unwrap();
        reader.path = blocked.join("places.json");
        reader.step_chapter(false);
        assert!(reader.is_loading());
        let notice = reader.tick().unwrap();
        assert!(notice.contains("Could not save reading places"));
        let retry = reader.dirty.unwrap();
        settle(&mut reader);
        reader.scroll(true, false);
        assert_eq!(reader.dirty, Some(retry));
    }

    #[test]
    fn contents_stay_open_until_the_jump_starts() {
        let temp = tempfile::tempdir().unwrap();
        let mut reader = open(temp.path());
        reader.width = 38;
        reader.fit_window();
        assert!(reader.is_loading());
        press(&mut reader, KeyCode::Char('t'), KeyModifiers::NONE);
        press(&mut reader, KeyCode::Enter, KeyModifiers::NONE);
        assert!(matches!(reader.panel, Some(Panel::Contents(_))));
        settle(&mut reader);
        press(&mut reader, KeyCode::Enter, KeyModifiers::NONE);
        assert!(reader.panel.is_none());
    }

    #[test]
    fn highlights_both_quote_endpoints_and_selects_a_single_grapheme() {
        use ratatui::{Terminal, backend::TestBackend};
        let temp = tempfile::tempdir().unwrap();
        let mut reader = open_text(temp.path(), "abc");
        let chapter = reader.chapter.as_ref().unwrap();
        let (row, line) = chapter
            .layout
            .lines
            .iter()
            .enumerate()
            .find(|(_, line)| line.plain_text() == "abc")
            .unwrap();
        reader.top = row;
        reader.caret = line.cells.last().map(|cell| line.logical_position(cell));
        press(&mut reader, KeyCode::Left, KeyModifiers::SHIFT);
        let mut terminal = Terminal::new(TestBackend::new(80, 1)).unwrap();
        let theme = crate::theme::default_theme();
        terminal
            .draw(|frame| {
                reader.draw_text(
                    frame,
                    frame.area(),
                    &theme,
                    reader.chapter.as_ref().unwrap(),
                )
            })
            .unwrap();
        for symbol in ["b", "c"] {
            assert!(
                terminal
                    .backend()
                    .buffer()
                    .content
                    .iter()
                    .any(|cell| cell.symbol() == symbol && cell.bg == theme.sel)
            );
        }

        let temp = tempfile::tempdir().unwrap();
        let mut single = open_text(temp.path(), "A");
        let chapter = single.chapter.as_ref().unwrap();
        single.top = chapter
            .layout
            .lines
            .iter()
            .position(|line| line.plain_text() == "A")
            .unwrap();
        press(&mut single, KeyCode::Char('v'), KeyModifiers::NONE);
        press(&mut single, KeyCode::Right, KeyModifiers::SHIFT);
        let (_, _, _, from, to) = single.selection_context().unwrap();
        assert_eq!(from, to);
    }

    #[test]
    fn closing_during_reflow_keeps_the_last_visible_place() {
        let temp = tempfile::tempdir().unwrap();
        let mut reader = open(temp.path());
        reader.flush_if_dirty();
        let saved = reader.record.last.clone();
        reader.scroll(true, false);
        reader.scroll(true, false);
        let visible = reader.place().unwrap();
        assert_ne!(Some(&visible), saved.as_ref());
        reader.width = 38;
        reader.fit_window();
        assert!(reader.is_loading());
        assert!(reader.chapter.is_none());
        assert!(reader.suspend().is_none());
        assert_eq!(Record::load(&reader.path, HASH.into()).last, Some(visible));
    }

    #[test]
    fn scroll_keys_keep_their_order_at_the_start_during_reflow() {
        let temp = tempfile::tempdir().unwrap();
        let mut reader = open(temp.path());
        reader.width = 38;
        reader.fit_window();
        assert!(reader.is_loading());
        press(&mut reader, KeyCode::Up, KeyModifiers::NONE);
        press(&mut reader, KeyCode::Down, KeyModifiers::NONE);
        settle(&mut reader);
        assert_eq!(reader.top, 1);
    }

    #[test]
    fn find_holds_queued_scroll_until_closed_or_a_hit_is_opened() {
        let temp = tempfile::tempdir().unwrap();
        let mut reader = open(temp.path());
        reader.width = 38;
        reader.fit_window();
        press(&mut reader, KeyCode::Down, KeyModifiers::NONE);
        press(&mut reader, KeyCode::Char('f'), KeyModifiers::CONTROL);
        settle(&mut reader);
        assert_eq!(reader.top, 0);
        press(&mut reader, KeyCode::Esc, KeyModifiers::NONE);
        settle(&mut reader);
        assert_eq!(reader.top, 1);

        reader.width = 39;
        reader.fit_window();
        press(&mut reader, KeyCode::Down, KeyModifiers::NONE);
        press(&mut reader, KeyCode::Char('f'), KeyModifiers::CONTROL);
        settle(&mut reader);
        reader.search.hits.push((
            reader.index,
            Hit {
                block: 0,
                range: 0..9,
                excerpt: "Paragraph".into(),
            },
        ));
        press(&mut reader, KeyCode::Enter, KeyModifiers::NONE);
        settle(&mut reader);
        assert!(reader.panel.is_none());
        assert_eq!(reader.top, 0);
    }

    #[test]
    fn selection_keys_replay_across_a_window_and_escape_clears_them() {
        let temp = tempfile::tempdir().unwrap();
        let mut reader = open(temp.path());
        let last_in_window = |reader: &Reader| {
            let chapter = reader.chapter.as_ref().unwrap();
            assert!(chapter.has_more());
            chapter
                .layout
                .lines
                .iter()
                .rev()
                .find_map(|line| line.cells.first().map(|cell| line.logical_position(cell)))
                .unwrap()
        };
        let start = last_in_window(&reader);
        reader.caret = Some(start.clone());
        press(&mut reader, KeyCode::Down, KeyModifiers::SHIFT);
        assert!(reader.is_loading());
        press(&mut reader, KeyCode::Down, KeyModifiers::SHIFT);
        settle(&mut reader);
        assert_eq!(reader.selection.as_ref(), Some(&start));
        assert_eq!(
            reader.caret.as_ref().unwrap().block_index,
            start.block_index + 2
        );

        reader.caret = Some(last_in_window(&reader));
        press(&mut reader, KeyCode::Down, KeyModifiers::SHIFT);
        assert!(reader.is_loading());
        press(&mut reader, KeyCode::Down, KeyModifiers::SHIFT);
        assert!(reader.defer_quote());
        press(&mut reader, KeyCode::Esc, KeyModifiers::NONE);
        settle(&mut reader);
        assert!(reader.caret.is_none());
        assert!(!reader.has_selection());
        assert!(!reader.selection_pending());
        assert!(!reader.take_ready_quote());
    }

    #[test]
    fn end_lands_on_the_last_screen_after_console_resize() {
        use ratatui::{Terminal, backend::TestBackend};

        let temp = tempfile::tempdir().unwrap();
        let mut reader = open(temp.path());
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        let draw = |terminal: &mut Terminal<TestBackend>, reader: &mut Reader| {
            terminal
                .draw(|frame| {
                    reader.draw(
                        frame,
                        frame.area(),
                        &crate::theme::default_theme(),
                        None,
                        true,
                    )
                })
                .unwrap();
        };
        for (width, height) in [(80, 15), (70, 15), (80, 110)] {
            terminal.backend_mut().resize(80, 24);
            draw(&mut terminal, &mut reader);
            settle(&mut reader);
            press(&mut reader, KeyCode::End, KeyModifiers::NONE);
            assert!(reader.is_loading());
            terminal.backend_mut().resize(width, height);
            draw(&mut terminal, &mut reader);
            settle(&mut reader);
            let chapter = reader.chapter.as_ref().unwrap();
            assert_eq!(chapter.layout.measure, reader.width);
            assert_eq!(chapter.layout.row_range.end, chapter.total_rows);
            assert_eq!(
                chapter.base_row(reader.top),
                chapter.total_rows - reader.rows
            );
        }
    }

    #[test]
    fn a_megabyte_chapter_scrolls_selects_between_windows_and_finds_a_passage() {
        use ratatui::{Terminal, backend::TestBackend};

        let temp = tempfile::tempdir().unwrap();
        let phrase = "Water ran down the bank and into the lower harbor. ";
        let half = phrase.repeat(512 * 1024 / phrase.len() + 1);
        let text = format!("{half} Unmistakable compass {half}\n\nLast lantern in the book.");
        assert!(text.len() > 1024 * 1024);
        let mut reader = open_text(temp.path(), &text);
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        let draw = |terminal: &mut Terminal<TestBackend>, reader: &mut Reader| {
            terminal
                .draw(|frame| {
                    reader.draw(
                        frame,
                        frame.area(),
                        &crate::theme::default_theme(),
                        None,
                        true,
                    );
                })
                .unwrap();
        };
        draw(&mut terminal, &mut reader);
        press(&mut reader, KeyCode::End, KeyModifiers::NONE);
        settle(&mut reader);
        draw(&mut terminal, &mut reader);
        assert!(
            reader
                .chapter
                .as_ref()
                .unwrap()
                .layout
                .lines
                .iter()
                .skip(reader.top)
                .take(reader.rows)
                .any(|line| line.plain_text().contains("Last lantern in the book."))
        );

        // A page up and down still advances one screen minus an overlap row.
        let end = reader.chapter.as_ref().unwrap().base_row(reader.top);
        press(&mut reader, KeyCode::PageUp, KeyModifiers::NONE);
        settle(&mut reader);
        assert_eq!(
            reader.chapter.as_ref().unwrap().base_row(reader.top),
            end - reader.rows + 1
        );
        press(&mut reader, KeyCode::PageDown, KeyModifiers::NONE);
        settle(&mut reader);
        assert_eq!(reader.chapter.as_ref().unwrap().base_row(reader.top), end);

        press(&mut reader, KeyCode::Char('v'), KeyModifiers::NONE);
        let start = reader.caret.clone().unwrap();
        let window = reader.chapter.as_ref().unwrap().layout.row_range.clone();
        for _ in 0..80 {
            let before = reader.caret.clone().unwrap();
            press(&mut reader, KeyCode::Up, KeyModifiers::SHIFT);
            settle(&mut reader);
            let model = &reader.chapter.as_ref().unwrap().model;
            assert!(
                position_order(model, reader.caret.as_ref().unwrap())
                    < position_order(model, &before)
            );
        }
        let chapter = reader.chapter.as_ref().unwrap();
        assert!(chapter.layout.row_range.start < window.start);
        assert_eq!(reader.selection.as_ref(), Some(&start));
        let caret = reader.caret.as_ref().unwrap();
        assert_eq!(caret.block_index, start.block_index);
        let source = reading::block_text(&chapter.model.blocks[caret.block_index]);
        assert!(source[caret.byte_offset..start.byte_offset].contains(phrase));

        press(&mut reader, KeyCode::Esc, KeyModifiers::NONE);
        press(&mut reader, KeyCode::Char('f'), KeyModifiers::CONTROL);
        reader.edit_field(KeyCode::Null, Some("Unmistakable compass"));
        press(&mut reader, KeyCode::Enter, KeyModifiers::NONE);
        for _ in 0..6_000 {
            reader.tick();
            if reader.search.running.is_none() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(reader.search.running.is_none());
        assert_eq!(reader.search.hits.len(), 1);
        press(&mut reader, KeyCode::Enter, KeyModifiers::NONE);
        settle(&mut reader);
        draw(&mut terminal, &mut reader);
        let chapter = reader.chapter.as_ref().unwrap();
        let (_, hit) = &reader.search.hits[0];
        assert_eq!(chapter.layout.lines[reader.top].block_index, hit.block);
        assert!(
            chapter.layout.lines[reader.top]
                .cells
                .iter()
                .any(|cell| cell.byte_offset() == hit.range.start)
        );
    }

    #[test]
    fn a_section_step_that_cannot_start_keeps_the_way_back_from_a_note() {
        let temp = tempfile::tempdir().unwrap();
        let mut reader = open(temp.path());
        let target = Target {
            index: reader.index,
            fragment: None,
        };
        reader.history.push((target.clone(), None));
        reader.loading = Some(Pending::Chapter(target));
        reader.step_chapter(false);
        assert_eq!(reader.history.len(), 1);
    }

    #[test]
    fn a_failed_save_keeps_the_change_pending_until_it_works() {
        let temp = tempfile::tempdir().unwrap();
        let mut reader = open(temp.path());
        let good = reader.path.clone();
        let blocker = temp.path().join("blocker");
        std::fs::write(&blocker, b"a file, not a folder").unwrap();
        reader.path = blocker.join("record.json");
        reader.dirty = Some(Instant::now() - Duration::from_secs(5));
        assert!(reader.flush_if_dirty().is_some());
        assert!(reader.dirty.is_some());
        reader.path = good;
        reader.dirty = Some(Instant::now() - Duration::from_secs(5));
        assert!(reader.flush_if_dirty().is_none());
        assert!(reader.dirty.is_none());
    }

    #[test]
    fn the_wheel_and_a_scrolled_view_do_not_move_a_bookmark_being_named() {
        let temp = tempfile::tempdir().unwrap();
        let mut reader = open(temp.path());
        let place = reader.place().unwrap();
        press(&mut reader, KeyCode::Char('B'), KeyModifiers::SHIFT);
        assert!(matches!(reader.panel, Some(Panel::Label(..))));
        reader.scroll(true, true);
        assert_eq!(reader.top, 0, "the wheel must not move the hidden chapter");
        // Even if the view moved some other way, the bookmark keeps its passage.
        reader.top = 40;
        press(&mut reader, KeyCode::Enter, KeyModifiers::NONE);
        assert_eq!(reader.record.bookmarks.len(), 1);
        assert_eq!(reader.record.bookmarks[0].place, place);
    }

    #[test]
    fn undo_and_redo_work_in_the_search_field_and_keep_their_history() {
        let temp = tempfile::tempdir().unwrap();
        let mut reader = open(temp.path());
        press(&mut reader, KeyCode::Char('f'), KeyModifiers::CONTROL);
        for ch in "tide".chars() {
            press(&mut reader, KeyCode::Char(ch), KeyModifiers::NONE);
        }
        let text = |reader: &mut Reader| reader.field().unwrap().0.text();
        assert_eq!(text(&mut reader), "tide");
        assert!(reader.field_history(false));
        assert_ne!(text(&mut reader), "tide");
        assert!(reader.field_history(true));
        assert_eq!(text(&mut reader), "tide");
    }

    #[test]
    fn matches_are_listed_only_for_the_query_that_found_them() {
        let temp = tempfile::tempdir().unwrap();
        let mut reader = open(temp.path());
        reader.search.query = "tide".into();
        reader.search.hits.push((
            reader.index,
            Hit {
                block: 0,
                range: 0..4,
                excerpt: "tide".into(),
            },
        ));
        assert_eq!(reader.search_rows("tide").len(), 1);
        assert!(reader.search_rows("ocean").is_empty());
    }

    #[test]
    fn rc36_cr214_011_repeated_spine_path_resolves_consistently_to_first_occurrence() {
        let temp = tempfile::tempdir().unwrap();
        let mut reader = open(temp.path());
        settle(&mut reader);
        let info = reader.info.as_mut().unwrap();
        let first_path = info.paths[0].clone();
        info.paths.push(first_path.clone());
        assert_eq!(
            reader.find_href(&first_path),
            Some(0),
            "repeated spine path should resolve to its first occurrence"
        );
    }

    #[test]
    fn rc36_cr251_008_esc_during_pending_retarget_ignores_late_source_reply() {
        let temp = tempfile::tempdir().unwrap();
        let mut reader = open(temp.path());
        settle(&mut reader);
        let reference = retarget_reference(&reader);
        let source = super::capture::SourceRecovery {
            node: grimoire_brain::model::NodeId::Builtin(grimoire_brain::model::Builtin::Book),
            reference,
            reason: super::capture::Recovery::Open,
        };
        reader.begin_retarget(source);
        // Cancel retarget with Esc before the worker reply arrives.
        let msg = press(&mut reader, KeyCode::Esc, KeyModifiers::NONE);
        assert!(msg.contains("Kept the saved source"));
        assert!(!reader.retarget);
        assert!(reader.source.is_none());
        settle(&mut reader);
        assert!(
            reader.selection.is_none() && reader.caret.is_none(),
            "late source reply after Esc must not select the old passage"
        );
    }

    #[test]
    fn rc36_cr233_003_save_notice_does_not_drop_navigation_notice() {
        let combined = combine_notices(
            Some("That link target is missing or ambiguous.".into()),
            Some("Could not save reading place.".into()),
        );
        assert_eq!(
            combined.as_deref(),
            Some("That link target is missing or ambiguous. · Could not save reading place.")
        );
    }

    #[test]
    fn rc36_cr214_030_end_during_width_reflow_pins_to_end() {
        let temp = tempfile::tempdir().unwrap();
        let text = "Line of prose for testing end key during reflow. ".repeat(80);
        let mut reader = open_text(temp.path(), &text);
        settle(&mut reader);
        reader.rows = 10;
        // Simulate an in-flight width reflow (Pending::Window).
        let model = Arc::clone(&reader.chapter.as_ref().unwrap().model);
        reader.loading = Some(Pending::Window(model));
        reader.chapter = None;
        let _ = press(&mut reader, KeyCode::End, KeyModifiers::NONE);
        assert!(
            reader.pin_end,
            "pressing End during width reflow must set pin_end"
        );
    }

    #[test]
    fn rc36_cr251_009_begin_source_during_load_defers_instead_of_opening_recovery() {
        let temp = tempfile::tempdir().unwrap();
        let mut reader = open(temp.path());
        settle(&mut reader);
        let reference = retarget_reference(&reader);
        let source = super::capture::SourceRecovery {
            node: grimoire_brain::model::NodeId::Builtin(grimoire_brain::model::Builtin::Book),
            reference,
            reason: super::capture::Recovery::Open,
        };
        let model = Arc::clone(&reader.chapter.as_ref().unwrap().model);
        reader.loading = Some(Pending::Window(model));
        reader.begin_source(source);
        assert!(
            !matches!(reader.panel, Some(Panel::Recover)),
            "begin_source during an in-flight load must not falsely open Panel::Recover"
        );
        assert!(reader.pending_source);
    }

    #[test]
    fn rc36_cr251_011_mark_at_caret_matches_when_selection_spans_over_mark() {
        let temp = tempfile::tempdir().unwrap();
        let mut reader = open(temp.path());
        settle(&mut reader);
        let reference = retarget_reference(&reader);
        let node = grimoire_brain::model::NodeId::Builtin(grimoire_brain::model::Builtin::Book);
        reader.marks = vec![capture::SavedMark {
            node,
            user_note: "Note".into(),
            reference,
        }];
        reader.placed = None;
        reader.place_marks();
        let shown = reader.shown_marks();
        assert_eq!(shown.len(), 1);
        let (first, last) = (*shown[0].start(), *shown[0].end());
        // Select a range strictly enclosing the mark: before `first` to after `last`.
        let anchor_first = reader.chapter.as_ref().unwrap().model.blocks[first.0]
            .anchor
            .clone();
        let anchor_last = reader.chapter.as_ref().unwrap().model.blocks[last.0]
            .anchor
            .clone();
        reader.selection = Some(LogicalPosition {
            block_index: first.0,
            anchor: anchor_first,
            byte_offset: first.2.saturating_sub(1),
        });
        reader.caret = Some(LogicalPosition {
            block_index: last.0,
            anchor: anchor_last,
            byte_offset: last.2 + 1,
        });
        assert_eq!(
            reader.mark_at_caret(),
            Some(node),
            "selection enclosing a mark must match mark_at_caret"
        );
    }

    #[test]
    fn rc36_cr251_010_marks_for_repeated_spine_href_only_place_on_resolved_spine_index() {
        let temp = tempfile::tempdir().unwrap();
        let mut reader = open(temp.path());
        settle(&mut reader);
        let reference = retarget_reference(&reader);
        let first_path = reader.info.as_ref().unwrap().paths[0].clone();
        // Simulate a repeated spine entry pointing to the same href at index 1.
        reader.info.as_mut().unwrap().paths.push(first_path);
        let node = grimoire_brain::model::NodeId::Builtin(grimoire_brain::model::Builtin::Book);
        reader.marks = vec![capture::SavedMark {
            node,
            user_note: "Note".into(),
            reference,
        }];
        // Viewing the second occurrence (index 1) must not duplicate the mark that resolves to index 0.
        reader.index = 1;
        reader.placed = None;
        reader.place_marks();
        assert!(
            reader.shown_marks().is_empty(),
            "mark for repeated href must not be placed on a non-matching spine index"
        );
    }

    #[test]
    fn cr259_4955345456_pending_source_waits_for_followup_reflow() {
        let temp = tempfile::tempdir().unwrap();
        let mut reader = open(temp.path());
        settle(&mut reader);
        let reference = retarget_reference(&reader);
        let source = super::capture::SourceRecovery {
            node: grimoire_brain::model::NodeId::Builtin(grimoire_brain::model::Builtin::Book),
            reference,
            reason: super::capture::Recovery::Open,
        };
        let pos = reader
            .chapter
            .as_ref()
            .unwrap()
            .layout
            .first_visible_position(0);
        // Start a window load at the current width, then change width before it finishes
        // so fit_window() queues a follow-up reflow load when the first Event::Chapter lands.
        reader.move_window(Navigation::Reflow(pos));
        assert!(reader.loading.is_some());
        reader.begin_source(source);
        assert!(reader.pending_source);
        reader.width = reader.width.saturating_sub(10).max(24);
        settle(&mut reader);
        assert!(
            !matches!(reader.panel, Some(Panel::Recover)),
            "follow-up reflow from fit_window must not falsely open Panel::Recover"
        );
        assert!(
            !reader.pending_source,
            "pending_source should be consumed once the follow-up reflow finishes"
        );
        assert!(
            reader.source.is_none(),
            "source passage should be opened and cleared after the follow-up reflow"
        );
    }

    #[test]
    fn nrev_140_001_newer_mark_overrides_inflight_source_load() {
        let temp = tempfile::tempdir().unwrap();
        let mut reader = open_text(
            temp.path(),
            "Alpha passage on the shore.

Beta passage in the hills.
",
        );

        let make_mark = |reader: &mut Reader, needle: &str, capture_id: &str| {
            let (block, anchor) = {
                let model = &reader.chapter.as_ref().unwrap().model;
                model
                    .blocks
                    .iter()
                    .enumerate()
                    .find_map(|(i, b)| match &b.kind {
                        grimoire_core::epub::BlockKind::Paragraph { runs } => {
                            let text: String = runs.iter().map(|r| r.text.as_str()).collect();
                            text.starts_with(needle).then(|| (i, b.anchor.clone()))
                        }
                        _ => None,
                    })
                    .unwrap()
            };
            reader.selection = Some(LogicalPosition {
                block_index: block,
                anchor: anchor.clone(),
                byte_offset: 0,
            });
            reader.caret = Some(LogicalPosition {
                block_index: block,
                anchor,
                byte_offset: needle.len() - 1,
            });
            let captured = reader.capture(true).unwrap();
            reader.clear_selection();
            capture::SavedMark {
                node: grimoire_brain::model::NodeId::Builtin(grimoire_brain::model::Builtin::Book),
                user_note: String::new(),
                reference: grimoire_brain::epub_reference::EpubSourceReference {
                    version: grimoire_brain::epub_reference::RECORD_VERSION,
                    target: grimoire_brain::epub_reference::EpubSourceTarget {
                        edition: reader.edition,
                        media_sha256: HASH.into(),
                    },
                    display: grimoire_brain::epub_reference::EpubSourceDisplay {
                        title: "Tide".into(),
                        credits: String::new(),
                        section: captured.section,
                        quote: captured.quote,
                    },
                    locator: captured.locator,
                    capture: capture_id.into(),
                },
            }
        };

        let mark_a = make_mark(&mut reader, "Alpha passage", "mark-a");
        let mark_b = make_mark(&mut reader, "Beta passage", "mark-b");

        // Case 1: two exact highlights queued before polling the worker.
        reader.marks = vec![mark_a.clone(), mark_b.clone()];
        let mut msg = String::new();
        reader.marks_key(KeyCode::Enter, 0, &mut msg);
        assert!(reader.loading.is_some());
        reader.marks_key(KeyCode::Enter, 1, &mut msg);
        assert!(reader.pending_source);
        settle(&mut reader);
        assert!(
            !matches!(reader.panel, Some(Panel::Recover)),
            "no recovery panel should open when second exact highlight replaces first"
        );
        assert_eq!(
            reader.capture(true).ok().and_then(|c| c.quote).as_deref(),
            Some("Beta passage"),
            "second highlight must be selected, not the superseded first highlight"
        );

        // Case 2: unresolved first locator superseded by an exact second highlight.
        let mut unresolved_a = mark_a;
        unresolved_a.reference.locator.start.block = 0;
        unresolved_a.reference.locator.start.grapheme = 0;
        unresolved_a.reference.locator.start.element = vec![99, 99];
        unresolved_a.reference.locator.start.cfi = None;
        unresolved_a.reference.locator.start.excerpt = "Nonexistent passage".into();
        unresolved_a.reference.locator.start.before.clear();
        unresolved_a.reference.locator.start.after.clear();
        if let Some(span) = &mut unresolved_a.reference.locator.span {
            span.exact_quote = "Nonexistent passage".into();
            span.end.block = 0;
            span.end.grapheme = 10;
            span.end.element = vec![99, 99];
            span.end.cfi = None;
            span.prefix.clear();
            span.suffix.clear();
        }
        reader.clear_selection();
        reader.marks = vec![unresolved_a, mark_b];
        reader.marks_key(KeyCode::Enter, 0, &mut msg);
        assert!(reader.loading.is_some());
        reader.marks_key(KeyCode::Enter, 1, &mut msg);
        assert!(reader.pending_source);
        settle(&mut reader);
        assert!(
            !matches!(reader.panel, Some(Panel::Recover)),
            "stale unresolved first locator must not open the recovery panel"
        );
        assert_eq!(
            reader.capture(true).ok().and_then(|c| c.quote).as_deref(),
            Some("Beta passage"),
            "second highlight must be selected after superseding an unresolved first locator"
        );
    }

    #[test]
    fn nrev_140_006_figure_description_and_caption_stay_distinct() {
        use grimoire_core::epub::layout::ChapterRows;
        use grimoire_core::epub::{BlockKind, parse_xhtml_chapter};
        use ratatui::{Terminal, backend::TestBackend};

        let xhtml = r#"<html><body><figure><img src="map.png" alt="Map"/><figcaption>Figure: Sea</figcaption></figure></body></html>"#;
        let model = parse_xhtml_chapter("ch1.xhtml", xhtml, false, &Default::default())
            .expect("parse chapter with figure");
        let check = || Ok(());
        let rows = ChapterRows::new(&model, 76, &check).unwrap();
        let total_rows = rows.len();
        let layout = rows.window(&model, 0, total_rows, &check).unwrap();

        let (desc_row, desc_line) = layout
            .lines
            .iter()
            .enumerate()
            .find(|(_, line)| line.plain_text() == "[Image: Map]")
            .expect("figure description line");
        let (cap_row, cap_line) = layout
            .lines
            .iter()
            .enumerate()
            .find(|(_, line)| line.plain_text() == "Figure: Sea")
            .expect("figure caption line");

        let block_index = desc_line.block_index;
        assert_eq!(cap_line.block_index, block_index);
        assert!(matches!(
            model.blocks[block_index].kind,
            BlockKind::Figure(_)
        ));

        let desc_cells: Vec<_> = desc_line
            .cells
            .iter()
            .filter(|cell| (8..=10).contains(&cell.byte_offset()))
            .collect();
        let cap_cells: Vec<_> = cap_line
            .cells
            .iter()
            .filter(|cell| (8..=10).contains(&cell.byte_offset()))
            .collect();
        assert_eq!(desc_cells.len(), 3, "expected 3 cells for Map");
        assert_eq!(cap_cells.len(), 3, "expected 3 cells for Sea");

        let desc_start = desc_line.logical_position(desc_cells[0]);
        let desc_end = desc_line.logical_position(desc_cells[2]);
        let cap_start = cap_line.logical_position(cap_cells[0]);
        let cap_end = cap_line.logical_position(cap_cells[2]);

        let desc_cell_xs: Vec<usize> = desc_cells.iter().map(|c| c.start_cell()).collect();
        let cap_cell_xs: Vec<usize> = cap_cells.iter().map(|c| c.start_cell()).collect();
        let measure = layout.measure;

        let temp = tempfile::tempdir().unwrap();
        let mut reader = open_text(temp.path(), "Placeholder.");
        let chapter = Chapter {
            model: Arc::new(model),
            layout,
            heading: None,
            note: false,
            total_rows,
        };
        let theme = crate::theme::default_theme();

        // 1. Selecting description "Map" highlights only "Map", never "Sea".
        reader.selection = Some(desc_start.clone());
        reader.caret = Some(desc_end.clone());
        reader.top = 0;
        let mut terminal = Terminal::new(TestBackend::new(76, 4)).unwrap();
        terminal
            .draw(|frame| reader.draw_text(frame, frame.area(), &theme, &chapter))
            .unwrap();
        let buf = terminal.backend().buffer();
        let gutter = (76u16.saturating_sub(to_u16(measure))) / 2;
        for start_cell in &desc_cell_xs {
            let x = gutter + to_u16(*start_cell);
            assert_eq!(
                buf[(x, to_u16(desc_row))].bg,
                theme.sel,
                "Map cell must be highlighted"
            );
        }
        for start_cell in &cap_cell_xs {
            let x = gutter + to_u16(*start_cell);
            assert_ne!(
                buf[(x, to_u16(cap_row))].bg,
                theme.sel,
                "Sea cell must not be highlighted"
            );
        }

        // 2. Capture, save, and reopen description mark -> "Map".
        let (desc_loc, desc_quote) =
            capture::capture_span(&chapter.model, &desc_start, &desc_end).unwrap();
        assert_eq!(desc_quote, "Map");
        assert_eq!(desc_loc.span.as_ref().unwrap().prefix, "[Image: ");
        assert_eq!(desc_loc.span.as_ref().unwrap().suffix, "]");
        assert_eq!(
            capture::resolve(&chapter.model, &desc_loc),
            capture::Resolution::Exact {
                start: desc_start.clone(),
                end: Some(desc_end.clone()),
            }
        );
        assert_eq!(
            capture::place_mark(&chapter.model, &desc_loc),
            capture::MarkPlace::Shown(
                capture::point(&chapter.model, &desc_start),
                capture::point(&chapter.model, &desc_end),
            )
        );

        // 3. Repeat for caption "Sea".
        let (cap_loc, cap_quote) =
            capture::capture_span(&chapter.model, &cap_start, &cap_end).unwrap();
        assert_eq!(cap_quote, "Sea");
        assert_eq!(cap_loc.span.as_ref().unwrap().prefix, "Figure: ");
        assert_eq!(cap_loc.span.as_ref().unwrap().suffix, "");
        assert_eq!(
            capture::resolve(&chapter.model, &cap_loc),
            capture::Resolution::Exact {
                start: cap_start.clone(),
                end: Some(cap_end.clone()),
            }
        );
        assert_eq!(
            capture::place_mark(&chapter.model, &cap_loc),
            capture::MarkPlace::Shown(
                capture::point(&chapter.model, &cap_start),
                capture::point(&chapter.model, &cap_end),
            )
        );

        // 4. Cross-slice span (description -> caption) is refused explicitly.
        assert!(
            capture::capture_span(&chapter.model, &desc_start, &cap_end).is_err(),
            "cross-slice selection between description and caption must be refused"
        );
    }
}
