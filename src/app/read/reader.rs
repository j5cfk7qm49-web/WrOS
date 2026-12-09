//! The EPUB reading view. Its worker owns the open archive and never touches the UI.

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

mod pictures;
mod state;
mod worker;

const HISTORY: usize = 16;
const SAVE_DELAY: Duration = Duration::from_millis(450);
const SAVE_RETRY: Duration = Duration::from_secs(10);

pub(super) struct Reader {
    edition: EditionKey,
    worker: Worker,
    info: Option<Info>,
    chapter: Option<Chapter>,
    index: usize,
    loading: Option<(Target, Landing)>,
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
    /// Where Shift-B was pressed, kept while the name box is open.
    draft: Option<Place>,
    open_reference: Option<String>,
    pictures: pictures::Pictures,
}

struct Chapter {
    model: ChapterStream,
    layout: ChapterLayout,
    heading: Option<String>,
    note: bool,
}

#[derive(Clone)]
struct Target {
    index: usize,
    fragment: Option<String>,
}

struct ContentsRow {
    label: String,
    target: Target,
}

enum Landing {
    Start,
    Last(Place),
    Bookmark(Place),
    Back(Option<Place>),
    Hit(Hit),
    Link,
}

enum Panel {
    Contents(usize),
    Search(Editor, usize),
    Bookmarks(usize),
    Label(Editor, Option<usize>),
    Remove(usize),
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
            draft: None,
            open_reference: None,
            pictures: pictures::Pictures::default(),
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
        let chapter = self.chapter.as_ref()?;
        let a = self.selection.as_ref()?;
        let b = self.caret.as_ref()?;
        let (start, end) = if position_order(a) <= position_order(b) {
            (a.clone(), b.clone())
        } else {
            (b.clone(), a.clone())
        };
        Some((&info.package, &chapter.model, self.index, start, end))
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
                target: Target {
                    index,
                    fragment: None,
                },
            })
            .collect()
    }

    fn section(&self, index: usize) -> String {
        if let Some(row) = self
            .info
            .as_ref()
            .and_then(|book| book.contents.iter().find(|row| row.target.index == index))
        {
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
        let mut matches = self
            .info
            .as_ref()?
            .paths
            .iter()
            .enumerate()
            .filter(|(_, path)| *path == href);
        let (index, _) = matches.next()?;
        matches.next().is_none().then_some(index)
    }

    fn load(&mut self, target: Target, landing: Landing) -> bool {
        self.load_inner(target, landing, false)
    }

    fn load_inner(&mut self, target: Target, landing: Landing, preserve_selection: bool) -> bool {
        self.pictures.cancel();
        if self.loading.is_some() || !self.worker.load(target.clone(), self.width) {
            return false;
        }
        self.save_place();
        self.flush_if_dirty();
        self.loading = Some((target, landing));
        self.link = None;
        if !preserve_selection {
            self.chapter = None;
            self.caret = None;
            self.selection = None;
            self.top = 0;
        }
        self.error = None;
        true
    }

    fn initial_chapter(&mut self) {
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
                    if let Some((target, landing)) = self.loading.take() {
                        self.index = target.index;
                        self.open_reference = target.fragment.clone();
                        match result {
                            Ok(chapter) => notice = self.show_chapter(*chapter, target, landing),
                            Err(error) => {
                                self.chapter = None;
                                self.caret = None;
                                self.selection = None;
                                self.error = Some(error.to_string());
                            }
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
        if self.dirty.is_some_and(|when| when.elapsed() >= SAVE_DELAY) {
            notice = self.flush_if_dirty().or(notice);
        }
        notice
    }

    fn show_chapter(
        &mut self,
        chapter: Chapter,
        target: Target,
        landing: Landing,
    ) -> Option<String> {
        let (line, notice) = match landing {
            Landing::Start => (0, None),
            Landing::Last(place) | Landing::Bookmark(place) => {
                let line = place
                    .resolve(&chapter.model)
                    .and_then(|pos| chapter.layout.line_for_position(&pos));
                (
                    line.unwrap_or(0),
                    line.is_none().then(|| {
                        "Could not find that place. Open Contents or move to the passage again."
                            .to_owned()
                    }),
                )
            }
            Landing::Back(place) => {
                let line = place
                    .and_then(|place| place.resolve(&chapter.model))
                    .and_then(|pos| chapter.layout.line_for_position(&pos))
                    .unwrap_or(0);
                (line, None)
            }
            Landing::Link => {
                let line = target
                    .fragment
                    .as_deref()
                    .map_or(Some(0), |id| jump_line(&chapter, id));
                (
                    line.unwrap_or(0),
                    line.is_none()
                        .then(|| "That link target is missing or ambiguous.".to_owned()),
                )
            }
            Landing::Hit(hit) => {
                let line = chapter.model.blocks.get(hit.block).and_then(|block| {
                    chapter.layout.line_for_position(&LogicalPosition {
                        block_index: hit.block,
                        anchor: block.anchor.clone(),
                        byte_offset: hit.range.start,
                    })
                });
                (line.unwrap_or(0), None)
            }
        };
        self.chapter = Some(chapter);
        self.pictures.new_chapter();
        self.top = line;
        self.save_place();
        notice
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
            self.dirty = Some(Instant::now());
        }
    }

    fn flush_if_dirty(&mut self) -> Option<String> {
        self.dirty?;
        if self.chapter.as_ref().is_some_and(|chapter| !chapter.note)
            && let Some(place) = self.place()
        {
            self.record.last = Some(place);
        }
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

    fn jump(&mut self, target: Target) {
        let place = self.place();
        let origin = Target {
            index: self.index,
            fragment: self.open_reference.clone(),
        };
        if self.load(target, Landing::Link) {
            if self.history.len() == HISTORY {
                self.history.remove(0);
            }
            self.history.push((origin, place));
        }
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

    fn visible_links(&self) -> Vec<LinkTarget> {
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

    pub(super) fn scroll(&mut self, down: bool, page: bool) {
        // The wheel must not move the chapter behind an open panel or name box.
        if self.panel.is_some() {
            return;
        }
        if let Some(chapter) = &self.chapter {
            let step = if page {
                self.rows.saturating_sub(1).max(1)
            } else {
                1
            };
            self.top = if down {
                (self.top + step).min(chapter.layout.lines.len().saturating_sub(1))
            } else {
                self.top.saturating_sub(step)
            };
            self.link = None;
            self.save_place();
        }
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
        if self.panel.is_some() {
            self.panel_key(key.code, msg);
            return false;
        }
        if self.caret.is_some() && self.selection_key(key) {
            return false;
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
                            fragment: link.fragment,
                        });
                    } else {
                        *msg = "That link does not lead to a chapter in this book.".into();
                    }
                }
            }
            KeyCode::Char('n') => self.next_hit(true),
            KeyCode::Char('N') => self.next_hit(false),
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
        if let Some(Panel::Contents(selected)) = self.panel {
            let items = self.contents();
            if key == KeyCode::Enter {
                if let Some(row) = items.get(selected) {
                    self.jump(row.target.clone());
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
            self.caret = None;
            self.selection = None;
            return true;
        }
        if !matches!(
            key.code,
            KeyCode::Left | KeyCode::Right | KeyCode::Up | KeyCode::Down
        ) {
            return false;
        }
        let (Some(chapter), Some(caret)) = (&self.chapter, &self.caret) else {
            return false;
        };
        let layout = &chapter.layout;
        let Some((line, col)) = layout.cell_for_position(caret) else {
            return true;
        };
        let order = position_order(caret);
        let next = match key.code {
            KeyCode::Up => layout.lines[..line]
                .iter()
                .rev()
                .find(|row| !row.cells.is_empty())
                .and_then(|row| row.cells.iter().min_by_key(|c| c.start_cell.abs_diff(col))),
            KeyCode::Down => layout.lines[line + 1..]
                .iter()
                .find(|row| !row.cells.is_empty())
                .and_then(|row| row.cells.iter().min_by_key(|c| c.start_cell.abs_diff(col))),
            KeyCode::Left => layout
                .lines
                .iter()
                .take(line + 1)
                .rev()
                .flat_map(|row| &row.cells)
                .filter(|cell| position_order(&cell.logical) < order)
                .max_by_key(|cell| position_order(&cell.logical)),
            _ => layout
                .lines
                .iter()
                .skip(line)
                .flat_map(|row| &row.cells)
                .filter(|cell| position_order(&cell.logical) > order)
                .min_by_key(|cell| position_order(&cell.logical)),
        };
        if let Some(next) = next {
            if key.modifiers.contains(KeyModifiers::SHIFT) {
                self.selection.get_or_insert_with(|| caret.clone());
            } else {
                self.selection = None;
            }
            self.caret = Some(next.logical.clone());
            if let Some(line) = layout.line_for_position(&next.logical) {
                if line < self.top {
                    self.top = line;
                }
                if line >= self.top + self.rows {
                    self.top = line + 1 - self.rows;
                }
            }
            self.save_place();
        }
        true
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
        self.width = reading_measure(usize::from(area.width.saturating_sub(2)));
        if self
            .chapter
            .as_ref()
            .is_some_and(|ch| ch.layout.measure != self.width)
        {
            let place = self.place();
            self.load_inner(
                Target {
                    index: self.index,
                    fragment: self.open_reference.clone(),
                },
                Landing::Back(place),
                true,
            );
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
        if let (Some(layer), Some(chapter)) = (pictures, &mut self.chapter) {
            self.pictures.frame(
                chapter,
                &mut self.top,
                body,
                layer,
                (visible && self.panel.is_none() && self.loading.is_none()).then_some(&self.worker),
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
            let line = format!(
                "{} · Section {} of {}",
                self.section(self.index),
                self.index + 1,
                info.paths.len()
            );
            frame.render_widget(
                Paragraph::new(line).style(Style::default().fg(theme.dim)),
                status,
            );
        }
        let hint = if self.chapter.as_ref().is_some_and(|c| c.note) {
            "↑↓ Scroll · Backspace or Esc Return from note"
        } else if self.selection.is_some() {
            "Arrows Move caret · Shift+arrows Select · q Quote into draft · Esc Clear selection"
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
                let (a, b) = (position_order(a), position_order(b));
                a.min(b)..a.max(b)
            });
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
            for cell in &line.cells {
                let pos = position_order(&cell.logical);
                if self
                    .caret
                    .as_ref()
                    .is_some_and(|caret| position_order(caret) == pos)
                    || selection.as_ref().is_some_and(|range| range.contains(&pos))
                {
                    let x = start.saturating_add(to_u16(cell.start_cell));
                    if x < body.right() {
                        buf.set_style(
                            Rect::new(x, y, to_u16(cell.cell_width).min(body.right() - x), 1),
                            Style::default().bg(theme.sel),
                        );
                    }
                }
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

fn jump_line(chapter: &Chapter, id: &str) -> Option<usize> {
    if chapter.note {
        return Some(0);
    }
    let anchor = chapter.model.ids.get(id)?;
    chapter.layout.lines.iter().position(|line| {
        line.anchor.element_path >= anchor.element_path
            || line
                .cells
                .iter()
                .any(|cell| cell.logical.anchor.element_path >= anchor.element_path)
    })
}

fn position_order(position: &LogicalPosition) -> (usize, usize) {
    (position.block_index, position.byte_offset)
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
        let project = temp.join("draft");
        let chapter = project.join("manuscript/01-Part/01-Chapter");
        std::fs::create_dir_all(&chapter).unwrap();
        std::fs::write(project.join("novel.toml"), "title = \"Tide\"").unwrap();
        let text: String = (1..=80)
            .map(|n| format!("Paragraph number {n} of the tide.\n\n"))
            .collect();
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
        // Move to the chapter with the long text.
        reader.step_chapter(true);
        settle(&mut reader);
        reader
    }

    fn settle(reader: &mut Reader) {
        for _ in 0..500 {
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
    fn a_section_step_that_cannot_start_keeps_the_way_back_from_a_note() {
        let temp = tempfile::tempdir().unwrap();
        let mut reader = open(temp.path());
        let target = Target {
            index: reader.index,
            fragment: None,
        };
        reader.history.push((target.clone(), None));
        reader.loading = Some((target, Landing::Start));
        reader.step_chapter(true);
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
}
