//! The Today outline on the writing desk.

#![warn(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap
)]

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::Context;
use chrono::{Local, NaiveDate};
use grimoire_brain::bounded_store::{OutlineRow, PagedBrain};
use grimoire_brain::graph::items::PlacementId;
use grimoire_brain::library::{EditionKey, MediaKind};
use grimoire_brain::model::{NodeId, Place};
use grimoire_brain::pdf_reference::{ParsedNote, parse_note_body};
use grimoire_brain::review::looks_like_card;
use grimoire_brain::schema::SavedQuery;
use grimoire_core::editor::Editor;
use grimoire_core::sync::Fingerprint;
use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::Line;
use ratatui::widgets::{Block, Paragraph};

use super::{App, Overlay, read::ReadDesk, study::StudyDesk};
use crate::geometry::to_u16;
use crate::theme::Theme;

mod cards;
pub(super) mod commands;
mod connections;
mod export_bundle;
mod export_markdown;
mod inspector;
mod placements;
mod query_editor;
mod schema;
use commands::Command;
pub use connections::ConnectionAction;
pub(crate) use export_bundle::draw_export_wros_library;
pub use placements::OutlineAction;
use placements::{Confirm, DraftSeen, DraftWarning, Placing};

const PAGE_SIZE: u16 = 32;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DeskView {
    #[default]
    Write,
    Read,
    Outline,
    Study,
    /// The scene F11 opens, in a tile of its own.
    Second,
    Help,
    Tutorial,
    Music,
    Pins,
}

impl DeskView {
    pub const ALL: [Self; 9] = [
        Self::Write,
        Self::Read,
        Self::Outline,
        Self::Study,
        Self::Second,
        Self::Help,
        Self::Tutorial,
        Self::Music,
        Self::Pins,
    ];
    /// The four with a tile on the bar and a key, always.
    pub const MAIN: [Self; 4] = [Self::Write, Self::Read, Self::Outline, Self::Study];

    /// Does it edit the project's scenes?
    pub(crate) fn writes(self) -> bool {
        matches!(self, Self::Write | Self::Second)
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Write => "Write",
            Self::Read => "read",
            Self::Outline => "Outline",
            Self::Study => "Study",
            Self::Second => "Second editor",
            Self::Help => "Help",
            Self::Tutorial => "Tutorial",
            Self::Music => "Music",
            Self::Pins => "Pins",
        }
    }

    pub fn from_shortcut(c: char) -> Option<Self> {
        let index = c.to_digit(10)?.checked_sub(1)?;
        Self::MAIN.get(index as usize).copied()
    }
}

/// When a note was last saved in each library before WrOS first opened it. It is kept for as long as
/// WrOS runs: opening the library again, or switching projects, must not count this session's saves.
fn first_saved()
-> std::sync::MutexGuard<'static, std::collections::HashMap<PathBuf, Option<std::time::SystemTime>>>
{
    use std::sync::{LazyLock, Mutex, PoisonError};
    static FIRST: LazyLock<
        Mutex<std::collections::HashMap<PathBuf, Option<std::time::SystemTime>>>,
    > = LazyLock::new(Mutex::default);
    FIRST.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Default)]
pub struct CommonplaceDesk {
    pub(super) store: Option<PagedBrain>,
    pub(super) read: ReadDesk,
    pub(super) study: StudyDesk,
    outline: Option<Outline>,
    other_outline: Option<Outline>,
    active_side: bool,
    pub(crate) side_visible: bool,
    pub(crate) side_area: Rect,
    pub(crate) backup_observed: Option<(String, std::time::Instant)>,
    pub(crate) backup_attempted: Option<std::time::Instant>,
    pub(crate) checkpoint_failed: Option<std::time::Instant>,
    pub(crate) last_input: Option<std::time::Instant>,
    #[cfg(test)]
    pub(crate) fail_checkpoint: bool,
    paths: Option<(PathBuf, PathBuf)>,
    note_hits: Vec<(Rect, usize)>,
    /// A message from the last Outline action for the status line.
    notice: Option<String>,
    bundle_export_job: Option<export_bundle::BundleExportJob>,
    #[cfg(test)]
    bundle_copies_dir_override: Option<PathBuf>,
    markdown_export: Option<export_markdown::MarkdownExportState>,
}

struct Outline {
    /// Which one this is, of all that were opened.
    number: u64,
    date: NaiveDate,
    /// Of the list, or of what lies over it.
    width: u16,
    location: Location,
    ancestors: Vec<Location>,
    rows: Vec<OutlineRow>,
    /// The placement each row is shown through. Search results and
    /// Unfiled rows have none, so they offer no placement actions.
    placements: Vec<Option<PlacementId>>,
    has_more: bool,
    backlinks: Option<u64>,
    draft: Option<Draft>,
    card_draft: Option<cards::CardDraftBox>,
    prompt: Option<Prompt>,
    /// The details beside the list.
    inspector: inspector::Inspector,
    details: Option<Vec<String>>,
    /// The note the details show, and which page of its routes.
    details_node: Option<NodeId>,
    details_page: u64,
    details_has_more: bool,
    details_scroll: usize,
    /// The routes `i` listed on the current page, which `1` to `9` open.
    routes: Vec<Vec<grimoire_brain::bounded_store::RouteStep>>,
    confirm: Option<Confirm>,
    placing: Option<Placing>,
    /// The last placement command, which Ctrl-Z undoes.
    last_change: Option<(grimoire_brain::graph::OperationId, String)>,
    /// Connections, types and fields, conflicts or a query, over the list.
    panel: Option<connections::Panel>,
    /// The last change made in Connections, which Ctrl-Z there undoes.
    last_connection: Option<connections::LastConnection>,
    /// A query's words, kept when a result is opened.
    last_query: Option<String>,
    #[cfg(target_os = "linux")]
    pdf_edit: Option<super::read::pdf::capture::CaptureForm>,
    #[cfg(target_os = "linux")]
    epub_edit: Option<super::read::epub_capture::EpubEdit>,
}

#[derive(Clone)]
struct Location {
    parent: Option<NodeId>,
    title: String,
    offset: u32,
    selected: usize,
    query: Option<SavedQuery>,
    create_tag: Option<NodeId>,
    /// The placement this page was opened through, for its route.
    via: Option<PlacementId>,
    unfiled: bool,
}

/// Close what is open in `slot` once `keep` has its unsaved words. False if it has to stay.
pub(super) fn put_away<T>(
    slot: &mut Option<T>,
    unsaved: impl Fn(&T) -> Option<String>,
    keep: &mut impl FnMut(Option<String>) -> bool,
) -> bool {
    let kept = keep(slot.as_ref().and_then(unsaved));
    if kept {
        *slot = None;
    }
    kept
}

/// Where a note can be open: the part of the desk, and which of its places. An outline keeps its
/// own number when the two panes change sides.
type NotePlace = (u64, u8);

/// What's kept of an open note while the laptop sleeps.
pub(super) struct NoteCopy {
    at: NotePlace,
    words: String,
    file: std::path::PathBuf,
}

/// Every place a note can be open in, each with its words that aren't saved. Where `done` says
/// true, the note is closed.
fn each_note(
    review: &mut super::review_notes::Review,
    desk: &mut CommonplaceDesk,
    drafts: bool,
    done: &mut impl FnMut(NotePlace, Option<String>) -> bool,
) -> bool {
    fn part(
        part: u64,
        done: &mut impl FnMut(NotePlace, Option<String>) -> bool,
    ) -> impl FnMut(Option<String>) -> bool {
        let mut place = 0;
        move |words| {
            place += 1;
            done((part, place), words)
        }
    }
    let mut safe = review.put_away(&mut part(0, done));
    safe &= desk.study.put_away(&mut part(1, done));
    #[cfg(target_os = "linux")]
    {
        safe &= desk.read.put_away_notes(&mut part(2, done));
    }
    let panes = [&mut desk.outline, &mut desk.other_outline];
    for outline in panes.into_iter().flatten() {
        safe &= outline.put_away_notes(drafts, &mut part(outline.number, done));
    }
    safe
}

struct Prompt {
    command: Command,
    editor: Editor,
}
struct Draft {
    node: Option<NodeId>,
    editor: Editor,
    work_links: Vec<(String, NodeId)>,
    /// Where the draft was started: the placement it edits, or for a new
    /// note its parent and the sibling it goes after. Focus changes and
    /// graph changes leave these alone.
    placement: Option<PlacementId>,
    parent: Option<NodeId>,
    after: Option<PlacementId>,
    /// Started from search results: goes after `after_row`, as before.
    from_search: bool,
    after_row: Option<NodeId>,
    /// New child…: the end of the parent's children when saved.
    append: bool,
    create_tag: Option<NodeId>,
    /// The words the draft started from.
    base: Option<String>,
    /// What changed since, shown before writing.
    warning: Option<DraftWarning>,
    /// The library state that warning was about.
    seen: Option<DraftSeen>,
    label: Option<String>,
}

impl Draft {
    fn blank(editor: Editor) -> Self {
        Self {
            node: None,
            editor,
            work_links: Vec::new(),
            placement: None,
            parent: None,
            after: None,
            from_search: false,
            after_row: None,
            append: false,
            create_tag: None,
            base: None,
            warning: None,
            seen: None,
            label: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OutlineReferenceTarget {
    node: Option<NodeId>,
    side: bool,
    position: (usize, usize),
    revision: Fingerprint,
}

impl Location {
    fn new(parent: Option<NodeId>, title: String) -> Self {
        Self {
            parent,
            title,
            offset: 0,
            selected: 0,
            query: None,
            create_tag: None,
            via: None,
            unfiled: false,
        }
    }

    fn today(date: NaiveDate) -> Self {
        let mut location = Self::new(Some(NodeId::Today(date)), "Today".into());
        location.via = Some(PlacementId::Legacy(NodeId::Today(date)));
        location
    }

    /// A list of a parent's children, where placement actions apply.
    fn is_outline(&self) -> bool {
        self.query.is_none() && !self.unfiled
    }
}

pub(crate) fn default_commonplace_path() -> PathBuf {
    crate::home().join("Documents/Commonplace")
}

pub(crate) fn migrate_commonplace(path: &Path) -> anyhow::Result<()> {
    move_legacy_folder(&path.with_file_name("Brain"), path)
}

fn path_is_missing(path: &Path) -> std::io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(false),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(true),
        Err(error) => Err(error),
    }
}

fn move_legacy_folder(old: &Path, new: &Path) -> anyhow::Result<()> {
    if !path_is_missing(new)? {
        return Ok(());
    }
    match fs::metadata(old) {
        Ok(info) if info.is_dir() => {}
        Ok(_) => return Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    }
    // If another opener already moved the folder, use its destination.
    if let Err(error) = grimoire_core::book_copy::rename_new(old, new)
        && path_is_missing(new)?
    {
        return Err(error);
    }
    Ok(())
}

impl CommonplaceDesk {
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn clear_pdf_for_test(&mut self) {
        self.read.pdf.clear();
    }

    #[cfg(test)]
    pub(crate) fn store_for_test(&mut self) -> &mut PagedBrain {
        self.open_store()
            .unwrap_or_else(|error| panic!("open test Brain store: {error}"))
    }

    pub(super) fn bundle_copies_dir(&self) -> PathBuf {
        #[cfg(test)]
        if let Some(dir) = &self.bundle_copies_dir_override {
            return dir.clone();
        }
        crate::home().join("Documents/Copies")
    }

    #[cfg(test)]
    pub(crate) fn set_bundle_copies_dir_for_test(&mut self, dir: PathBuf) {
        self.bundle_copies_dir_override = Some(dir);
    }

    pub(crate) fn commonplace_path(&self) -> PathBuf {
        self.paths
            .as_ref()
            .map(|(store, _)| store.clone())
            .unwrap_or_else(default_commonplace_path)
    }

    /// Where the places in books are kept.
    pub(super) fn reading_data(&self) -> PathBuf {
        #[cfg(all(test, target_os = "linux"))]
        if let Some(data) = self.read.test_data() {
            return data;
        }
        grimoire_core::paths::data_dir()
    }

    pub(super) fn store_exists(&self) -> bool {
        let path = self.commonplace_path();
        path.join("store").is_dir()
            || (path_is_missing(&path).unwrap_or(false)
                && path.with_file_name("Brain").join("store").is_dir())
    }

    pub(super) fn backed_up_version(&self) -> Option<String> {
        self.store.as_ref().and_then(PagedBrain::version_id)
    }

    /// Gather the edits saved one file at a time into a checkpoint, once `edits` of them wait.
    /// A failure leaves every saved file in place and opens the library again from them.
    pub(super) fn idle_checkpoint(&mut self, edits: usize) -> anyhow::Result<bool> {
        #[cfg(test)]
        if self.fail_checkpoint {
            anyhow::bail!("no room");
        }
        let Some(store) = self
            .store
            .as_mut()
            .filter(|store| store.checkpoint_due(edits))
        else {
            return Ok(false);
        };
        let done = store.idle_checkpoint();
        // In a library that had no saves before, this is when the first one's time is taken. It has
        // to outlive the store too.
        let first = store.saved_before();
        first_saved()
            .entry(self.commonplace_path())
            .and_modify(|known| *known = known.or(first));
        match done {
            Ok(taken) => Ok(taken),
            Err(error) => {
                self.reopen_failed_store();
                self.open_store()?;
                Err(anyhow::Error::msg(error))
            }
        }
    }

    /// An export holds the library's files still for a while, and a checkpoint would wait for it.
    pub(super) fn is_exporting(&self) -> bool {
        self.bundle_export_job.is_some() || self.is_markdown_export_running()
    }

    fn box_open(&self) -> bool {
        self.outline.as_ref().is_some_and(|outline| {
            outline.prompt.is_some() || outline.panel.is_some() || outline.confirm.is_some()
        })
    }

    /// Close what is only being asked. A note or card being written stays.
    fn close_boxes(&mut self) {
        if let Some(outline) = &mut self.outline {
            outline.prompt = None;
            outline.panel = None;
            outline.confirm = None;
        }
    }

    #[cfg(test)]
    pub(crate) fn prompt_for_test(&self) -> Option<String> {
        let prompt = self.outline.as_ref()?.prompt.as_ref()?;
        Some(prompt.editor.text())
    }

    #[cfg(test)]
    pub(crate) fn draft_for_test(&self) -> Option<String> {
        let draft = self.outline.as_ref()?.draft.as_ref()?;
        Some(draft.editor.text())
    }

    #[cfg(test)]
    pub(crate) fn asking_for_test(&self) -> bool {
        self.study.has_input() || self.read.has_input()
    }

    #[cfg(test)]
    pub(crate) fn is_open_for_test(&self) -> bool {
        self.store.is_some()
    }

    /// Open the library again after a failed checkpoint that couldn't.
    pub(super) fn reopen_store(&mut self) -> anyhow::Result<()> {
        self.open_store().map(|_| ())
    }

    #[cfg(test)]
    pub(crate) fn close_store_for_test(&mut self) {
        self.store = None;
    }

    #[cfg(test)]
    pub(crate) fn new_session_for_test(&mut self) {
        self.store = None;
        first_saved().remove(&self.commonplace_path());
    }

    pub(super) fn next_copy_error(&self) -> Option<String> {
        self.store.as_ref().and_then(PagedBrain::readable_error)
    }

    pub(crate) fn is_markdown_export_running(&self) -> bool {
        self.markdown_export
            .as_ref()
            .is_some_and(export_markdown::MarkdownExportState::is_running)
    }

    pub(crate) fn select_side(&mut self, active: bool) {
        if self.active_side != active {
            std::mem::swap(&mut self.outline, &mut self.other_outline);
            self.active_side = active;
        }
    }

    #[cfg(target_os = "linux")]
    pub(super) fn has_pending_source_edit(&self) -> bool {
        let open = |outline: &Outline| outline.pdf_edit.is_some() || outline.epub_edit.is_some();
        self.outline.as_ref().is_some_and(open) || self.other_outline.as_ref().is_some_and(open)
    }

    #[cfg(not(target_os = "linux"))]
    pub(super) fn has_pending_source_edit(&self) -> bool {
        false
    }

    pub(super) fn close_project_pane(&mut self) {
        if self.has_pending_source_edit() {
            self.notice = Some("Finish or cancel the open source note edit first.".into());
            return;
        }
        self.select_side(false);
        self.other_outline = None;
        self.side_visible = false;
        self.side_area = Rect::default();
    }

    #[cfg(test)]
    pub(crate) fn set_study_clock(&mut self, clock: Option<chrono::DateTime<chrono::Local>>) {
        self.study.clock = clock;
    }

    #[cfg(test)]
    pub(crate) fn set_paths(&mut self, store: PathBuf, cache: PathBuf) {
        self.paths = Some((store, cache));
    }

    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn set_epub_data_dir(&mut self, data: PathBuf) {
        self.read.set_epub_data_dir(data);
    }

    /// A placement write that failed partway leaves the open library
    /// refusing writes until it is reopened. Let it go, so the next action
    /// opens it again from what is on disk.
    pub(crate) fn reopen_failed_store(&mut self) {
        if self.store.as_ref().is_some_and(PagedBrain::needs_reopen) {
            self.store = None;
        }
    }

    /// Nothing was written in it yet: at most empty days are there.
    pub(super) fn has_nothing(&mut self) -> bool {
        let writing = |o: &Outline| o.draft.is_some() || o.card_draft.is_some();
        let writing = [&self.outline, &self.other_outline]
            .into_iter()
            .any(|o| o.as_ref().is_some_and(writing));
        let Ok(store) = self.open_store() else {
            return false;
        };
        let works = store.library_works_with_count(&Default::default(), 0, 1);
        let rows = store.children(None, 0, 120);
        let bare = |row: &OutlineRow| {
            !matches!(row.id, NodeId::Note(_)) && !row.has_children && row.body.trim().is_empty()
        };
        !writing
            && works.is_ok_and(|(_, n)| n == 0)
            && rows.is_ok_and(|rows| rows.len() < 120 && rows.iter().all(bare))
    }

    /// Let go of the library, so that another can take its place.
    pub(super) fn let_go(&mut self) {
        self.store = None;
        self.outline = None;
        self.other_outline = None;
        self.active_side = false;
        self.side_visible = false;
        self.side_area = Rect::default();
        first_saved().remove(&self.commonplace_path());
    }

    pub(crate) fn open_store(&mut self) -> anyhow::Result<&mut PagedBrain> {
        if self.store.is_none() {
            let path = self.commonplace_path();
            let cache = self
                .paths
                .as_ref()
                .map(|(_, cache)| cache.clone())
                .unwrap_or_else(|| {
                    std::env::var_os("XDG_CACHE_HOME")
                        .filter(|path| !path.is_empty())
                        .map(PathBuf::from)
                        .filter(|path| path.is_absolute())
                        .unwrap_or_else(|| crate::home().join(".cache"))
                        .join("grimoire/commonplace")
                });
            migrate_commonplace(&path)?;
            move_legacy_folder(&cache.with_file_name("brain"), &cache)?;
            let mut store = PagedBrain::open_library(&path, &cache).map_err(anyhow::Error::msg)?;
            let first = *first_saved()
                .entry(path)
                .or_insert_with(|| store.saved_before());
            store.keep_saved_before(first);
            self.store = Some(store);
        }
        self.store.as_mut().context("Commonplace store unavailable")
    }

    /// The Shift-E form for an EPUB note, kept with Outline. `None` when
    /// Outline is not open.
    #[cfg(target_os = "linux")]
    pub(super) fn epub_edit(&mut self) -> Option<&mut Option<super::read::epub_capture::EpubEdit>> {
        self.outline.as_mut().map(|outline| &mut outline.epub_edit)
    }

    #[cfg(target_os = "linux")]
    pub(super) fn epub_edit_open(&self) -> bool {
        self.outline
            .as_ref()
            .is_some_and(|outline| outline.epub_edit.is_some())
    }

    pub(super) fn markdown_export_modal_open(&self) -> bool {
        self.markdown_export
            .as_ref()
            .is_some_and(export_markdown::MarkdownExportState::is_modal)
    }

    /// Load Outline's page again after a note changed, keeping its place.
    #[cfg(target_os = "linux")]
    pub(super) fn reload_outline(&mut self) -> anyhow::Result<()> {
        let store = self
            .store
            .as_mut()
            .context("Commonplace store unavailable")?;
        if let Some(outline) = &mut self.outline {
            let location = outline.location.clone();
            outline.load(store, location)?;
        }
        Ok(())
    }

    /// Show `node` selected among the notes that link to `work`, as Backlinks
    /// does. `false` when it is not among them.
    #[cfg(target_os = "linux")]
    pub(super) fn show_linked_note(
        &mut self,
        work: NodeId,
        title: &str,
        node: NodeId,
    ) -> anyhow::Result<bool> {
        let store = self
            .store
            .as_mut()
            .context("Commonplace store unavailable")?;
        let outline = self.outline.as_mut().context("Outline unavailable")?;
        outline.show_query(store, title, SavedQuery::LinksTo(work))?;
        loop {
            if let Some(index) = outline.rows.iter().position(|row| row.id == node) {
                outline.location.selected = index;
                return Ok(true);
            }
            if !outline.has_more {
                return Ok(false);
            }
            let mut next = outline.location.clone();
            next.offset = next.offset.saturating_add(u32::from(PAGE_SIZE));
            next.selected = 0;
            outline.load(store, next)?;
        }
    }

    fn refresh_study(&mut self) -> anyhow::Result<()> {
        self.open_store()?;
        self.study.refresh(
            self.store
                .as_mut()
                .context("Commonplace store unavailable")?,
        )
    }

    fn refresh_read(&mut self) -> anyhow::Result<()> {
        self.open_store()?;
        self.read.refresh(
            self.store
                .as_mut()
                .context("Commonplace store unavailable")?,
        )
    }

    fn open_today(&mut self, date: NaiveDate) -> anyhow::Result<bool> {
        if let Some(outline) = &mut self.outline
            && (outline.date == date
                || outline.draft.is_some()
                || outline.card_draft.is_some()
                || outline.has_source_edit())
        {
            if let Some(store) = &mut self.store {
                // Another pane may have changed the graph. A draft or a box
                // keeps its place; the list and a stale route catch up.
                if outline.draft.is_none()
                    && outline.card_draft.is_none()
                    && outline.prompt.is_none()
                    && outline.confirm.is_none()
                    && !outline.has_source_edit()
                {
                    self.notice = outline.revalidate(store)?;
                }
                outline.refresh_backlinks(store);
            }
            return Ok(false);
        }
        let store = self.open_store()?;
        let today = store.ensure_today(date).map_err(anyhow::Error::msg)?;
        let backlinks = store.backlink_count(today).ok();
        self.outline = Some(Outline::open(
            store,
            date,
            Location::today(date),
            backlinks,
        )?);
        Ok(true)
    }

    fn paste(&mut self, text: &str) {
        let Some(outline) = self.outline.as_mut() else {
            return;
        };
        #[cfg(target_os = "linux")]
        if let Some(edit) = &mut outline.pdf_edit {
            edit.paste(text);
            return;
        }
        #[cfg(target_os = "linux")]
        if let Some(edit) = &mut outline.epub_edit {
            edit.paste(text);
            return;
        }
        if let Some(card_draft) = &mut outline.card_draft {
            card_draft.paste(text);
            return;
        }
        let editor = if let Some(panel) = &mut outline.panel {
            let Some(editor) = panel.editor() else {
                return;
            };
            editor
        } else if let Some(prompt) = &mut outline.prompt {
            &mut prompt.editor
        } else if let Some(draft) = &mut outline.draft {
            &mut draft.editor
        } else {
            return;
        };
        let text: String = text
            .replace("\r\n", "\n")
            .chars()
            .filter_map(|c| match c {
                '\n' | '\r' | '\t' => Some(' '),
                c if c.is_control() => None,
                c => Some(c),
            })
            .collect();
        editor.insert_str(&text);
    }

    pub(super) fn edit_history(&mut self, redo: bool) {
        #[cfg(target_os = "linux")]
        if let Some(edit) = self
            .outline
            .as_mut()
            .and_then(|outline| outline.pdf_edit.as_mut())
        {
            let (editor, _) = edit.active_editor();
            if redo {
                editor.redo();
            } else {
                editor.undo();
            }
            return;
        }
        #[cfg(target_os = "linux")]
        if let Some(edit) = self
            .outline
            .as_mut()
            .and_then(|outline| outline.epub_edit.as_mut())
        {
            edit.edit_history(redo);
            return;
        }
        if let Some(editor) = self
            .outline
            .as_mut()
            .and_then(|outline| outline.panel.as_mut())
            .and_then(connections::Panel::editor)
        {
            if redo {
                editor.redo();
            } else {
                editor.undo();
            }
            return;
        }
        if let Some(card_draft) = self
            .outline
            .as_mut()
            .and_then(|outline| outline.card_draft.as_mut())
        {
            card_draft.edit_history(redo);
            return;
        }
        if !redo && let Some(notice) = self.undo_connection() {
            self.notice = Some(notice);
            return;
        }
        if self
            .outline
            .as_ref()
            .is_some_and(|outline| outline.panel.is_some())
        {
            return;
        }
        if let Some(editor) = self.outline.as_mut().and_then(|outline| {
            if let Some(prompt) = &mut outline.prompt {
                Some(&mut prompt.editor)
            } else {
                outline.draft.as_mut().map(|draft| &mut draft.editor)
            }
        }) {
            if redo {
                editor.redo();
            } else {
                editor.undo();
            }
        } else if !redo
            && self.outline.is_some()
            && {
                self.reopen_failed_store();
                self.store.is_some() || self.open_store().is_ok()
            }
            && let (Some(store), Some(outline)) = (&mut self.store, &mut self.outline)
        {
            // In the list, Undo takes back the last placement change.
            self.notice = Some(match outline.undo_change(store) {
                Ok(message) => message,
                Err(error) => format!("Could not undo · {error}"),
            });
        }
    }

    fn save(&mut self) -> anyhow::Result<bool> {
        self.reopen_failed_store();
        if self.store.is_none()
            && self
                .outline
                .as_ref()
                .is_some_and(|outline| outline.draft.is_some() || outline.card_draft.is_some())
        {
            // A failed save let the store go; open it again from disk.
            self.open_store()?;
        }
        #[cfg(target_os = "linux")]
        if self
            .outline
            .as_ref()
            .is_some_and(|outline| outline.pdf_edit.is_some() || outline.epub_edit.is_some())
        {
            self.notice = Some("Finish or cancel the open source note edit first.".into());
            return Ok(false);
        }
        let (Some(store), Some(outline)) = (&mut self.store, &mut self.outline) else {
            return Ok(false);
        };
        if let Some(card_draft) = &mut outline.card_draft {
            if card_draft.is_blank() {
                outline.card_draft = None;
                return Ok(false);
            }
            let date = outline.date;
            let (node, _) = match card_draft.save(store, date) {
                Ok(saved) => saved,
                Err(error) => {
                    // The draft stays open. A store that failed to write wants
                    // reopening, so the next try starts again from what's on disk.
                    self.store = None;
                    return Err(error);
                }
            };
            outline.card_draft = None;
            let location = outline.location.clone();
            outline.load(store, location)?;
            if let Some(index) = outline.rows.iter().position(|row| row.id == node) {
                outline.location.selected = index;
            }
            let _ = self.study.refresh(store);
            return Ok(true);
        }
        let Some(draft) = &mut outline.draft else {
            return Ok(false);
        };
        let body = draft.editor.text();
        let links = draft
            .work_links
            .iter()
            .filter_map(|(destination, work)| body.contains(destination).then_some(*work))
            .collect();
        let affects_study = looks_like_card(&body)
            || looks_like_card(&outline.location.title)
            || draft.node.is_some_and(|node| {
                outline
                    .rows
                    .iter()
                    .any(|row| row.id == node && looks_like_card(&row.body))
            });
        if draft.node.is_none() && body.trim().is_empty() {
            outline.draft = None;
            return Ok(false);
        }
        // A moved, changed or deleted target asks once before writing.
        // The second Enter writes only over the state the warning showed;
        // anything newer asks again, and a warning that no longer holds
        // writes the plain way.
        let (warning, seen) = placements::draft_warning(store, draft)?;
        match warning {
            Some(warning)
                if draft.warning != Some(warning) || draft.seen.as_ref() != Some(&seen) =>
            {
                draft.warning = Some(warning);
                draft.seen = Some(seen);
                self.notice = Some(warning.message().into());
                return Ok(false);
            }
            Some(_) => {}
            None => {
                draft.warning = None;
                draft.seen = None;
            }
        }
        let here = !draft.append && draft.parent == outline.location.parent;
        let saved_placement = draft.placement;
        let node = match placements::write_draft(store, draft, &body, links, outline.date) {
            Ok(node) => node,
            Err(error) => {
                // The draft stays open. A store that failed to write wants
                // reopening, so the next try starts again from what's on disk.
                self.store = None;
                return Err(error);
            }
        };
        outline.draft = None;
        let location = outline.location.clone();
        outline.load(store, location)?;
        self.notice = outline.revalidate(store)?;
        if let Some(index) = saved_placement
            .and_then(|placement| {
                outline
                    .placements
                    .iter()
                    .position(|p| *p == Some(placement))
            })
            .or_else(|| outline.rows.iter().position(|row| row.id == node))
        {
            outline.location.selected = index;
        } else if here && outline.has_more {
            outline.step(store, true)?;
        }
        if affects_study {
            // A busy cache can retry the count on the next view change.
            let _ = self.study.refresh(store);
        }
        Ok(true)
    }

    fn browse(&mut self, code: KeyCode, shift: bool) -> anyhow::Result<()> {
        self.reopen_failed_store();
        if self.store.is_none() && self.outline.is_some() {
            self.open_store()?;
        }
        let (Some(store), Some(outline)) = (&mut self.store, &mut self.outline) else {
            return Ok(());
        };
        if outline.placing.is_some() {
            self.notice = outline.placing_key(store, code)?;
            return Ok(());
        }
        let selected = outline.selected().map(|row| row.id);
        let command = match code {
            KeyCode::Char('/') => Some(Command::Find),
            KeyCode::Char('@') => selected.map(Command::Link),
            KeyCode::Char('#') => selected.map(Command::Tag),
            KeyCode::Char('f') => selected.map(Command::Field),
            KeyCode::Char('g') => Some(Command::Schema),
            KeyCode::Char('s') => selected.map(Command::SaveSearch),
            _ => None,
        };
        if let Some(command) = command {
            outline.prompt = Some(Prompt {
                command,
                editor: Editor::from_text(""),
            });
            return Ok(());
        }
        if outline.details.is_some() && matches!(code, KeyCode::Up | KeyCode::Down) {
            if code == KeyCode::Up {
                outline.details_scroll = outline.details_scroll.saturating_sub(1);
            } else if let Some(details) = &outline.details {
                outline.details_scroll =
                    (outline.details_scroll + 1).min(details.len().saturating_sub(1));
            }
            return Ok(());
        }
        if outline.details.is_some() && matches!(code, KeyCode::PageUp | KeyCode::PageDown) {
            if let Some(node) = outline.details_node {
                let next_page = if code == KeyCode::PageDown {
                    if !outline.details_has_more {
                        return Ok(());
                    }
                    outline.details_page.saturating_add(1)
                } else if outline.details_page > 0 {
                    outline.details_page - 1
                } else {
                    return Ok(());
                };
                outline.show_details_page(store, node, next_page)?;
                outline.details_scroll = 0;
            }
            return Ok(());
        }
        if outline.details.is_some()
            && let KeyCode::Char(digit @ '1'..='9') = code
        {
            let index = digit as usize - '1' as usize;
            if let Some(route) = outline.routes.get(index).cloned() {
                self.notice = outline.open_route(store, &route)?;
            }
            return Ok(());
        }
        match code {
            KeyCode::Char('i') => {
                if outline.details.take().is_none()
                    && let Some(node) = selected
                {
                    outline.show_details_page(store, node, 0)?;
                    outline.details_scroll = 0;
                } else {
                    outline.clear_details_page();
                }
            }
            KeyCode::Delete if shift => outline.confirm_delete(store)?,
            KeyCode::Delete => self.notice = Some(outline.remove_selected(store)?),
            KeyCode::Char('b') if selected.is_some() => {
                outline.show_query(
                    store,
                    "Backlinks",
                    SavedQuery::LinksTo(selected.context("Select a note first")?),
                )?;
            }
            KeyCode::Char('o') if selected.is_some() => {
                outline.show_query(
                    store,
                    "Linked notes",
                    SavedQuery::LinksFrom(selected.context("Select a note first")?),
                )?;
            }
            KeyCode::Char('r') if selected.is_some() => {
                if let Some(query) = store
                    .details(selected.context("Select a note first")?)
                    .map_err(anyhow::Error::msg)?
                    .query
                {
                    outline.show_query(store, "Saved search", query)?;
                }
            }
            KeyCode::Tab | KeyCode::BackTab => {
                self.notice = outline.move_selection(store, code)?;
            }
            KeyCode::Up | KeyCode::Down if shift => {
                self.notice = outline.move_selection(store, code)?;
            }
            KeyCode::Char('p') | KeyCode::Char('t') => outline.open_root(store, code)?,
            KeyCode::Char('c') => {
                let item = selected.context("Choose a note to see its connections")?;
                let title = outline
                    .selected()
                    .map(|row| note_title(&row.body).to_owned())
                    .unwrap_or_default();
                outline.open_panel(connections::connections_panel(store, item, &title)?);
            }
            KeyCode::Char('n') => {
                if !outline.location.is_outline() && outline.location.create_tag.is_none() {
                    anyhow::bail!("Open a page to add a note");
                }
                outline.details = None;
                let mut draft = Draft::blank(Editor::from_text(""));
                draft.parent = outline.location.parent;
                draft.create_tag = outline.location.create_tag;
                if outline.location.is_outline() {
                    draft.after = outline.selected_placement();
                } else {
                    draft.from_search = true;
                    draft.after_row = selected;
                }
                outline.draft = Some(draft);
            }
            KeyCode::Enter => {
                if let Some(row) = outline.selected() {
                    let mut editor = Editor::from_text(&row.body);
                    editor.scene_end();
                    let mut draft = Draft::blank(editor);
                    draft.node = Some(row.id);
                    draft.base = Some(row.body.clone());
                    draft.placement = outline.selected_placement();
                    draft.parent = outline.location.parent;
                    outline.draft = Some(draft);
                    outline.details = None;
                }
            }
            KeyCode::Up => outline.step(store, false)?,
            KeyCode::Down => outline.step(store, true)?,
            KeyCode::Right => outline.open_selected(store)?,
            KeyCode::Left => outline.go_back(store)?,
            _ => {}
        }
        Ok(())
    }

    fn prompt_key(&mut self, key: KeyEvent) -> anyhow::Result<bool> {
        let (Some(store), Some(outline)) = (&mut self.store, &mut self.outline) else {
            return Ok(false);
        };
        let Some(prompt) = &mut outline.prompt else {
            return Ok(false);
        };
        if !key.modifiers.difference(KeyModifiers::SHIFT).is_empty() {
            return Ok(true);
        }
        match key.code {
            KeyCode::Esc => outline.prompt = None,
            KeyCode::Enter => {
                let input = prompt.editor.text();
                let command = prompt.command;
                let selected = outline.selected().map(|row| row.id);
                if matches!(command, Command::Place) {
                    self.notice = Some(outline.start_placing(store, &input)?);
                    outline.prompt = None;
                    return Ok(true);
                }
                if let Some(query) = command.apply(store, &input, selected)? {
                    outline.show_query(store, "Search results", query)?;
                } else if outline.details.is_some()
                    && let Some(node) = outline.details_node.or(selected)
                {
                    let page = outline.details_page;
                    outline.show_details_page(store, node, page)?;
                }
                outline.refresh_backlinks(store);
                outline.prompt = None;
            }
            KeyCode::Left => prompt.editor.left(),
            KeyCode::Right => prompt.editor.right(),
            KeyCode::Home => prompt.editor.scene_start(),
            KeyCode::End => prompt.editor.scene_end(),
            KeyCode::Backspace => prompt.editor.backspace(),
            KeyCode::Delete => prompt.editor.delete(),
            KeyCode::Char(c) if !c.is_control() => prompt.editor.insert(c),
            _ => {}
        }
        Ok(true)
    }

    pub(super) fn click(&mut self, x: u16, y: u16) {
        if self.inspector_click(x, y) {
            return;
        }
        let Some(outline) = &mut self.outline else {
            return;
        };
        if outline.draft.is_none()
            && outline.card_draft.is_none()
            && outline.details.is_none()
            && outline.prompt.is_none()
            && outline.confirm.is_none()
            && let Some((_, index)) = self
                .note_hits
                .iter()
                .find(|(rect, _)| super::hit(*rect, x, y))
        {
            outline.location.selected = *index;
        }
    }

    pub(super) fn scroll(&mut self, down: bool) -> anyhow::Result<()> {
        if self.outline.as_ref().is_some_and(|outline| {
            outline.draft.is_none()
                && outline.card_draft.is_none()
                && outline.prompt.is_none()
                && outline.confirm.is_none()
        }) {
            self.browse(if down { KeyCode::Down } else { KeyCode::Up }, false)?;
        }
        Ok(())
    }
}

impl Outline {
    /// See [`App::put_away_notes`].
    fn put_away_notes(
        &mut self,
        drafts: bool,
        keep: &mut impl FnMut(Option<String>) -> bool,
    ) -> bool {
        let mut safe = true;
        #[cfg(target_os = "linux")]
        {
            let pdf = super::read::pdf::capture::CaptureForm::unsaved;
            safe &= put_away(&mut self.pdf_edit, pdf, keep);
            let epub = super::read::epub_capture::EpubEdit::unsaved;
            safe &= put_away(&mut self.epub_edit, epub, keep);
        }
        if drafts {
            let rows = &self.rows;
            let note = |draft: &Draft| {
                let text = draft.editor.text();
                let saved = |row: &OutlineRow| Some(row.id) == draft.node && row.body == text;
                (!text.trim().is_empty() && !rows.iter().any(saved)).then_some(text)
            };
            safe &= put_away(&mut self.draft, note, keep);
            safe &= put_away(&mut self.card_draft, cards::CardDraftBox::unsaved, keep);
        }
        safe
    }

    pub(super) fn has_source_edit(&self) -> bool {
        #[cfg(target_os = "linux")]
        {
            self.pdf_edit.is_some() || self.epub_edit.is_some()
        }
        #[cfg(not(target_os = "linux"))]
        {
            false
        }
    }

    fn selected(&self) -> Option<&OutlineRow> {
        self.rows.get(self.location.selected)
    }

    fn selected_placement(&self) -> Option<PlacementId> {
        self.placements
            .get(self.location.selected)
            .copied()
            .flatten()
    }

    fn open(
        store: &mut PagedBrain,
        date: NaiveDate,
        location: Location,
        backlinks: Option<u64>,
    ) -> anyhow::Result<Self> {
        use std::sync::atomic::{AtomicU64, Ordering};
        /// The numbers under this one are the other parts of the desk, in [`each_note`].
        static NEXT: AtomicU64 = AtomicU64::new(10);
        let (rows, placements, has_more) = page(store, &location)?;
        Ok(Self {
            number: NEXT.fetch_add(1, Ordering::Relaxed),
            date,
            width: 0,
            location,
            ancestors: Vec::new(),
            rows,
            placements,
            has_more,
            backlinks,
            draft: None,
            card_draft: None,
            prompt: None,
            inspector: Default::default(),
            details: None,
            details_node: None,
            details_page: 0,
            details_has_more: false,
            details_scroll: 0,
            routes: Vec::new(),
            confirm: None,
            placing: None,
            last_change: None,
            panel: None,
            last_connection: None,
            last_query: None,
            #[cfg(target_os = "linux")]
            pdf_edit: None,
            #[cfg(target_os = "linux")]
            epub_edit: None,
        })
    }

    fn refresh_backlinks(&mut self, store: &mut PagedBrain) {
        self.backlinks = self
            .location
            .parent
            .and_then(|node| store.backlink_count(node).ok());
    }

    fn heading(&self, console: bool) -> String {
        let dot = crate::ui::info_separator(console);
        let mut path = self.ancestors.iter().chain(std::iter::once(&self.location));
        let first = path.next().unwrap_or(&self.location);
        let mut title = if first.title == "Today" && first.query.is_none() {
            format!("Outline{dot}Today{dot}{}", self.date.format("%Y-%m-%d"))
        } else {
            format!("Outline{dot}{}", first.title)
        };
        let arrow = crate::ui::breadcrumb_separator(console);
        for location in path {
            title.push_str(arrow);
            title.push_str(&location.title);
        }
        title
    }

    fn load(&mut self, store: &mut PagedBrain, mut location: Location) -> anyhow::Result<()> {
        let (rows, placements, has_more) = page(store, &location)?;
        location.selected = location.selected.min(rows.len().saturating_sub(1));
        self.location = location;
        self.rows = rows;
        self.placements = placements;
        self.has_more = has_more;
        self.refresh_backlinks(store);
        self.inspector.look_again();
        self.details = None;
        self.clear_details_page();
        Ok(())
    }

    fn show_query(
        &mut self,
        store: &mut PagedBrain,
        title: &str,
        query: SavedQuery,
    ) -> anyhow::Result<()> {
        let mut next = Location::new(None, title.into());
        next.query = Some(query);
        let previous = self.location.clone();
        self.load(store, next)?;
        self.ancestors.push(previous);
        Ok(())
    }

    fn step(&mut self, store: &mut PagedBrain, down: bool) -> anyhow::Result<()> {
        let mut next = self.location.clone();
        if down {
            if next.selected + 1 < self.rows.len() {
                self.location.selected += 1;
            } else if self.has_more {
                next.offset = next.offset.saturating_add(u32::from(PAGE_SIZE));
                next.selected = 0;
                self.load(store, next)?;
            }
        } else if next.selected > 0 {
            self.location.selected -= 1;
        } else if next.offset > 0 {
            next.offset = next.offset.saturating_sub(u32::from(PAGE_SIZE));
            next.selected = usize::from(PAGE_SIZE - 1);
            self.load(store, next)?;
        }
        Ok(())
    }
}

type Page = (Vec<OutlineRow>, Vec<Option<PlacementId>>, bool);

fn page(store: &mut PagedBrain, location: &Location) -> anyhow::Result<Page> {
    let (mut rows, mut placements) = if let Some(query) = &location.query {
        let rows = store
            .search(query, location.offset, PAGE_SIZE + 1)
            .map_err(anyhow::Error::msg)?;
        let placements = vec![None; rows.len()];
        (rows, placements)
    } else if location.unfiled {
        let rows = store
            .unfiled(location.offset, PAGE_SIZE + 1)
            .map_err(anyhow::Error::msg)?;
        let placements = vec![None; rows.len()];
        (rows, placements)
    } else {
        store
            .outline_children(location.parent, location.offset, PAGE_SIZE + 1)
            .map_err(anyhow::Error::msg)?
            .into_iter()
            .map(|entry| (entry.row, Some(entry.placement)))
            .unzip()
    };
    let has_more = rows.len() > usize::from(PAGE_SIZE);
    rows.truncate(usize::from(PAGE_SIZE));
    placements.truncate(usize::from(PAGE_SIZE));
    Ok((rows, placements, has_more))
}

/// A note's title as the list shows it, without its source.
fn shown_title(body: &str) -> String {
    match parse_note_body(body) {
        ParsedNote::Plain(_) => match super::read::epub_capture::outline_line(body) {
            Some((words, _)) => note_title(&words).to_owned(),
            None => note_title(body).to_owned(),
        },
        ParsedNote::Valid { visible_text, .. } | ParsedNote::Invalid { visible_text, .. } => {
            note_title(&visible_text).to_owned()
        }
    }
}

fn note_title(body: &str) -> &str {
    body.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("Untitled note")
}

impl App {
    pub fn desk_accepts_input(&self) -> bool {
        match self.desk_view {
            DeskView::Write => self.commonplace.active_side,
            DeskView::Second => self
                .view_open(grimoire_core::documents::Pane::Secondary)
                .is_none(),
            _ => true,
        }
    }

    /// Nothing is typed in the list or in Connections, but Ctrl-Z takes back
    /// the last change there.
    pub(super) fn has_outline_undo(&self) -> bool {
        use export_markdown::MarkdownExportState::ConfirmReplace;
        if !self.outline_actions_available()
            || self.has_active_desk_editor()
            || matches!(
                self.commonplace.markdown_export,
                Some(ConfirmReplace { .. })
            )
        {
            return false;
        }
        let Some(outline) = &self.commonplace.outline else {
            return false;
        };
        // It could change what the question is about.
        if outline.confirm.is_some() {
            return false;
        }
        match &outline.panel {
            Some(panel) => {
                matches!(panel.view, connections::View::Connections { .. })
                    && outline.last_connection.is_some()
            }
            None => outline.last_change.is_some(),
        }
    }

    pub(super) fn has_active_desk_editor(&self) -> bool {
        if self
            .commonplace
            .markdown_export
            .as_ref()
            .is_some_and(export_markdown::MarkdownExportState::has_editor)
        {
            return true;
        }
        match self.desk_view {
            DeskView::Read => self.commonplace.read.has_input(),
            DeskView::Study => self.commonplace.study.has_input(),
            DeskView::Second => false,
            view if view.is_box() => false,
            _ => self.commonplace.outline.as_ref().is_some_and(|outline| {
                outline.prompt.is_some()
                    || outline.draft.is_some()
                    || outline.card_draft.is_some()
                    || outline.has_source_edit()
                    || outline
                        .panel
                        .as_ref()
                        .is_some_and(connections::Panel::has_editor)
            }),
        }
    }

    pub(crate) fn has_active_outline_draft(&self) -> bool {
        matches!(self.desk_view, DeskView::Outline | DeskView::Write)
            && self
                .commonplace
                .outline
                .as_ref()
                .is_some_and(|outline| outline.draft.is_some() || outline.card_draft.is_some())
    }

    #[cfg(test)]
    pub(crate) fn open_outline_for_date_for_test(&mut self, date: NaiveDate) -> anyhow::Result<()> {
        self.commonplace.open_today(date).map(|_| ())
    }

    pub fn toggle_outline_beside(&mut self) {
        if self.desk_view == DeskView::Write && self.commonplace.side_visible {
            self.commonplace.select_side(false);
            self.commonplace.side_visible = false;
            return;
        }
        if self.desk_view == DeskView::Write && self.outline_tile_beside() {
            return;
        }
        if let Err(error) = self.open_outline_beside() {
            self.msg = format!("Could not open project notes · {error}");
        }
    }

    /// On the graphical desk it has a tile of its own. False if there's no room for one.
    fn outline_tile_beside(&mut self) -> bool {
        use super::pair::Command;
        if self.pair.shown(self.desk_view).contains(&DeskView::Outline) {
            self.switch_desk_view(DeskView::Outline);
            self.pair_command(Command::Close);
            return true;
        }
        let open = Command::OpenBeside(DeskView::Outline);
        if !self.pair.available || self.pair.check_open(open, self.desk_view).is_err() {
            return false;
        }
        self.pair_command(open);
        true
    }

    fn open_outline_beside(&mut self) -> anyhow::Result<()> {
        self.commonplace.select_side(false);
        self.prepare_project_outline()?;
        self.desk_view = DeskView::Write;
        self.commonplace.side_visible = true;
        self.commonplace.select_side(true);
        self.focus_mode = false;
        self.msg.clear();
        Ok(())
    }

    fn prepare_project_outline(&mut self) -> anyhow::Result<()> {
        let date = Local::now().date_naive();
        self.commonplace.open_today(date)?;
        let store = self
            .commonplace
            .store
            .as_mut()
            .context("Commonplace store unavailable")?;
        let tag = if let Some(tag) = &self.project.meta.outline_tag {
            tag.parse::<NodeId>().map_err(anyhow::Error::msg)?
        } else {
            let title = format!("Project — {}", self.project.meta.title);
            let tag = store
                .create_note_with_text(Place::default(), &title)
                .map_err(anyhow::Error::msg)?;
            let key = tag.external_id();
            grimoire_core::submission::save_outline_tag(&self.project.root, &key)?;
            self.project.meta.outline_tag = Some(key);
            tag
        };
        if self.commonplace.other_outline.is_none() {
            let parent = if store.note(tag).map_err(anyhow::Error::msg)?.is_some() {
                tag
            } else {
                store.ensure_today(date).map_err(anyhow::Error::msg)?
            };
            let mut location = Location::new(Some(parent), "Project notes".into());
            location.query = Some(SavedQuery::Tagged(tag));
            location.create_tag = Some(tag);
            self.commonplace.other_outline = Some(Outline::open(store, date, location, None)?);
        }
        Ok(())
    }

    pub fn switch_desk_view(&mut self, view: DeskView) {
        if self
            .commonplace
            .markdown_export
            .as_ref()
            .is_some_and(export_markdown::MarkdownExportState::is_modal)
        {
            return;
        }
        if self.pair.mode != super::pair::Mode::Solo && self.pair_modal() {
            return;
        }
        if self.pair.available
            && self
                .pair
                .saved
                .as_ref()
                .is_some_and(|layout| layout.holds(view))
        {
            if self.pair.mode == super::pair::Mode::Solo
                && let Err(error) = self.prepare_paired_view(view)
            {
                self.msg = format!("Could not open {} · {error}", view.label());
                return;
            }
            if self.pair.switch(self.desk_view, view) {
                self.activate_paired_view(view);
            } else {
                self.commonplace.select_side(false);
            }
            return;
        }
        if self.go_where_it_is(view) {
            return;
        }
        self.commonplace.select_side(false);
        if view == self.desk_view {
            return;
        }
        if view == DeskView::Outline {
            match self.commonplace.open_today(Local::now().date_naive()) {
                Ok(true) => self.pair.outline_ready = false,
                Ok(false) => {}
                Err(error) => {
                    self.msg = format!("Could not open Outline · {error}");
                    return;
                }
            }
        }
        if view == DeskView::Read
            && let Err(error) = self.commonplace.refresh_read()
        {
            self.msg = format!("Could not open read · {error}");
            return;
        }
        if view != DeskView::Write
            && let Err(error) = self.commonplace.refresh_study()
        {
            self.msg = format!("Could not open Study · {error}");
            if view == DeskView::Study {
                return;
            }
        }
        self.pair.switch(self.desk_view, view);
        #[cfg(target_os = "linux")]
        let reader_notice = if self.desk_view == DeskView::Read {
            self.suspend_read_epub()
        } else {
            None
        };
        self.tree_drag = None;
        self.prepare_box_view(view);
        self.desk_view = view;
        self.focus_view_editor();
        self.msg.clear();
        // Outline caught up with a change made elsewhere.
        if let Some(notice) = self.commonplace.notice.take() {
            self.msg = notice;
        }
        #[cfg(target_os = "linux")]
        if let Some(notice) = reader_notice {
            self.msg = notice;
        }
    }

    pub(crate) fn prepare_paired_view(&mut self, view: DeskView) -> anyhow::Result<()> {
        self.commonplace.select_side(false);
        match view {
            DeskView::Read => {
                self.commonplace.refresh_read()?;
            }
            DeskView::Outline if !self.pair.outline_ready => {
                if self.commonplace.outline.as_ref().is_none_or(|outline| {
                    outline.draft.is_none()
                        && outline.card_draft.is_none()
                        && !outline.has_source_edit()
                }) {
                    self.prepare_project_outline()?;
                    self.commonplace.outline = self.commonplace.other_outline.take();
                    self.commonplace.side_visible = false;
                    self.commonplace.side_area = Rect::default();
                }
                self.pair.outline_ready = true;
            }
            DeskView::Study => {
                self.commonplace.refresh_study()?;
            }
            view => self.prepare_box_view(view),
        }
        Ok(())
    }

    /// A store that was installed after a view had already opened needs fresh
    /// rows there too. Suspended views prepare theirs when opened again.
    pub(super) fn reopen_commonplace_views(&mut self) -> anyhow::Result<()> {
        self.pair.outline_ready = false;
        if !self.commonplace.commonplace_path().join("store").is_dir() {
            return Ok(());
        }
        let here = |view| {
            self.desk_view == view
                || self
                    .pair
                    .saved
                    .as_ref()
                    .is_some_and(|desk| desk.holds(view))
        };
        let (outline, read, study) = (
            here(DeskView::Outline),
            here(DeskView::Read),
            here(DeskView::Study),
        );
        if outline {
            if self
                .pair
                .saved
                .as_ref()
                .is_some_and(|desk| desk.holds(DeskView::Outline))
            {
                self.prepare_paired_view(DeskView::Outline)?;
            } else {
                self.commonplace.open_today(Local::now().date_naive())?;
            }
        }
        if read {
            self.commonplace.refresh_read()?;
        }
        if study {
            self.commonplace.refresh_study()?;
        }
        Ok(())
    }

    pub(crate) fn activate_paired_view(&mut self, view: DeskView) {
        if self.desk_view != view {
            self.tree_drag = None;
            self.desk_view = view;
        }
        self.focus_view_editor();
    }

    pub(crate) fn pair_command(&mut self, command: super::pair::Command) {
        use super::pair::Command;
        if matches!(command, Command::Desk(_) | Command::TakeToDesk(_)) {
            self.desk_command(command);
            return;
        }
        let changes_views = match command {
            Command::PairWith(_)
            | Command::OpenBeside(_)
            | Command::OpenBelow(_)
            | Command::ToScreen => true,
            Command::Close => {
                self.pair.mode != super::pair::Mode::Solo
                    || self.pair.alone_with_tabs(self.desk_view)
            }
            _ => false,
        };
        if self.pair.check_screens_before_edit && changes_views {
            self.pair.queue_screen_edit(command, self.desk_view);
            return;
        }
        let prev = self.desk_view;
        self.apply_pair_command(command);
        self.pair
            .cancel_openings_on_view_change(prev, self.desk_view);
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn apply_screen_edit(
        &mut self,
        command: super::pair::Command,
        view: DeskView,
        origin_setup: &str,
    ) {
        if self.pair_modal() {
            return;
        }
        let setup_changed = self.pair.active_setup() != origin_setup;
        if command == super::pair::Command::Close {
            if setup_changed {
                self.msg = "Screens changed. Try closing the view again.".into();
                return;
            }
            if !self
                .pair
                .saved
                .as_ref()
                .is_some_and(|layout| layout.holds(view))
            {
                return;
            }
        } else {
            if setup_changed
                && self
                    .pair
                    .saved
                    .as_ref()
                    .is_some_and(|layout| !layout.contains(view))
            {
                self.msg = if command == super::pair::Command::ToScreen {
                    "Screens changed. Try taking the view there again."
                } else {
                    "Screens changed. Focus a view here and open it again."
                }
                .into();
                return;
            }
            // A view that only changes screens keeps the keyboard where it was in it.
            if command != super::pair::Command::ToScreen || self.desk_view != view {
                self.activate_paired_view(view);
            }
        }
        self.apply_pair_command_from(command, view);
    }

    #[cfg(target_os = "linux")]
    fn desk_view_visible(&self, view: DeskView) -> bool {
        if self.pair.mode != super::pair::Mode::Solo
            && let Some(layout) = &self.pair.saved
        {
            layout.contains(view)
        } else {
            self.desk_view == view
        }
    }

    fn apply_pair_command(&mut self, command: super::pair::Command) {
        self.apply_pair_command_from(command, self.desk_view);
    }

    fn apply_pair_command_from(&mut self, command: super::pair::Command, view: DeskView) {
        use super::pair::Command;
        if self.pair_modal() && command != Command::Focus {
            return;
        }
        if command == Command::ToScreen {
            self.desk_command(command);
            return;
        }
        #[cfg(target_os = "linux")]
        let read_was_held =
            self.desk_view_visible(DeskView::Read) || self.pair.holds(DeskView::Read);
        if let Command::PairWith(other)
        | Command::OpenBeside(other)
        | Command::OpenBelow(other)
        | Command::ReplaceWith(other) = command
            && self.go_where_it_is(other)
        {
            return;
        }
        match command {
            Command::PairWith(other) | Command::OpenBeside(other) | Command::OpenBelow(other) => {
                if !self.pair.available
                    && [self.desk_view, other].contains(&DeskView::Write)
                    && [self.desk_view, other].contains(&DeskView::Outline)
                {
                    self.switch_desk_view(DeskView::Write);
                    if !self.commonplace.side_visible {
                        self.toggle_outline_beside();
                    }
                    if let Some(message) = self.pair.command(command, self.desk_view) {
                        self.msg = message.into();
                    }
                    return;
                }
                if self.pair.available
                    && let Err(message) = self.pair.check_open(command, self.desk_view)
                {
                    self.msg = message.into();
                    return;
                }
                let prepared = if self.pair.available && self.desk_view == DeskView::Outline {
                    self.prepare_paired_view(DeskView::Outline)
                } else {
                    Ok(())
                };
                if self.pair.available
                    && let Err(error) = prepared.and_then(|()| self.prepare_paired_view(other))
                {
                    self.msg = format!("Could not open {} · {error}", other.label());
                    return;
                }
            }
            Command::ReplaceWith(other) => {
                if self.pair.available
                    && let Err(message) = self.pair.check_open(command, self.desk_view)
                {
                    self.msg = message.into();
                    return;
                }
                if self.pair.available
                    && let Err(error) = self.prepare_paired_view(other)
                {
                    self.msg = format!("Could not open {} · {error}", other.label());
                    return;
                }
            }
            _ => {}
        }
        let alone_with_tabs = self.pair.alone_with_tabs(self.desk_view);
        let second = self.second_apart();
        if let Some(message) = self.pair.command(command, view) {
            self.msg = message.into();
            return;
        }
        if self.pair.mode != super::pair::Mode::Solo {
            self.focus_mode = false;
            if let Some(layout) = &self.pair.saved {
                self.activate_paired_view(layout.focus);
            }
        } else if (command == Command::Close || alone_with_tabs)
            && let Some(layout) = &self.pair.saved
            && layout.leaf_count() == 1
        {
            self.activate_paired_view(layout.focus);
        }
        if second && !self.second_apart() {
            use grimoire_core::documents::Pane;
            if self.views.active == Pane::Secondary {
                if self.focus == super::Focus::Secondary {
                    self.activate_editor(Pane::Primary);
                } else {
                    self.swap_editor_context(Pane::Primary);
                }
            }
            self.views.secondary_visible = false;
        }
        self.forget_closed_box_views();
        #[cfg(target_os = "linux")]
        if read_was_held
            && !self.desk_view_visible(DeskView::Read)
            && !self.pair.holds(DeskView::Read)
            && let Some(notice) = self.suspend_read_epub()
        {
            self.msg = notice;
        }
    }

    #[cfg(target_os = "linux")]
    pub(super) fn suspend_read_epub(&mut self) -> Option<String> {
        #[cfg(test)]
        tests::record_suspend_read_epub();
        self.commonplace.read.suspend_epub()
    }

    pub(crate) fn pair_modal(&self) -> bool {
        self.overlay != Overlay::None
            || self
                .commonplace
                .markdown_export
                .as_ref()
                .is_some_and(export_markdown::MarkdownExportState::is_modal)
            || match self.desk_view {
                DeskView::Read => self.commonplace.read.has_panel(),
                DeskView::Outline | DeskView::Study => self.has_active_desk_editor(),
                _ => false,
            }
    }

    /// Is a box open inside the view, and not over the whole desk?
    #[cfg(any(target_os = "linux", test))]
    pub(crate) fn box_in_view(&self) -> bool {
        self.pair_modal() && !(self.bars_apart && self.box_over_the_desk())
    }

    pub(crate) fn commonplace_store_if_present(
        &mut self,
    ) -> anyhow::Result<Option<&mut PagedBrain>> {
        if self.commonplace.store.is_some() || self.commonplace.store_exists() {
            return self.commonplace.open_store().map(Some);
        }
        Ok(None)
    }

    pub(crate) fn outline_reference_target(&self) -> Option<OutlineReferenceTarget> {
        let draft = self.commonplace.outline.as_ref()?.draft.as_ref()?;
        let editor = &draft.editor;
        if editor.has_selection() {
            return None;
        }
        if let Some(previous) = editor
            .cx
            .checked_sub(1)
            .and_then(|index| editor.lines.get(editor.cy)?.chars().nth(index))
            && (previous.is_alphanumeric() || matches!(previous, '_' | '@'))
        {
            return None;
        }
        Some(OutlineReferenceTarget {
            node: draft.node,
            side: self.commonplace.active_side,
            position: (editor.cy, editor.cx),
            revision: Fingerprint::of(&editor.text()),
        })
    }

    pub(crate) fn write_outline_reference(
        &mut self,
        target: &OutlineReferenceTarget,
        picked: Option<(EditionKey, String)>,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.outline_reference_target().as_ref() == Some(target),
            "The note changed. Open the edition picker again."
        );
        let draft = self
            .commonplace
            .outline
            .as_mut()
            .and_then(|outline| outline.draft.as_mut())
            .ok_or_else(|| anyhow::anyhow!("The note draft is unavailable"))?;
        if let Some((edition, title)) = picked {
            let marker = format!(
                "brain:{}#{}",
                edition.work.external_id(),
                NodeId::Note(edition.edition).external_id()
            );
            let mut label = String::new();
            for c in title.chars().filter(|c| !c.is_control()).take(256) {
                if matches!(c, '[' | ']' | '\\') {
                    label.push('\\');
                }
                label.push(c);
            }
            draft.editor.insert_str(&format!("[{label}]({marker})"));
            draft
                .work_links
                .push((format!("]({marker})"), edition.work));
        } else {
            draft.editor.insert('@');
        }
        Ok(())
    }

    pub(super) fn tick_read(&mut self) {
        self.poll_brain_markdown_export();
        let show_preview = (self.desk_view == DeskView::Read
            || self.pair.mode == super::pair::Mode::Pair
                && self
                    .pair
                    .saved
                    .as_ref()
                    .is_some_and(|layout| layout.contains(DeskView::Read)))
            && self.overlay == Overlay::None;
        if let Some(store) = &mut self.commonplace.store
            && let Some(result) = self.commonplace.read.poll(store, show_preview)
        {
            self.msg = result.unwrap_or_else(|error| format!("read · {error}"));
        }
        #[cfg(target_os = "linux")]
        if self.desk_view == DeskView::Read && self.overlay == Overlay::None {
            self.poll_epub_quote();
        }
        self.tick_outline_query();
    }

    pub fn paste_desk(&mut self, text: &str) {
        self.note_input();
        if self
            .commonplace
            .markdown_export
            .as_mut()
            .is_some_and(|state| state.paste(text))
        {
            return;
        }
        match self.desk_view {
            DeskView::Read => self.commonplace.read.paste(text),
            DeskView::Study => self.commonplace.study.paste(text),
            DeskView::Second => {}
            view if view.is_box() => self.paste_box_view(text),
            _ => self.commonplace.paste(text),
        }
    }

    pub(super) fn undo_desk_input(&mut self, redo: bool) {
        match &mut self.commonplace.markdown_export {
            Some(export_markdown::MarkdownExportState::Prompt { editor, error }) => {
                if redo {
                    editor.redo();
                } else {
                    editor.undo();
                }
                *error = None;
                return;
            }
            Some(export_markdown::MarkdownExportState::ConfirmReplace { .. }) => {
                return;
            }
            Some(export_markdown::MarkdownExportState::Running { .. }) | None => {}
        }
        match self.desk_view {
            DeskView::Read => self.commonplace.read.edit_history(redo),
            DeskView::Study => self.commonplace.study.edit_history(redo),
            DeskView::Second => {}
            view if view.is_box() => {}
            _ => {
                self.commonplace.edit_history(redo);
                if let Some(notice) = self.commonplace.notice.take() {
                    self.msg = notice;
                }
            }
        }
    }

    pub(super) fn scroll_desk(&mut self, down: bool) {
        match self.desk_view {
            DeskView::Read => self.commonplace.read.scroll(down),
            DeskView::Study => self.commonplace.study.scroll(down),
            DeskView::Second => {}
            view if view.is_box() => {}
            _ => {
                if let Err(error) = self.commonplace.scroll(down) {
                    self.msg = format!("Could not open Outline notes · {error}");
                }
            }
        }
    }

    pub fn save_outline_note(&mut self) -> bool {
        match self.commonplace.save() {
            Ok(saved) => {
                let notice = self.commonplace.notice.take();
                if saved {
                    self.msg = notice.unwrap_or_else(|| "Outline note saved".into());
                    true
                } else if let Some(notice) = notice {
                    // A warning before writing: the draft stays open.
                    self.msg = notice;
                    false
                } else {
                    true
                }
            }
            Err(error) => {
                self.msg = format!("Could not save Outline note · {error}");
                false
            }
        }
    }

    pub(super) fn save_outline_panes(&mut self) -> bool {
        let side = self.commonplace.active_side;
        // One that can't be saved doesn't keep the other from it.
        self.commonplace.select_side(!side);
        let other = self.save_outline_note();
        self.commonplace.select_side(side);
        let why = (!other).then(|| self.msg.clone());
        let saved = self.save_outline_note();
        if saved && let Some(why) = why {
            self.msg = why;
        }
        saved && other
    }

    /// [`App::save_outline_panes`] before the app or the project closes. A note on a PDF or an
    /// EPUB isn't saved until the writer says so.
    pub(super) fn notes_are_safe(&mut self) -> bool {
        if !self.save_outline_panes() {
            return false;
        }
        if self.commonplace.read.has_unsaved_note() {
            self.msg = "Finish or cancel the open note in Read first.".into();
            return false;
        }
        self.settle_note_copies();
        true
    }

    /// Nobody can be asked about the notes that are open: keep their words for recovery and close
    /// them. With `drafts`, also those in Outline that are saved on the way out, when they
    /// couldn't be. False if some words have no safe copy.
    pub(crate) fn put_away_notes(&mut self, drafts: bool) -> bool {
        let (project, msg) = (&self.project, &mut self.msg);
        let mut keep = |_, words: Option<String>| {
            let Some(words) = words else { return true };
            let kept = grimoire_core::recovery::keep_apart(project, "Note", &words);
            if let Err(e) = &kept {
                *msg = format!("Couldn't keep the open note: {e}");
            }
            kept.is_ok()
        };
        let safe = each_note(
            &mut self.review_notes,
            &mut self.commonplace,
            drafts,
            &mut keep,
        );
        self.settle_note_copies();
        safe
    }

    /// The notes that are open with words that aren't saved.
    fn open_notes(&mut self) -> Vec<(NotePlace, String)> {
        let mut open = Vec::new();
        // None of them is put away: false leaves it open.
        let mut look = |at, words: Option<String>| {
            open.extend(words.map(|words| (at, words)));
            false
        };
        each_note(
            &mut self.review_notes,
            &mut self.commonplace,
            true,
            &mut look,
        );
        open
    }

    /// The laptop can sleep now, until its battery is flat. Keep a copy on it of each note that is
    /// open, in place of the one from last time. The note stays open.
    pub(super) fn keep_open_notes(&mut self) {
        let open = self.open_notes();
        for (at, words) in &open {
            let copies = &mut self.deck.note_copies;
            if copies
                .iter()
                .any(|c| c.at == *at && c.words == *words && c.file.is_file())
            {
                continue;
            }
            match grimoire_core::recovery::away::keep_apart(&self.project, "Note", words) {
                Ok(file) => copies.push(NoteCopy {
                    at: *at,
                    words: words.clone(),
                    file,
                }),
                Err(e) => {
                    self.msg = format!("Couldn't keep the open note: {e:#}");
                    self.deck.shell.notices.push(&self.msg);
                }
            }
        }
        self.settle_note_copies();
    }

    /// A copy from [`App::keep_open_notes`] goes once its note is saved or thrown away, or there's
    /// a newer one.
    pub(super) fn settle_note_copies(&mut self) {
        if self.deck.note_copies.is_empty() {
            return;
        }
        let open = self.open_notes();
        let mut left: Vec<NoteCopy> = Vec::new();
        for copy in std::mem::take(&mut self.deck.note_copies).into_iter().rev() {
            let wanted = open.iter().any(|(at, _)| *at == copy.at)
                && !left.iter().any(|newer| newer.at == copy.at);
            if wanted || grimoire_core::recovery::away::let_go(&copy.file, &copy.words).is_err() {
                left.push(copy);
            }
        }
        left.reverse();
        self.deck.note_copies = left;
    }

    /// [`App::rescue`] when the app is about to go, with every note that is open.
    pub(crate) fn rescue_all(&mut self) -> bool {
        let scenes = self.rescue();
        let notes = std::panic::AssertUnwindSafe(|| self.put_away_notes(true));
        std::panic::catch_unwind(notes).unwrap_or(false) && scenes
    }

    pub fn on_desk_key(&mut self, key: KeyEvent) {
        // An open Delete item everywhere… question keeps the keyboard, so
        // Undo, Redo and Paste cannot change what it is about to delete.
        let confirming = self
            .commonplace
            .outline
            .as_ref()
            .is_some_and(|outline| outline.confirm.is_some());
        if self.on_brain_markdown_export_key(key) {
            return;
        }
        if let Some(outline) = &mut self.commonplace.outline {
            let typing = outline.draft.is_some() || outline.prompt.is_some();
            if !typing || key.code == KeyCode::Enter {
                outline.inspector.look_again();
            }
        }
        if key.modifiers == KeyModifiers::CONTROL && !confirming {
            match key.code {
                KeyCode::Char('v') => {
                    self.paste_desk(&self.clipboard_text());
                    return;
                }
                KeyCode::Char('z' | 'y') => {
                    self.undo_desk_input(key.code == KeyCode::Char('y'));
                    return;
                }
                _ => {}
            }
        }
        // A tidy that failed can leave the library closed. Read, Study and a box open over the list
        // do nothing without it. Drafts and forms don't need it to be typed in or left, and the
        // list opens it again itself.
        let other_view = matches!(
            self.desk_view,
            DeskView::Read | DeskView::Study | DeskView::Second
        );
        let boxed = !other_view && self.commonplace.box_open();
        if (boxed || other_view) && self.commonplace.store.is_none() {
            if let Err(error) = self.commonplace.reopen_store() {
                self.msg = format!("Could not open Commonplace · {error}");
                if boxed {
                    if key.code == KeyCode::Esc {
                        self.commonplace.close_boxes();
                    }
                    return;
                }
            } else if self.desk_view == DeskView::Study
                && let Some(store) = &mut self.commonplace.store
                && let Err(error) = self.commonplace.study.refresh(store)
            {
                // The card can have changed while it was closed. This key is for the one that shows.
                self.msg = format!("study · {error}");
                return;
            }
        }
        if self.desk_view == DeskView::Read {
            self.on_read_key(key);
            return;
        }
        if self.desk_view == DeskView::Study {
            self.on_study_key(key);
            return;
        }
        if self.desk_view == DeskView::Second {
            // No scene is open in it.
            match key.code {
                KeyCode::Enter => self.open_secondary_picker(),
                KeyCode::Esc => self.escape(),
                _ => {}
            }
            return;
        }
        #[cfg(target_os = "linux")]
        if self
            .commonplace
            .outline
            .as_ref()
            .is_some_and(|outline| outline.pdf_edit.is_some())
        {
            self.on_outline_pdf_edit_key(key);
            return;
        }
        #[cfg(target_os = "linux")]
        if self
            .commonplace
            .epub_edit()
            .is_some_and(|slot| slot.is_some())
        {
            self.on_outline_epub_edit_key(key);
            return;
        }
        if self
            .commonplace
            .outline
            .as_ref()
            .is_some_and(|outline| outline.panel.is_some())
        {
            match self.commonplace.panel_key(key) {
                Ok(Some(notice)) => self.msg = notice,
                Ok(None) => self.msg.clear(),
                Err(error) => self.msg = error.to_string(),
            }
            return;
        }
        if self
            .commonplace
            .outline
            .as_ref()
            .is_some_and(|outline| outline.card_draft.is_some())
        {
            self.on_outline_card_draft_key(key);
            return;
        }
        if self
            .commonplace
            .outline
            .as_ref()
            .is_some_and(|outline| outline.prompt.is_some())
        {
            if let Err(error) = self.commonplace.prompt_key(key) {
                self.commonplace.notice = None;
                self.msg = error.to_string();
            } else if let Some(notice) = self.commonplace.notice.take() {
                self.msg = notice;
            } else {
                self.msg.clear();
            }
            return;
        }
        if self
            .commonplace
            .outline
            .as_ref()
            .is_some_and(|outline| outline.confirm.is_some())
        {
            match self.commonplace.confirm_key(key) {
                Ok(Some(notice)) => self.msg = notice,
                Ok(None) => {}
                Err(error) => self.msg = format!("Could not delete · {error}"),
            }
            return;
        }
        if key.code == KeyCode::Char('@')
            && key.modifiers.difference(KeyModifiers::SHIFT).is_empty()
            && let Some(target) = self.outline_reference_target()
        {
            self.open_outline_edition_picker(target);
            return;
        }
        let width = self.commonplace.outline.as_ref().map_or(0, |o| o.width);
        let draft = self
            .commonplace
            .outline
            .as_mut()
            .and_then(|outline| outline.draft.as_mut());
        if key.modifiers == KeyModifiers::CONTROL {
            if key.code == KeyCode::Char('s') {
                self.save_outline_note();
            }
            return;
        }
        if !key.modifiers.difference(KeyModifiers::SHIFT).is_empty() {
            return;
        }
        if let Some(draft) = draft {
            let editor = &mut draft.editor;
            match key.code {
                KeyCode::Enter => {
                    self.save_outline_note();
                }
                KeyCode::Esc if draft.warning.is_some() => {
                    // The first Esc after a warning keeps the words.
                    draft.warning = None;
                    draft.seen = None;
                    self.msg = "Still editing. Esc again discards the draft.".into();
                }
                KeyCode::Esc => {
                    if let Some(outline) = &mut self.commonplace.outline {
                        outline.draft = None;
                    }
                    self.msg.clear();
                }
                KeyCode::Char(c) if !c.is_control() => editor.insert(c),
                KeyCode::Backspace => editor.backspace(),
                KeyCode::Delete => editor.delete(),
                KeyCode::Left => editor.left(),
                KeyCode::Right => editor.right(),
                KeyCode::Home => editor.place(editor.cy, 0),
                KeyCode::End => editor.place(editor.cy, editor.lines[editor.cy].chars().count()),
                KeyCode::Up | KeyCode::Down => {
                    let rows = editor.layout(usize::from(width.saturating_sub(2)).max(1));
                    if key.code == KeyCode::Up {
                        editor.up(&rows);
                    } else {
                        editor.down(&rows);
                    }
                }
                _ => {}
            }
        } else if key.code == KeyCode::Esc
            && let Some(outline) = self.commonplace.outline.as_mut()
            && outline.placing.take().is_some()
        {
            self.msg = "Placing cancelled. Nothing changed.".into();
        } else if self.on_inspector_key(key.code) {
            // It was for the details beside the list.
        } else if key.code == KeyCode::Esc {
            if self
                .commonplace
                .outline
                .as_mut()
                .is_none_or(|outline| outline.details.take().is_none())
            {
                if self.commonplace.active_side {
                    self.commonplace.select_side(false);
                } else {
                    self.open_menu();
                }
            }
        } else {
            if matches!(key.code, KeyCode::Char('C'))
                || (key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::SHIFT))
            {
                self.run_outline_action(OutlineAction::MakeCard);
                return;
            }
            #[cfg(target_os = "linux")]
            if matches!(
                key.code,
                KeyCode::Char('O') | KeyCode::Char('E') | KeyCode::Char('R')
            ) {
                // An EPUB capture first, then the PDF record.
                let row = self
                    .commonplace
                    .outline
                    .as_ref()
                    .and_then(Outline::selected)
                    .map(|row| (row.id, row.body.clone()));
                let epub = row.is_some_and(|(id, body)| match key.code {
                    KeyCode::Char('E') => self.edit_epub_source(id, &body),
                    code => self.open_epub_source(id, &body, code == KeyCode::Char('R')),
                });
                if !epub {
                    match key.code {
                        KeyCode::Char('O') => self.open_selected_pdf_source(false),
                        KeyCode::Char('R') => self.open_selected_pdf_source(true),
                        _ => self.edit_selected_pdf_source(),
                    }
                }
                return;
            }
            if let Err(error) = self
                .commonplace
                .browse(key.code, key.modifiers.contains(KeyModifiers::SHIFT))
            {
                self.commonplace.notice = None;
                self.msg = format!("Could not open Outline notes · {error}");
            } else if let Some(notice) = self.commonplace.notice.take() {
                self.msg = notice;
            }
        }
    }

    /// A key for the details beside the list.
    fn on_inspector_key(&mut self, code: KeyCode) -> bool {
        let done = self.commonplace.inspector_key(code);
        match done {
            Ok(true) => {
                self.msg = self.commonplace.notice.take().unwrap_or_default();
                true
            }
            Ok(false) => false,
            Err(error) => {
                self.msg = format!("Could not open it · {error}");
                true
            }
        }
    }

    fn on_outline_card_draft_key(&mut self, key: KeyEvent) {
        let width = self.screen.0;
        let decision = self
            .commonplace
            .outline
            .as_mut()
            .and_then(|outline| outline.card_draft.as_mut())
            .and_then(|draft| draft.handle_key(key, width));
        let Some(save) = decision else {
            return;
        };
        if !save {
            if let Some(outline) = &mut self.commonplace.outline {
                outline.card_draft = None;
            }
            self.msg.clear();
            return;
        }
        // After a save that failed, what is open can't be written to any more.
        self.commonplace.reopen_failed_store();
        let result = (|| -> anyhow::Result<usize> {
            self.commonplace.open_store()?;
            let store = self
                .commonplace
                .store
                .as_mut()
                .context("Brain store unavailable")?;
            let outline = self
                .commonplace
                .outline
                .as_mut()
                .context("Outline unavailable")?;
            let draft = outline
                .card_draft
                .as_mut()
                .context("Card draft unavailable")?;
            let date = outline.date;
            let (node, count) = draft.save(store, date)?;
            outline.card_draft = None;
            let mut location = outline.location.clone();
            outline.load(store, location.clone())?;
            if let Some(pos) = outline.rows.iter().position(|row| row.id == node) {
                location.selected = pos;
                outline.location.selected = pos;
            }
            let _ = self.commonplace.refresh_study();
            Ok(count)
        })();
        match result {
            Ok(1) => self.msg = "Card note saved (1 card).".into(),
            Ok(count) if count > 1 => self.msg = format!("Card note saved ({count} cards)."),
            Ok(_) => self.msg = "Card note saved.".into(),
            Err(error) => self.msg = format!("Could not save card · {error}"),
        }
    }

    #[cfg(target_os = "linux")]
    fn on_outline_pdf_edit_key(&mut self, key: KeyEvent) {
        let decision = self
            .commonplace
            .outline
            .as_mut()
            .and_then(|outline| outline.pdf_edit.as_mut())
            .and_then(|form| form.handle_key(key));
        let Some(save) = decision else {
            return;
        };
        if !save {
            if let Some(outline) = &mut self.commonplace.outline {
                outline.pdf_edit = None;
            }
            self.msg.clear();
            return;
        }
        let result = (|| -> anyhow::Result<()> {
            self.commonplace.open_store()?;
            let store = self
                .commonplace
                .store
                .as_mut()
                .context("Brain store unavailable")?;
            let outline = self
                .commonplace
                .outline
                .as_mut()
                .context("Outline unavailable")?;
            let form = outline.pdf_edit.as_ref().context("Edit form unavailable")?;
            form.save(store, Place::default())?;
            outline.pdf_edit = None;
            let location = outline.location.clone();
            outline.load(store, location)?;
            self.commonplace.read.pdf.refresh_marks(store);
            Ok(())
        })();
        match result {
            Ok(()) => self.msg = "PDF source note updated.".into(),
            Err(error) => self.msg = format!("Could not update PDF source note · {error}"),
        }
    }

    #[cfg(target_os = "linux")]
    fn edit_selected_pdf_source(&mut self) {
        let selected = self
            .commonplace
            .outline
            .as_ref()
            .and_then(Outline::selected)
            .cloned();
        let Some(row) = selected else {
            self.msg = "Select a note first.".into();
            return;
        };
        match parse_note_body(&row.body) {
            ParsedNote::Plain(_) => {
                self.msg = "This note has no PDF source.".into();
            }
            ParsedNote::Invalid { reason, .. } => {
                self.msg = format!("Unresolved source: {reason}. Your note text is intact.");
            }
            ParsedNote::Valid {
                user_note,
                reference,
                ..
            } => {
                if let Some(outline) = &mut self.commonplace.outline {
                    outline.details = None;
                    outline.pdf_edit = Some(super::read::pdf::capture::CaptureForm::for_existing(
                        row.id, &user_note, &reference,
                    ));
                    self.msg.clear();
                }
            }
        }
    }

    #[cfg(target_os = "linux")]
    pub(in crate::app) fn open_selected_pdf_source(&mut self, reattach: bool) {
        if self.commonplace.read.pdf.has_review() {
            self.msg = "Finish or cancel the open PDF review first.".into();
            return;
        }
        if self.commonplace.read.pdf.has_capture() {
            self.msg = "Finish or cancel the open PDF note first.".into();
            return;
        }
        let selected = self
            .commonplace
            .outline
            .as_ref()
            .and_then(Outline::selected)
            .cloned();
        let Some(row) = selected else {
            self.msg = "Select a note first.".into();
            return;
        };
        match parse_note_body(&row.body) {
            ParsedNote::Plain(_) => {
                self.msg = "This note has no PDF source.".into();
            }
            ParsedNote::Invalid { reason, .. } => {
                self.msg = format!("Unresolved source: {reason}. Your note text is intact.");
            }
            ParsedNote::Valid {
                user_note,
                reference,
                ..
            } => {
                let outcome = (|| -> anyhow::Result<Result<Option<&'static str>, String>> {
                    self.commonplace.open_store()?;
                    let store = self
                        .commonplace
                        .store
                        .as_mut()
                        .context("Brain store unavailable")?;
                    let Some(edition) = store
                        .edition(reference.target.edition)
                        .map_err(anyhow::Error::msg)?
                    else {
                        return Ok(Err(
                            "Unresolved source: this Library edition is no longer available. Your note and quote are intact."
                                .into(),
                        ));
                    };
                    if edition
                        .files
                        .iter()
                        .any(|file| file.sha256 == reference.target.media_sha256)
                    {
                        let sum = &reference.target.media_sha256;
                        if self.commonplace.read.is_coming(store, sum) {
                            return Ok(Err(super::read::STILL_THERE.into()));
                        }
                        let (note, verified) = match store.prepare_media_read(
                            reference.target.edition,
                            &reference.target.media_sha256,
                        ) {
                            Ok(note) => note,
                            Err(err)
                                if err.to_string()
                                    == grimoire_brain::bounded_store::MISSING_ATTACHMENT =>
                            {
                                return Ok(Err(
                                    "Unresolved source: the stored PDF file is missing. Your note and quote are intact."
                                        .into(),
                                ));
                            }
                            Err(err) => return Err(anyhow::Error::msg(err)),
                        };
                        let root = store.library_root().map_err(anyhow::Error::msg)?;
                        if verified.is_none()
                            && !root
                                .join("files")
                                .join(&reference.target.media_sha256)
                                .is_file()
                        {
                            return Ok(Err(
                                "Unresolved source: the stored PDF file is missing. Your note and quote are intact."
                                    .into(),
                            ));
                        }
                        if let Some(notice) = self.commonplace.read.flush_pdf() {
                            return Ok(Err(notice));
                        }
                        let mut next = self.commonplace.read.pdf.empty_like();
                        next.open_prepared_source(store, &reference, verified)?;
                        self.commonplace.read.pdf = next;
                        return Ok(Ok(note));
                    }
                    let alternate = edition
                        .files
                        .iter()
                        .find(|file| file.kind == MediaKind::Pdf)
                        .cloned();
                    match (reattach, alternate) {
                        (true, Some(file)) if self.commonplace.read.is_coming(store, &file.sha256) => {
                            Ok(Err(super::read::STILL_THERE.into()))
                        }
                        (true, Some(file)) => {
                            let pending = super::read::pdf::capture::ReattachPending {
                                node: row.id,
                                user_note,
                                old_reference: *reference,
                            };
                            if let Some(notice) = self.commonplace.read.flush_pdf() {
                                return Ok(Err(notice));
                            }
                            let mut next = self.commonplace.read.pdf.empty_like();
                            let note = next.open_for_reattach(store, pending, &file)?;
                            self.commonplace.read.pdf = next;
                            Ok(Ok(note))
                        }
                        (false, Some(_)) => Ok(Err(
                            "Unresolved source: the edition's PDF bytes changed. Press Shift-R to choose a new page and reattach."
                                .into(),
                        )),
                        _ => Ok(Err(
                            "Unresolved source: this PDF attachment is no longer in the edition. Your note and quote are intact."
                                .into(),
                        )),
                    }
                })();
                match outcome {
                    Ok(Ok(note)) => {
                        // An error from an earlier try must not outlive this
                        // one; a paired switch keeps the message line as it is.
                        // The readable-copy note goes after the switch, beside
                        // any notice the switch itself left.
                        self.msg.clear();
                        self.switch_desk_view(DeskView::Read);
                        if let Some(note) = note {
                            self.msg = if self.msg.is_empty() {
                                note.into()
                            } else {
                                format!("{} · {note}", self.msg)
                            };
                        }
                    }
                    Ok(Err(notice)) => self.msg = notice,
                    Err(error) => self.msg = format!("Could not open PDF source · {error}"),
                }
            }
        }
    }
}

pub(crate) fn info(app: &App) -> Option<String> {
    let desk = &app.commonplace;
    let outline = if desk.active_side {
        &desk.other_outline
    } else {
        &desk.outline
    };
    let outline = outline.as_ref()?;
    let title = outline.heading(app.linux_console);
    let dot = crate::ui::info_separator(app.linux_console);
    let mut text = match outline.backlinks {
        Some(1) => format!("{title}{dot}1 backlink"),
        Some(count) => format!("{title}{dot}{count} backlinks"),
        None => title,
    };
    if app.commonplace.is_markdown_export_running() {
        text.push_str(&format!("{dot}Exporting Markdown…"));
    }
    Some(text)
}

pub(crate) fn draw(f: &mut Frame, app: &mut App, area: Rect, theme: &Theme, side: bool) {
    app.commonplace.note_hits.clear();
    let focused = side == app.commonplace.active_side;
    let outline = if focused {
        &mut app.commonplace.outline
    } else {
        &mut app.commonplace.other_outline
    };
    let Some(outline) = outline else {
        return;
    };
    let (area, pane) = outline.inspector.split(area, side);
    if let Some(pane) = pane {
        outline.draw_inspector(f, app.commonplace.store.as_mut(), pane, theme);
    }
    outline.width = area.width;
    let [title, body, keys] = Layout::vertical([
        Constraint::Length(u16::from(side)),
        Constraint::Min(0),
        Constraint::Length(2),
    ])
    .areas(area);
    let text = Style::default().fg(theme.text);
    let dim = Style::default().fg(theme.dim);
    let accent = Style::default().fg(theme.accent);
    if side {
        f.render_widget(
            Line::styled(format!(" {}", outline.heading(app.linux_console)), accent),
            title,
        );
    }
    if focused
        && let Some(state) = &mut app.commonplace.markdown_export
        && export_markdown::draw_markdown_export(
            f,
            state,
            body,
            keys,
            text,
            dim,
            accent,
            app.overlay == Overlay::None,
        )
    {
        return;
    }
    #[cfg(target_os = "linux")]
    if let Some(edit) = &mut outline.epub_edit {
        edit.draw(f, body, theme);
        f.render_widget(
            Line::styled(" Tab Next field   Enter/Ctrl-S Save   Esc Cancel", dim),
            keys,
        );
        return;
    }
    #[cfg(target_os = "linux")]
    if let Some(form) = &mut outline.pdf_edit {
        form.draw(f, body, theme);
        f.render_widget(
            Line::styled(" Tab Next field   Enter/Ctrl-S Save   Esc Cancel", dim),
            keys,
        );
        return;
    }
    if let Some(panel) = &mut outline.panel {
        connections::draw_panel(
            f,
            panel,
            body,
            keys,
            theme,
            focused && app.overlay == Overlay::None,
        );
        return;
    }
    if let Some(card_draft) = &mut outline.card_draft {
        card_draft.draw(
            f,
            body,
            keys,
            theme,
            focused && app.overlay == Overlay::None,
        );
        return;
    }
    if let Some(prompt) = &mut outline.prompt {
        let [hint, input] =
            Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(body);
        f.render_widget(Line::styled(prompt.command.hint(), dim), hint);
        draw_draft(
            f,
            &mut prompt.editor,
            input,
            text,
            focused && app.overlay == Overlay::None,
        );
        f.render_widget(Line::styled(" Enter Apply   Esc Cancel", dim), keys);
    } else if let Some(confirm) = &outline.confirm {
        let inner = Block::new()
            .padding(ratatui::widgets::Padding::horizontal(1))
            .inner(body);
        f.render_widget(
            Paragraph::new(
                confirm
                    .lines()
                    .into_iter()
                    .map(|line| Line::styled(line, text))
                    .collect::<Vec<_>>(),
            )
            .wrap(ratatui::widgets::Wrap { trim: true }),
            inner,
        );
        f.render_widget(
            Line::styled(" Enter Delete everywhere   Esc Cancel", dim),
            keys,
        );
    } else if let Some(draft) = &mut outline.draft {
        draw_draft(
            f,
            &mut draft.editor,
            body,
            text,
            focused && app.overlay == Overlay::None,
        );
        let hint = match (&draft.warning, &draft.label) {
            (Some(warning), _) => vec![
                Line::styled(format!(" {}", warning.short()), accent),
                Line::styled(" Enter Save anyway   Esc Keep editing", dim),
            ],
            (None, Some(label)) => vec![Line::styled(
                format!(" New child of {label} · Enter Save   Esc Cancel"),
                dim,
            )],
            (None, None) => vec![Line::styled(" Enter Save   Esc Cancel", dim)],
        };
        f.render_widget(Paragraph::new(hint), keys);
    } else if let Some(lines) = &outline.details {
        f.render_widget(
            Paragraph::new(
                lines
                    .iter()
                    .skip(outline.details_scroll)
                    .take(usize::from(body.height))
                    .map(|line| Line::styled(line.as_str(), text))
                    .collect::<Vec<_>>(),
            ),
            body,
        );
        let hint = if outline.routes.is_empty() {
            " ↑↓ Scroll   # Tag   F Field   G Schema   O Links   B Backlinks   Esc Back"
        } else if outline.details_page > 0 || outline.details_has_more {
            " ↑↓ Scroll   PgUp PgDn Pages   1-9 Open   # Tag   F Field   Esc Back"
        } else {
            " ↑↓ Scroll   1-9 Open a location   # Tag   F Field   O Links   Esc Back"
        };
        f.render_widget(Line::styled(hint, dim), keys);
    } else {
        let inner = Block::new()
            .padding(ratatui::widgets::Padding::horizontal(1))
            .inner(body);
        if outline.rows.is_empty() {
            let empty = if outline.location.query.is_some() {
                "No matching notes."
            } else if outline.location.unfiled {
                "Nothing is unfiled. Every note has a place."
            } else if outline.location.parent.is_none() {
                "No pages yet."
            } else {
                "No notes here yet."
            };
            f.render_widget(Line::styled(empty, dim), inner);
        } else {
            let height = usize::from(inner.height);
            let first = outline
                .location
                .selected
                .saturating_sub(height.saturating_sub(1));
            for (index, row) in outline.rows.iter().enumerate().skip(first).take(height) {
                let y = inner.y + to_u16(index - first);
                let line = Rect::new(inner.x, y, inner.width, 1);
                app.commonplace.note_hits.push((line, index));
                let (marker, style) = if index == outline.location.selected {
                    ("› ", accent.bg(theme.sel))
                } else {
                    ("  ", text)
                };
                let bullet = if row.has_children { "▸ " } else { "• " };
                let display = match parse_note_body(&row.body) {
                    ParsedNote::Plain(_) => {
                        match super::read::epub_capture::outline_line(&row.body) {
                            Some((words, source)) => format!("{} · {source}", note_title(&words)),
                            None => note_title(&row.body).to_owned(),
                        }
                    }
                    ParsedNote::Valid {
                        visible_text,
                        reference,
                        ..
                    } => format!(
                        "{} · {}",
                        note_title(&visible_text),
                        reference.source_line()
                    ),
                    ParsedNote::Invalid { visible_text, .. } => {
                        format!("{} · Unresolved source", note_title(&visible_text))
                    }
                };
                f.render_widget(
                    Line::styled(format!("{marker}{bullet}{display}"), style),
                    line,
                );
            }
        }
        let create = if outline.location.parent.is_none() {
            "N New page"
        } else {
            "N New note"
        };
        let lines = if let Some(placing) = &outline.placing {
            vec![
                Line::styled(
                    format!(" Placing {} · Enter places it below", placing.title),
                    accent,
                ),
                Line::styled(" ←↑↓→ Choose a spot   P Pages   T Today   Esc Cancel", dim),
            ]
        } else {
            vec![
                Line::styled(
                    format!(" {create}   Enter Edit   ←↑↓→ Navigate   P Pages   T Today"),
                    dim,
                ),
                Line::styled(
                    if outline.inspector.shown() {
                        " I Close details   1-9 Open   PgUp PgDn Details   # Tag   @ Link   F Field"
                    } else {
                        " / Search   S Save search   R Run   I Details   # Tag   @ Link   Del Remove"
                    },
                    dim,
                ),
            ]
        };
        f.render_widget(Paragraph::new(lines), keys);
    }
}

pub(super) fn draw_draft(
    f: &mut Frame,
    editor: &mut Editor,
    area: Rect,
    style: Style,
    focused: bool,
) {
    let area = Block::new()
        .padding(ratatui::widgets::Padding::horizontal(1))
        .inner(area);
    if area.is_empty() {
        return;
    }
    let rows = editor.layout(usize::from(area.width));
    let (row, col) = editor.cursor_vis(&rows);
    let height = usize::from(area.height);
    if row < editor.scroll {
        editor.scroll = row;
    } else if row >= editor.scroll + height {
        editor.scroll = row + 1 - height;
    }
    let lines: Vec<_> = rows
        .iter()
        .skip(editor.scroll)
        .take(height)
        .map(|row| {
            let text: String = editor.lines[row.line]
                .chars()
                .skip(row.start)
                .take(row.end - row.start)
                .collect();
            Line::styled(text, style)
        })
        .collect();
    f.render_widget(Paragraph::new(lines), area);
    if focused {
        f.set_cursor_position((
            area.x + to_u16(col).min(area.width - 1),
            area.y + to_u16(row - editor.scroll),
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_save_in_a_new_library_is_remembered_past_checkpoints_and_reopening() {
        let home = tempfile::tempdir().unwrap();
        let library = home.path().join("Commonplace");
        let mut desk = CommonplaceDesk::default();
        desk.set_paths(library.clone(), home.path().join("cache"));
        let note = |desk: &mut CommonplaceDesk, text: &str| {
            let store = desk.open_store().unwrap();
            store
                .create_note_with_text(grimoire_brain::model::Place::default(), text)
                .unwrap();
        };
        note(&mut desk, "First");
        let long_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(400 * 86_400);
        for entry in fs::read_dir(library.join("store/journal")).unwrap() {
            let file = fs::File::options()
                .write(true)
                .open(entry.unwrap().path())
                .unwrap();
            file.set_modified(long_ago).unwrap();
        }
        for text in ["Second", "Third"] {
            assert!(desk.idle_checkpoint(0).unwrap());
            note(&mut desk, text);
        }
        assert!(desk.idle_checkpoint(0).unwrap());
        desk.store = None;
        let (last, graded) = desk.open_store().unwrap().last_studied().unwrap().unwrap();
        let long_ago = chrono::DateTime::<chrono::Utc>::from(long_ago).timestamp();
        assert_eq!((last, graded), (long_ago, false));
    }

    #[test]
    fn old_brain_folder_moves_to_commonplace_once() {
        let home = tempfile::tempdir().unwrap();
        let old_store = home.path().join("Documents/Brain");
        let store = home.path().join("Documents/Commonplace");
        let old_cache = home.path().join(".cache/grimoire/brain");
        let cache = home.path().join(".cache/grimoire/commonplace");
        fs::create_dir_all(&old_store).unwrap();
        fs::create_dir_all(&old_cache).unwrap();
        fs::write(old_store.join("x.loro"), "original").unwrap();
        fs::write(old_cache.join("marker"), "original cache").unwrap();

        for second_open in [false, true] {
            if second_open {
                fs::create_dir(&old_store).unwrap();
                fs::create_dir(&old_cache).unwrap();
                fs::write(old_store.join("x.loro"), "other notes").unwrap();
                fs::write(old_cache.join("marker"), "other cache").unwrap();
            }
            let mut desk = CommonplaceDesk::default();
            desk.set_paths(store.clone(), cache.clone());
            assert_eq!(
                desk.open_store().unwrap().library_root().unwrap(),
                store.as_path()
            );
            assert_eq!(
                fs::read_to_string(store.join("x.loro")).unwrap(),
                "original"
            );
            assert_eq!(
                fs::read_to_string(cache.join("marker")).unwrap(),
                "original cache"
            );
            if second_open {
                assert_eq!(
                    fs::read_to_string(old_store.join("x.loro")).unwrap(),
                    "other notes"
                );
                assert_eq!(
                    fs::read_to_string(old_cache.join("marker")).unwrap(),
                    "other cache"
                );
            } else {
                assert!(!old_store.exists());
                assert!(!old_cache.exists());
            }
        }
    }

    #[test]
    fn desk_view_labels_follow_the_logo() {
        assert_eq!(
            DeskView::MAIN.map(DeskView::label),
            ["Write", "read", "Outline", "Study"]
        );
    }

    #[cfg(target_os = "linux")]
    std::thread_local! {
        static SUSPEND_READ_EPUB_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    #[cfg(target_os = "linux")]
    pub(super) fn record_suspend_read_epub() {
        SUSPEND_READ_EPUB_CALLS.with(|c| c.set(c.get() + 1));
    }

    fn test_app(dir: &std::path::Path) -> App {
        grimoire_core::project::scaffold(dir).unwrap();
        let project = grimoire_core::project::Project::load(dir).unwrap();
        let mut app = App::new(project).unwrap();
        app.commonplace
            .set_paths(dir.join("Commonplace"), dir.join("cache"));
        app
    }

    #[cfg(target_os = "linux")]
    fn dummy_edition_key(store: &mut PagedBrain) -> grimoire_brain::library::EditionKey {
        let edition = grimoire_brain::library::Edition::new(
            grimoire_brain::library::bibliography_for_work(
                grimoire_brain::model::Builtin::Book,
                "Field Guide",
                &[],
            ),
            0,
        );
        store.create_work(Place::default(), edition).unwrap()
    }

    #[cfg(target_os = "linux")]
    fn sample_pdf_reference(
        edition: grimoire_brain::library::EditionKey,
        sha256: &str,
    ) -> grimoire_brain::pdf_reference::PdfSourceReference {
        use grimoire_brain::pdf_reference::{
            PdfSourceDisplay, PdfSourceReference, PdfSourceTarget, RECORD_VERSION,
        };
        PdfSourceReference {
            version: RECORD_VERSION,
            target: PdfSourceTarget {
                edition,
                media_sha256: sha256.to_owned(),
                page_index: 0,
            },
            display: PdfSourceDisplay {
                title: "Field Guide".into(),
                credits: "Mira Rao".into(),
                page_label: Some("1".into()),
                page_count: Some(1),
                quote: Some("Original quote".into()),
            },
            anchor: None,
        }
    }

    #[test]
    fn rc36_cr242_012_pair_command_cancels_pending_openings_on_view_change() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut app = test_app(dir.path());
        app.pair.available = true;
        app.pair.mode = super::super::pair::Mode::Pair;
        app.pair.saved = Some(super::super::pair::Layout::pair(
            DeskView::Write,
            DeskView::Outline,
        ));
        app.desk_view = DeskView::Write;
        app.pair.queue_screen_edit(
            super::super::pair::Command::OpenBeside(DeskView::Read),
            DeskView::Write,
        );
        assert_eq!(app.pair.edits_waiting_for_screens.len(), 1);

        // Switching focus to Outline via pair_command changes self.desk_view
        // and must cancel stale pending openings queued from Write.
        app.pair_command(super::super::pair::Command::ReplaceWith(DeskView::Study));
        assert_eq!(app.desk_view, DeskView::Study);
        assert!(
            app.pair.edits_waiting_for_screens.is_empty(),
            "pair_command must cancel pending openings when the active view changes"
        );
    }

    #[test]
    fn rc36_rb253_011_switch_desk_view_blocked_by_markdown_export_modal_in_solo_mode() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut app = test_app(dir.path());
        app.switch_desk_view(DeskView::Outline);
        app.open_brain_markdown_export();
        assert!(app.commonplace.markdown_export.is_some());
        assert_eq!(app.pair.mode, super::super::pair::Mode::Solo);

        app.switch_desk_view(DeskView::Write);
        assert_eq!(
            app.desk_view,
            DeskView::Outline,
            "switch_desk_view must not leave Outline while Markdown export modal is open in Solo mode"
        );
    }

    #[test]
    fn rc36_cr253_007_export_modal_opens_outline_notes_help() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut app = test_app(dir.path());
        app.switch_desk_view(DeskView::Outline);
        app.run_connection_action(ConnectionAction::EditQuery);
        assert_eq!(app.help_context(), "outline-connections");

        app.open_brain_markdown_export();
        assert!(app.commonplace.markdown_export_modal_open());
        assert_eq!(
            app.help_context(),
            "outline-notes",
            "F1 with the Markdown export prompt active must open outline-notes, not outline-connections"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn rc36_cr249_027_commonplace_paste_routes_to_pdf_edit() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut app = test_app(dir.path());
        app.switch_desk_view(DeskView::Outline);
        let store = app.commonplace.open_store().unwrap();
        let note = store
            .create_note_with_text(Place::default(), "Note")
            .unwrap();
        let reference = sample_pdf_reference(dummy_edition_key(store), "abc");
        let form = super::super::read::pdf::capture::CaptureForm::for_existing(
            note, "Before ", &reference,
        );
        app.commonplace.outline.as_mut().unwrap().pdf_edit = Some(form);

        app.commonplace.paste("pasted text");
        let (editor, _) = app
            .commonplace
            .outline
            .as_mut()
            .unwrap()
            .pdf_edit
            .as_mut()
            .unwrap()
            .active_editor();
        assert!(
            editor.text().contains("pasted text"),
            "CommonplaceDesk::paste must route pasted text into outline.pdf_edit, got: {}",
            editor.text()
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn rc36_cr249_028_open_selected_pdf_source_clears_stale_pdf_chooser() {
        // Media staging tests share one Commonplace staging lock; take turns.
        let _serial = crate::pdf_reader::PDF_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        use grimoire_brain::bounded_store::{MediaDestination, MediaImport};
        use grimoire_brain::library::filing::stage_local_media;
        use grimoire_brain::library::{Edition, bibliography_for_work};
        use grimoire_brain::pdf_reference::compose_note_body;
        use std::sync::atomic::AtomicBool;

        let dir = tempfile::TempDir::new().unwrap();
        let mut app = test_app(dir.path());
        app.switch_desk_view(DeskView::Outline);
        let date = app.commonplace.outline.as_ref().unwrap().date;
        let pdf1 = dir.path().join("one.pdf");
        let pdf2 = dir.path().join("two.pdf");
        let minimal_pdf = b"%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Count 1/Kids[3 0 R]>>endobj\n3 0 obj<</Type/Page/MediaBox[0 0 200 200]/Parent 2 0 R>>endobj\nxref\n0 4\n0000000000 65535 f \n0000000009 00000 n \n0000000058 00000 n \n0000000115 00000 n \ntrailer<</Size 4/Root 1 0 R>>\nstartxref\n182\n%%EOF\n";
        let minimal_pdf_2 = b"%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Count 1/Kids[3 0 R]>>endobj\n3 0 obj<</Type/Page/MediaBox[0 0 201 201]/Parent 2 0 R>>endobj\nxref\n0 4\n0000000000 65535 f \n0000000009 00000 n \n0000000058 00000 n \n0000000115 00000 n \ntrailer<</Size 4/Root 1 0 R>>\nstartxref\n182\n%%EOF\n";
        std::fs::write(&pdf1, minimal_pdf).unwrap();
        std::fs::write(&pdf2, minimal_pdf_2).unwrap();

        let library = dir.path().join("Commonplace");
        let staged1 = stage_local_media(
            &library,
            dir.path(),
            &pdf1,
            &AtomicBool::new(false),
            |_, _| {},
        )
        .unwrap();
        let store = app.commonplace.open_store().unwrap();
        let edition = Edition::new(
            bibliography_for_work(grimoire_brain::model::Builtin::Book, "Field Guide", &[]),
            0,
        );
        let MediaImport::Saved { key, media: m1, .. } = store
            .import_media_staged(MediaDestination::New(edition), &staged1, false)
            .unwrap()
        else {
            panic!("expected saved first PDF");
        };
        drop(staged1);
        let staged2 = stage_local_media(
            &library,
            dir.path(),
            &pdf2,
            &AtomicBool::new(false),
            |_, _| {},
        )
        .unwrap();
        let _ = store
            .import_media_staged(MediaDestination::Existing(key), &staged2, false)
            .unwrap();
        drop(staged2);

        let today = store.ensure_today(date).unwrap();
        let reference = sample_pdf_reference(key, &m1.sha256);
        let body = compose_note_body("Note on page 1", &reference).unwrap();
        store
            .create_note_with_text(
                Place {
                    parent: Some(today),
                    after: None,
                },
                &body,
            )
            .unwrap();

        // Open Read and trigger the 2-PDF attachment chooser so read.pdf.has_panel() is true.
        app.switch_desk_view(DeskView::Read);
        app.on_desk_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        app.on_desk_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(
            app.commonplace.read.has_panel(),
            "precondition: Read should have the PDF attachment chooser open"
        );

        // Switch to Outline and open the selected PDF source directly.
        app.switch_desk_view(DeskView::Outline);
        app.open_selected_pdf_source(false);
        assert_eq!(app.desk_view, DeskView::Read);
        assert!(
            !app.commonplace.read.has_panel(),
            "open_selected_pdf_source must clear stale ReadPdf chooser/review overlays"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn rc36_rb249_003_open_today_and_prepare_paired_view_preserve_source_edit() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut app = test_app(dir.path());
        app.switch_desk_view(DeskView::Outline);
        let store = app.commonplace.open_store().unwrap();
        let note = store
            .create_note_with_text(Place::default(), "Note")
            .unwrap();
        let reference = sample_pdf_reference(dummy_edition_key(store), "abc");
        let form = super::super::read::pdf::capture::CaptureForm::for_existing(
            note,
            "In progress",
            &reference,
        );
        app.commonplace.outline.as_mut().unwrap().pdf_edit = Some(form);

        let tomorrow = app.commonplace.outline.as_ref().unwrap().date + chrono::Duration::days(1);
        let _ = app.commonplace.open_today(tomorrow).unwrap();
        assert!(
            app.commonplace.outline.as_ref().unwrap().pdf_edit.is_some(),
            "open_today must not replace outline while a source edit form is open"
        );

        app.pair.outline_ready = false;
        app.prepare_paired_view(DeskView::Outline).unwrap();
        assert!(
            app.commonplace.outline.as_ref().unwrap().pdf_edit.is_some(),
            "prepare_paired_view must not overwrite outline while a source edit form is open"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn nrev_142_004_pending_source_edit_blocks_quit_and_project_switch() {
        use grimoire_brain::epub_reference::{
            EpubLocator, EpubPlace, EpubSourceDisplay, EpubSourceReference, EpubSourceTarget,
            RECORD_VERSION, compose_note_body,
        };
        // 1. PDF Shift-E edit blocks try_quit after switching to Write in solo mode.
        let dir = tempfile::TempDir::new().unwrap();
        let mut app = test_app(dir.path());
        app.switch_desk_view(DeskView::Outline);
        let (note, edition) = {
            let store = app.commonplace.open_store().unwrap();
            let note = store
                .create_note_with_text(Place::default(), "PDF note")
                .unwrap();
            (note, dummy_edition_key(store))
        };
        let pdf_ref = sample_pdf_reference(edition, "abc");
        let mut form =
            super::super::read::pdf::capture::CaptureForm::for_existing(note, "Draft", &pdf_ref);
        form.handle_key(KeyEvent::new(KeyCode::Char('!'), KeyModifiers::NONE));
        app.commonplace.outline.as_mut().unwrap().pdf_edit = Some(form);
        app.pair.mode = crate::app::pair::Mode::Solo;
        app.switch_desk_view(DeskView::Write);
        assert!(
            !app.try_quit(),
            "try_quit must be blocked while a PDF Shift-E form is open"
        );
        assert!(app.commonplace.outline.as_ref().unwrap().pdf_edit.is_some());

        // 2. EPUB Shift-E edit blocks try_quit and close_project_pane.
        let dir2 = tempfile::TempDir::new().unwrap();
        let mut app2 = test_app(dir2.path());
        app2.switch_desk_view(DeskView::Outline);
        let (epub_note, epub_body) = {
            let store = app2.commonplace.open_store().unwrap();
            let edition = dummy_edition_key(store);
            let reference = EpubSourceReference {
                version: RECORD_VERSION,
                target: EpubSourceTarget {
                    edition,
                    media_sha256: "b".repeat(64),
                },
                display: EpubSourceDisplay {
                    title: "Field Guide".into(),
                    credits: "Mira Rao".into(),
                    section: Some("Chapter 1".into()),
                    quote: Some("Passage".into()),
                },
                locator: EpubLocator {
                    locator_version: 1,
                    start: EpubPlace {
                        href: "ch1.xhtml".into(),
                        version: 1,
                        block: 0,
                        grapheme: 0,
                        element: vec![0],
                        cfi: None,
                        before: String::new(),
                        excerpt: "Passage".into(),
                        after: String::new(),
                    },
                    span: None,
                },
                capture: String::new(),
            };
            let body = compose_note_body("EPUB draft", &reference).unwrap();
            let node = store
                .create_note_with_text(Place::default(), &body)
                .unwrap();
            (node, body)
        };
        assert!(app2.edit_epub_source(epub_note, &epub_body));
        app2.on_outline_epub_edit_key(KeyEvent::new(KeyCode::Char('!'), KeyModifiers::NONE));
        assert!(
            !app2.try_quit(),
            "try_quit must be blocked while an EPUB Shift-E form is open"
        );
        app2.commonplace.side_visible = true;
        app2.commonplace.close_project_pane();
        assert!(
            app2.commonplace.side_visible,
            "close_project_pane must not discard an open EPUB Shift-E form"
        );
        assert!(
            app2.commonplace
                .outline
                .as_ref()
                .unwrap()
                .epub_edit
                .is_some()
        );
    }

    #[test]
    fn nrev_142_005_palette_refuses_replacing_open_field_prompt_and_query() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut app = test_app(dir.path());
        app.switch_desk_view(DeskView::Outline);
        let date = app.commonplace.outline.as_ref().unwrap().date;
        let note = {
            let store = app.commonplace.open_store().unwrap();
            let today = store.ensure_today(date).unwrap();
            store
                .create_note_with_text(
                    Place {
                        parent: Some(today),
                        after: None,
                    },
                    "Typed note",
                )
                .unwrap()
        };
        {
            let (Some(store), Some(outline)) =
                (&mut app.commonplace.store, &mut app.commonplace.outline)
            else {
                panic!("store and outline");
            };
            let loc = outline.location.clone();
            outline.load(store, loc).unwrap();
        }
        // 1. Open Types and fields with an active prompt and typed prose.
        app.run_connection_action(ConnectionAction::TypesAndFields);
        {
            let panel = app
                .commonplace
                .outline
                .as_mut()
                .unwrap()
                .panel
                .as_mut()
                .unwrap();
            panel.ask(connections::Purpose::Type(note), "NewType");
        }
        app.run_connection_action(ConnectionAction::EditQuery);
        let panel = app
            .commonplace
            .outline
            .as_ref()
            .unwrap()
            .panel
            .as_ref()
            .unwrap();
        assert!(
            panel.ask.is_some(),
            "EditQuery must not replace an open panel prompt"
        );
        assert_eq!(
            panel.ask.as_ref().unwrap().editor.text(),
            "NewType",
            "typed prompt prose must survive blocked EditQuery"
        );
        // 2. Open EditQuery, type a partial query, and verify reopening EditQuery refuses.
        app.commonplace.outline.as_mut().unwrap().panel = None;
        app.run_connection_action(ConnectionAction::EditQuery);
        if let connections::View::Query(query) = &mut app
            .commonplace
            .outline
            .as_mut()
            .unwrap()
            .panel
            .as_mut()
            .unwrap()
            .view
        {
            query.editor.insert_str("partial query");
        } else {
            panic!("expected Query view");
        }
        app.run_connection_action(ConnectionAction::EditQuery);
        if let connections::View::Query(query) = &app
            .commonplace
            .outline
            .as_ref()
            .unwrap()
            .panel
            .as_ref()
            .unwrap()
            .view
        {
            assert_eq!(
                query.editor.text(),
                "partial query",
                "reopening EditQuery must not lose the partially typed query"
            );
        } else {
            panic!("expected Query view to remain open");
        }
    }

    #[test]
    fn rc36_cr250_078_save_reselects_saved_placement_when_note_appears_twice() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut app = test_app(dir.path());
        app.switch_desk_view(DeskView::Outline);
        let date = app.commonplace.outline.as_ref().unwrap().date;
        let store = app.commonplace.open_store().unwrap();
        let today = store.ensure_today(date).unwrap();
        let note = store
            .create_note_with_text(
                Place {
                    parent: Some(today),
                    after: None,
                },
                "Repeated",
            )
            .unwrap();
        let _ = store.place_existing(note, Some(today), None).unwrap();

        // Reload outline and select the second occurrence (index 1) of the same node.
        let second_placement = {
            let (Some(store), Some(outline)) =
                (&mut app.commonplace.store, &mut app.commonplace.outline)
            else {
                panic!("store and outline");
            };
            let loc = outline.location.clone();
            outline.load(store, loc).unwrap();
            assert!(outline.rows.len() >= 2, "expected two placements of note");
            assert_eq!(outline.rows[0].id, note);
            assert_eq!(outline.rows[1].id, note);
            outline.location.selected = 1;
            outline.placements[1].expect("second row placement")
        };

        // Open edit draft on the second placement and save.
        app.commonplace.browse(KeyCode::Enter, false).unwrap();
        app.commonplace
            .outline
            .as_mut()
            .unwrap()
            .draft
            .as_mut()
            .unwrap()
            .editor
            .insert_str(" edited");
        app.commonplace.save().unwrap();

        let outline = app.commonplace.outline.as_ref().unwrap();
        assert_eq!(
            outline
                .placements
                .get(outline.location.selected)
                .copied()
                .flatten(),
            Some(second_placement),
            "saving a draft on the second placement must keep that placement selected"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn rc36_rb251_003_has_active_desk_editor_includes_source_edit() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut app = test_app(dir.path());
        app.switch_desk_view(DeskView::Outline);
        let store = app.commonplace.open_store().unwrap();
        let note = store
            .create_note_with_text(Place::default(), "Note")
            .unwrap();
        let reference = sample_pdf_reference(dummy_edition_key(store), "abc");
        app.commonplace.outline.as_mut().unwrap().pdf_edit = Some(
            super::super::read::pdf::capture::CaptureForm::for_existing(note, "Edit", &reference),
        );
        assert!(
            app.has_active_desk_editor(),
            "has_active_desk_editor must return true while outline.pdf_edit is open"
        );
    }

    #[test]
    fn rc36_cr242_011_switch_desk_view_prepares_paired_view_when_returning_from_solo() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut app = test_app(dir.path());
        app.pair.available = true;
        app.pair.mode = super::super::pair::Mode::Solo;
        app.pair.saved = Some(super::super::pair::Layout::pair(
            DeskView::Write,
            DeskView::Outline,
        ));
        app.pair.outline_ready = false;
        app.desk_view = DeskView::Study;
        assert!(app.commonplace.outline.is_none());

        app.switch_desk_view(DeskView::Outline);
        assert_eq!(app.desk_view, DeskView::Outline);
        assert!(
            app.commonplace.outline.is_some(),
            "returning to a saved pair from Solo must prepare the paired Outline view"
        );
    }

    #[test]
    fn rc36_cr214_038_open_today_date_rollover_resets_pair_outline_ready() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut app = test_app(dir.path());
        app.switch_desk_view(DeskView::Outline);
        // Backdate the open outline so switching back to Outline triggers a Today rollover.
        let yesterday = Local::now().date_naive() - chrono::Duration::days(1);
        app.commonplace.outline.as_mut().unwrap().date = yesterday;
        app.pair.outline_ready = true;
        app.switch_desk_view(DeskView::Write);

        app.switch_desk_view(DeskView::Outline);
        assert!(
            !app.pair.outline_ready,
            "replacing Outline with Today must clear pair.outline_ready"
        );
    }

    #[test]
    fn rc36_cr214_010_prepare_paired_view_clears_side_visible_when_taking_other_outline() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut app = test_app(dir.path());
        app.toggle_outline_beside();
        assert!(app.commonplace.side_visible);
        assert!(app.commonplace.other_outline.is_some());

        app.pair.outline_ready = false;
        app.prepare_paired_view(DeskView::Outline).unwrap();
        assert!(
            !app.commonplace.side_visible,
            "taking other_outline into paired Outline must clear side_visible"
        );
        assert_eq!(
            app.commonplace.side_area,
            Rect::default(),
            "taking other_outline into paired Outline must clear side_area"
        );
    }

    #[test]
    fn rc36_cr214_039_apply_pair_command_blocked_when_pair_modal_is_open() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut app = test_app(dir.path());
        app.pair.available = true;
        app.pair.mode = super::super::pair::Mode::Pair;
        app.pair.saved = Some(super::super::pair::Layout::pair(
            DeskView::Write,
            DeskView::Outline,
        ));
        app.desk_view = DeskView::Write;
        app.open_help(None);
        assert!(app.pair_modal());

        app.pair_command(super::super::pair::Command::ReplaceWith(DeskView::Study));
        assert_eq!(
            app.desk_view,
            DeskView::Write,
            "apply_pair_command must not execute while pair_modal() is true"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn rc36_cr214_040_apply_pair_command_suspends_epub_when_read_becomes_hidden() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut app = test_app(dir.path());
        app.pair.available = true;
        app.pair.mode = super::super::pair::Mode::Pair;
        app.pair.saved = Some(super::super::pair::Layout::pair(
            DeskView::Read,
            DeskView::Write,
        ));
        app.desk_view = DeskView::Read;
        SUSPEND_READ_EPUB_CALLS.with(|c| c.set(0));

        app.apply_pair_command(super::super::pair::Command::ReplaceWith(DeskView::Outline));
        assert_eq!(
            SUSPEND_READ_EPUB_CALLS.with(|c| c.get()),
            1,
            "replacing Read in a pair must suspend any active EPUB reader"
        );
    }

    /// A tab that is behind another is still open: the book in it stays as it is.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_book_behind_a_tab_stays_open_until_its_view_closes() {
        use super::super::pair::{Command, Layout, Mode};
        let dir = tempfile::TempDir::new().unwrap();
        let mut app = test_app(dir.path());
        app.pair.available = true;
        app.pair.mode = Mode::Pair;
        app.pair.saved = Some(Layout::pair(DeskView::Read, DeskView::Write));
        app.desk_view = DeskView::Read;
        SUSPEND_READ_EPUB_CALLS.with(|c| c.set(0));
        app.apply_pair_command(Command::NextShow);
        app.switch_desk_view(DeskView::Write);
        assert!(!app.desk_view_visible(DeskView::Read), "it is behind Write");
        assert_eq!(SUSPEND_READ_EPUB_CALLS.with(|c| c.get()), 0);
        app.switch_desk_view(DeskView::Read);
        app.apply_pair_command(Command::Close);
        assert_eq!(SUSPEND_READ_EPUB_CALLS.with(|c| c.get()), 1);
    }

    #[test]
    fn rc36_n142_002_panel_editor_routes_paste_and_counts_as_active_desk_editor() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut app = test_app(dir.path());
        app.switch_desk_view(DeskView::Outline);
        let date = app.commonplace.outline.as_ref().unwrap().date;
        let store = app.commonplace.open_store().unwrap();
        let today = store.ensure_today(date).unwrap();
        store
            .create_note_with_text(
                Place {
                    parent: Some(today),
                    after: None,
                },
                "Anchor",
            )
            .unwrap();
        {
            let (Some(store), Some(outline)) =
                (&mut app.commonplace.store, &mut app.commonplace.outline)
            else {
                panic!("store and outline");
            };
            let loc = outline.location.clone();
            outline.load(store, loc).unwrap();
        }

        app.run_connection_action(ConnectionAction::AddType);
        assert!(
            app.has_active_desk_editor(),
            "has_active_desk_editor must return true when Connections panel prompt editor is open"
        );

        app.commonplace.paste("Concept");
        let text = app
            .commonplace
            .outline
            .as_mut()
            .unwrap()
            .panel
            .as_mut()
            .and_then(connections::Panel::editor)
            .expect("panel editor")
            .text();
        assert_eq!(
            text, "Concept",
            "CommonplaceDesk::paste must route pasted text into open Connections panel editor"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn rc36_n142_003_edit_history_routes_undo_redo_to_pdf_edit() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut app = test_app(dir.path());
        app.switch_desk_view(DeskView::Outline);
        let store = app.commonplace.open_store().unwrap();
        let note = store
            .create_note_with_text(Place::default(), "Note")
            .unwrap();
        let reference = sample_pdf_reference(dummy_edition_key(store), "abc");
        let mut form =
            super::super::read::pdf::capture::CaptureForm::for_existing(note, "Start", &reference);
        form.paste(" extra");
        app.commonplace.outline.as_mut().unwrap().pdf_edit = Some(form);

        app.commonplace.edit_history(false);
        let after_undo = app
            .commonplace
            .outline
            .as_mut()
            .unwrap()
            .pdf_edit
            .as_mut()
            .unwrap()
            .active_editor()
            .0
            .text();
        assert_eq!(
            after_undo, "Start",
            "edit_history(false) must undo inside outline.pdf_edit"
        );

        app.commonplace.edit_history(true);
        let after_redo = app
            .commonplace
            .outline
            .as_mut()
            .unwrap()
            .pdf_edit
            .as_mut()
            .unwrap()
            .active_editor()
            .0
            .text();
        assert_eq!(
            after_redo, "Start extra",
            "edit_history(true) must redo inside outline.pdf_edit"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn rc36_cr258_4954421300_edit_history_does_not_undo_placement_during_epub_edit() {
        use grimoire_brain::epub_reference::{
            EpubLocator, EpubPlace, EpubSourceDisplay, EpubSourceReference, EpubSourceTarget,
            RECORD_VERSION, compose_note_body,
        };

        let dir = tempfile::TempDir::new().unwrap();
        let mut app = test_app(dir.path());
        app.switch_desk_view(DeskView::Outline);
        let date = app.commonplace.outline.as_ref().unwrap().date;
        let (note, epub_body, undo) = {
            let store = app.commonplace.open_store().unwrap();
            let today = store.ensure_today(date).unwrap();
            let edition = dummy_edition_key(store);
            let reference = EpubSourceReference {
                version: RECORD_VERSION,
                target: EpubSourceTarget {
                    edition,
                    media_sha256: "a".repeat(64),
                },
                display: EpubSourceDisplay {
                    title: "Field Guide".into(),
                    credits: "Mira Rao".into(),
                    section: Some("Chapter 1".into()),
                    quote: Some("Passage".into()),
                },
                locator: EpubLocator {
                    locator_version: 1,
                    start: EpubPlace {
                        href: "ch1.xhtml".into(),
                        version: 1,
                        block: 0,
                        grapheme: 0,
                        element: vec![0],
                        cfi: None,
                        before: String::new(),
                        excerpt: "Passage".into(),
                        after: String::new(),
                    },
                    span: None,
                },
                capture: String::new(),
            };
            let body = compose_note_body("EPUB note", &reference).unwrap();
            let note = store
                .create_note_with_text(
                    Place {
                        parent: Some(today),
                        after: None,
                    },
                    &body,
                )
                .unwrap();
            let placed = store.place_existing(note, Some(today), None).unwrap();
            (note, body, placed.undo)
        };
        {
            let (Some(store), Some(outline)) =
                (&mut app.commonplace.store, &mut app.commonplace.outline)
            else {
                panic!("store and outline");
            };
            let loc = outline.location.clone();
            outline.load(store, loc).unwrap();
            outline.last_change = undo.map(|u| (u, "placing EPUB note".to_owned()));
        }

        assert!(app.edit_epub_source(note, &epub_body));
        assert!(
            app.commonplace
                .outline
                .as_ref()
                .unwrap()
                .epub_edit
                .is_some()
        );
        assert!(
            app.commonplace
                .outline
                .as_ref()
                .unwrap()
                .last_change
                .is_some()
        );

        let before = app
            .commonplace
            .outline
            .as_mut()
            .unwrap()
            .epub_edit
            .as_mut()
            .unwrap()
            .active_text();
        app.commonplace.paste("Z");
        let typed = app
            .commonplace
            .outline
            .as_mut()
            .unwrap()
            .epub_edit
            .as_mut()
            .unwrap()
            .active_text();
        assert_ne!(
            typed, before,
            "precondition: the paste reached the EPUB form"
        );
        app.undo_desk_input(false);
        assert_eq!(
            app.commonplace
                .outline
                .as_mut()
                .unwrap()
                .epub_edit
                .as_mut()
                .unwrap()
                .active_text(),
            before,
            "Undo while the EPUB source editor is open must undo the typing in its form"
        );
        assert!(
            app.commonplace
                .outline
                .as_ref()
                .unwrap()
                .last_change
                .is_some(),
            "Undo while EPUB source editor is open must not fall through and undo a background placement"
        );
        assert!(
            app.msg.is_empty(),
            "Undo while EPUB source editor is open must not report a placement undo, got: {}",
            app.msg
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn rc36_cr258_4954421311_failed_pdf_open_or_reattach_preserves_existing_pdf_reader() {
        // Media staging tests share one Commonplace staging lock; take turns.
        let _serial = crate::pdf_reader::PDF_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        use grimoire_brain::bounded_store::{MediaDestination, MediaImport};
        use grimoire_brain::library::filing::stage_local_media;
        use grimoire_brain::library::{Edition, bibliography_for_work};
        use grimoire_brain::pdf_reference::compose_note_body;
        use std::sync::atomic::AtomicBool;

        let dir = tempfile::TempDir::new().unwrap();
        let mut app = test_app(dir.path());
        app.switch_desk_view(DeskView::Outline);
        let date = app.commonplace.outline.as_ref().unwrap().date;

        let valid_pdf = b"%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Count 1/Kids[3 0 R]>>endobj\n3 0 obj<</Type/Page/MediaBox[0 0 200 200]/Parent 2 0 R>>endobj\nxref\n0 4\n0000000000 65535 f \n0000000009 00000 n \n0000000058 00000 n \n0000000115 00000 n \ntrailer<</Size 4/Root 1 0 R>>\nstartxref\n182\n%%EOF\n";
        let pdf1 = dir.path().join("good.pdf");
        let pdf2 = dir.path().join("alt.pdf");
        std::fs::write(&pdf1, valid_pdf).unwrap();
        let mut valid_pdf2 = valid_pdf.to_vec();
        valid_pdf2.extend_from_slice(b"% alt\n");
        std::fs::write(&pdf2, &valid_pdf2).unwrap();

        let library = dir.path().join("Commonplace");
        let staged1 = stage_local_media(
            &library,
            dir.path(),
            &pdf1,
            &AtomicBool::new(false),
            |_, _| {},
        )
        .unwrap();
        let ref1 = {
            let store = app.commonplace.open_store().unwrap();
            let ed1 = Edition::new(
                bibliography_for_work(grimoire_brain::model::Builtin::Book, "Good Book", &[]),
                0,
            );
            let MediaImport::Saved {
                key: k1, media: m1, ..
            } = store
                .import_media_staged(MediaDestination::New(ed1), &staged1, false)
                .unwrap()
            else {
                panic!("expected saved PDF 1");
            };
            drop(staged1);
            sample_pdf_reference(k1, &m1.sha256)
        };

        // Open good PDF in Read so Read has an active PDF book.
        {
            let store = app.commonplace.store.as_mut().unwrap();
            app.commonplace
                .read
                .pdf
                .open_at_source(store, &ref1)
                .unwrap();
        }
        assert!(
            app.pdf_book_open(),
            "precondition: good PDF is open in Read"
        );

        // Create a second edition with a PDF whose bytes we then remove so reattach fails.
        let staged2 = stage_local_media(
            &library,
            dir.path(),
            &pdf2,
            &AtomicBool::new(false),
            |_, _| {},
        )
        .unwrap();
        let sum = {
            let store = app.commonplace.store.as_mut().unwrap();
            let ed2 = Edition::new(
                bibliography_for_work(grimoire_brain::model::Builtin::Book, "Broken Book", &[]),
                0,
            );
            let MediaImport::Saved {
                key: k2, media: m2, ..
            } = store
                .import_media_staged(MediaDestination::New(ed2), &staged2, false)
                .unwrap()
            else {
                panic!("expected saved PDF 2");
            };
            drop(staged2);
            // Replace m2's hash path with a directory so ensure_media_available fails
            // inside open_for_reattach when restoring from the intact filed copy.
            let lib_root = store.library_root().unwrap().to_path_buf();
            let hash_path = lib_root.join("files").join(&m2.sha256);
            if hash_path.exists() {
                std::fs::remove_file(&hash_path).unwrap();
            }
            std::fs::create_dir(&hash_path).unwrap();

            // Create an Outline note pointing to k2 with a stale hash so Shift-R tries to open m2.
            let today = store.ensure_today(date).unwrap();
            let stale_ref = sample_pdf_reference(k2, &"0".repeat(64));
            let body = compose_note_body("Stale capture", &stale_ref).unwrap();
            store
                .create_note_with_text(
                    Place {
                        parent: Some(today),
                        after: None,
                    },
                    &body,
                )
                .unwrap();
            m2.sha256
        };
        {
            let (Some(store), Some(outline)) =
                (&mut app.commonplace.store, &mut app.commonplace.outline)
            else {
                panic!("store and outline");
            };
            let loc = outline.location.clone();
            outline.load(store, loc).unwrap();
        }

        app.open_selected_pdf_source(true);
        assert!(
            !app.msg.is_empty(),
            "precondition: reattach against missing PDF must report an error"
        );
        assert!(
            app.pdf_book_open(),
            "a failed PDF reattach must preserve the previously open PDF reader/capture"
        );
        // One that hasn't come from Google Drive yet isn't called missing.
        assert_ne!(app.msg, crate::app::read::STILL_THERE);
        app.commonplace.read.coming = [sum].into_iter().collect();
        app.open_selected_pdf_source(true);
        assert_eq!(app.msg, crate::app::read::STILL_THERE);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn cr262_4975348106_and_4975348115_open_source_keeps_the_readable_copy_notice() {
        use grimoire_brain::bounded_store::{MediaDestination, MediaImport, READABLE_COPY_DIFFERS};
        use grimoire_brain::library::filing::stage_local_media;
        use grimoire_brain::library::{Edition, bibliography_for_work};
        use grimoire_brain::pdf_reference::compose_note_body;
        use std::sync::atomic::AtomicBool;

        // reattach false: Open source on a current reference; true: the
        // reference's bytes changed and Shift-R reattaches to the edition's PDF.
        for reattach in [false, true] {
            let dir = tempfile::TempDir::new().unwrap();
            let mut app = test_app(dir.path());
            app.switch_desk_view(DeskView::Outline);
            let date = app.commonplace.outline.as_ref().unwrap().date;
            let valid_pdf = b"%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Count 1/Kids[3 0 R]>>endobj\n3 0 obj<</Type/Page/MediaBox[0 0 200 200]/Parent 2 0 R>>endobj\nxref\n0 4\n0000000000 65535 f \n0000000009 00000 n \n0000000058 00000 n \n0000000115 00000 n \ntrailer<</Size 4/Root 1 0 R>>\nstartxref\n182\n%%EOF\n";
            let pdf = dir.path().join("good.pdf");
            std::fs::write(&pdf, valid_pdf).unwrap();
            let library = dir.path().join("Commonplace");
            let staged = stage_local_media(
                &library,
                dir.path(),
                &pdf,
                &AtomicBool::new(false),
                |_, _| {},
            )
            .unwrap();
            {
                let store = app.commonplace.open_store().unwrap();
                let edition = Edition::new(
                    bibliography_for_work(grimoire_brain::model::Builtin::Book, "Good Book", &[]),
                    0,
                );
                let MediaImport::Saved { key, media, .. } = store
                    .import_media_staged(MediaDestination::New(edition), &staged, false)
                    .unwrap()
                else {
                    panic!("expected a saved PDF");
                };
                drop(staged);
                // A separate readable copy with other bytes; the saved file is intact.
                let readable = store
                    .media_attachments(key)
                    .unwrap()
                    .into_iter()
                    .find_map(|a| a.filed_path)
                    .expect("a readable copy under Books");
                let readable = library.join(readable);
                std::fs::remove_file(&readable).unwrap();
                std::fs::write(&readable, b"%PDF-1.4\n% a different readable copy\n").unwrap();
                let hash = if reattach {
                    "0".repeat(64)
                } else {
                    media.sha256.clone()
                };
                let reference = sample_pdf_reference(key, &hash);
                let today = store.ensure_today(date).unwrap();
                let body = compose_note_body("Captured", &reference).unwrap();
                store
                    .create_note_with_text(
                        Place {
                            parent: Some(today),
                            after: None,
                        },
                        &body,
                    )
                    .unwrap();
            }
            {
                let (Some(store), Some(outline)) =
                    (&mut app.commonplace.store, &mut app.commonplace.outline)
                else {
                    panic!("store and outline");
                };
                let loc = outline.location.clone();
                outline.load(store, loc).unwrap();
            }
            app.open_selected_pdf_source(reattach);
            assert_eq!(app.desk_view, DeskView::Read, "{}", app.msg);
            assert!(
                app.msg.contains(READABLE_COPY_DIFFERS),
                "reattach {reattach}: {:?}",
                app.msg
            );
        }
    }

    #[test]
    fn rc36_cr258_4954421285_paste_ignored_while_query_is_running() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut app = test_app(dir.path());
        app.switch_desk_view(DeskView::Outline);
        app.run_connection_action(ConnectionAction::EditQuery);
        app.commonplace.paste("return (?i) where type(?i, @Book).");
        {
            let panel = app
                .commonplace
                .outline
                .as_mut()
                .unwrap()
                .panel
                .as_mut()
                .expect("query panel");
            if let connections::View::Query(query) = &mut panel.view {
                query.set_running_for_test();
            } else {
                panic!("expected query view");
            }
        }
        assert!(
            !app.has_active_desk_editor(),
            "a running query must not report an active editable desk editor"
        );
        app.commonplace.paste(" MUTATED");
        let panel = app
            .commonplace
            .outline
            .as_ref()
            .unwrap()
            .panel
            .as_ref()
            .expect("query panel");
        let text = match &panel.view {
            connections::View::Query(query) => query.text(),
            _ => panic!("expected query view"),
        };
        assert_eq!(
            text, "return (?i) where type(?i, @Book).",
            "paste must not mutate the query text while a query is running"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn rc36_cr258_4958175119_open_pdf_source_keeps_open_pdf_review() {
        // Media staging tests share one Commonplace staging lock; take turns.
        let _serial = crate::pdf_reader::PDF_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        use crate::app::read::pdf::review::{MediaPurpose, MediaTarget};
        use crate::catalogue::review::stage_local_media;
        use grimoire_brain::bounded_store::{MediaDestination, MediaImport};
        use grimoire_brain::library::{Edition, bibliography_for_work};
        use grimoire_brain::pdf_reference::compose_note_body;
        use std::sync::atomic::AtomicBool;

        let dir = tempfile::TempDir::new().unwrap();
        let mut app = test_app(dir.path());
        app.switch_desk_view(DeskView::Outline);
        let date = app.commonplace.outline.as_ref().unwrap().date;

        let valid_pdf = b"%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Count 1/Kids[3 0 R]>>endobj\n3 0 obj<</Type/Page/MediaBox[0 0 200 200]/Parent 2 0 R>>endobj\nxref\n0 4\n0000000000 65535 f \n0000000009 00000 n \n0000000058 00000 n \n0000000115 00000 n \ntrailer<</Size 4/Root 1 0 R>>\nstartxref\n182\n%%EOF\n";
        let pdf_note = dir.path().join("note_source.pdf");
        let mut pdf_review_bytes = valid_pdf.to_vec();
        pdf_review_bytes.extend_from_slice(b"% review\n");
        let pdf_review = dir.path().join("review.pdf");
        std::fs::write(&pdf_note, valid_pdf).unwrap();
        std::fs::write(&pdf_review, &pdf_review_bytes).unwrap();

        let library = app.commonplace.commonplace_path();
        let staged_note = grimoire_brain::library::filing::stage_local_media(
            &library,
            dir.path(),
            &pdf_note,
            &AtomicBool::new(false),
            |_, _| {},
        )
        .unwrap();
        let (key, sha) = {
            let store = app.commonplace.open_store().unwrap();
            let ed = Edition::new(
                bibliography_for_work(grimoire_brain::model::Builtin::Book, "Note Book", &[]),
                0,
            );
            let MediaImport::Saved { key, media, .. } = store
                .import_media_staged(MediaDestination::New(ed), &staged_note, false)
                .unwrap()
            else {
                panic!("expected saved PDF");
            };
            drop(staged_note);
            let today = store.ensure_today(date).unwrap();
            let reference = sample_pdf_reference(key, &media.sha256);
            let body = compose_note_body("PDF capture note", &reference).unwrap();
            store
                .create_note_with_text(
                    Place {
                        parent: Some(today),
                        after: None,
                    },
                    &body,
                )
                .unwrap();
            (key, media.sha256)
        };
        let _ = (key, sha);

        // Open a PDF review in Read and type unsaved text into its filter/editor.
        let staged_review =
            stage_local_media(&library, &pdf_review, &AtomicBool::new(false)).unwrap();
        app.switch_desk_view(DeskView::Read);
        app.review_staged_media(
            MediaTarget {
                project: app.project.root.clone(),
                purpose: MediaPurpose::Add(None),
            },
            staged_review,
        );
        app.commonplace.read.paste("Unsaved Review Draft");
        assert!(
            app.commonplace.read.has_panel(),
            "precondition: PDF review should be open"
        );

        let render_read = |app: &mut App| -> String {
            let backend = ratatui::backend::TestBackend::new(120, 35);
            let mut terminal = ratatui::Terminal::new(backend).unwrap();
            let theme = app.theme.clone();
            terminal
                .draw(|f| {
                    let area = f.area();
                    crate::app::read::draw(f, app, area, &theme, None, true);
                })
                .unwrap();
            let buf = terminal.backend().buffer();
            let mut out = String::new();
            for y in 0..buf.area.height {
                for x in 0..buf.area.width {
                    out.push_str(buf[(x, y)].symbol());
                }
                out.push('\n');
            }
            out
        };
        assert!(
            render_read(&mut app).contains("Unsaved Review Draft"),
            "precondition: typed text is visible in the open PDF review"
        );

        // Switch to Outline and try opening the PDF note source.
        app.switch_desk_view(DeskView::Outline);
        {
            let (Some(store), Some(outline)) =
                (&mut app.commonplace.store, &mut app.commonplace.outline)
            else {
                panic!("store and outline");
            };
            let loc = outline.location.clone();
            outline.load(store, loc).unwrap();
        }
        app.open_selected_pdf_source(false);
        assert!(
            app.msg.contains("review"),
            "expected a notice telling the writer to finish or cancel the open PDF review, got: {}",
            app.msg
        );
        assert!(
            render_read(&mut app).contains("Unsaved Review Draft"),
            "opening a PDF note from Outline must keep the open PDF review and its unsaved text"
        );
    }

    /// The menu and Ctrl-K take back what Ctrl-Z does in the list and in
    /// Connections, where nothing is typed.
    #[test]
    fn undo_in_the_menu_takes_back_a_placement_and_a_connection() {
        use crate::palette::Action;

        let dir = tempfile::TempDir::new().unwrap();
        let mut app = test_app(dir.path());
        app.switch_desk_view(DeskView::Outline);
        assert!(app.unavailable_action(&Action::Undo).is_some());
        let date = app.commonplace.outline.as_ref().unwrap().date;
        let (a, b, undo) = {
            let store = app.commonplace.open_store().unwrap();
            let today = store.ensure_today(date).unwrap();
            let place = Place {
                parent: Some(today),
                after: None,
            };
            let a = store.create_note_with_text(place, "First note").unwrap();
            let b = store.create_note_with_text(place, "Moved note").unwrap();
            (
                a,
                b,
                store.place_existing(b, Some(today), None).unwrap().undo,
            )
        };
        {
            let (Some(store), Some(outline)) =
                (&mut app.commonplace.store, &mut app.commonplace.outline)
            else {
                panic!("store and outline");
            };
            let loc = outline.location.clone();
            outline.load(store, loc).unwrap();
            outline.last_change = undo.map(|u| (u, "placing Moved note".to_owned()));
            outline.last_connection = Some(connections::LastConnection::OldLink { from: a, to: b });
        }
        app.run_connection_action(ConnectionAction::Connections);
        assert!(app.commonplace.outline.as_ref().unwrap().panel.is_some());
        assert_eq!(app.unavailable_action(&Action::Undo), None);
        app.run_action(Action::Undo);
        assert!(app.msg.contains("Undone"), "{}", app.msg);
        // Nothing of Connections is left, and the list behind it waits.
        assert!(app.unavailable_action(&Action::Undo).is_some());
        app.commonplace.outline.as_mut().unwrap().panel = None;
        assert_eq!(app.unavailable_action(&Action::Undo), None);
        assert!(app.unavailable_action(&Action::Redo).is_some());
        // Not under the question what to delete, as with Ctrl-Z.
        app.run_outline_action(OutlineAction::DeleteEverywhere);
        let asks = |app: &App| app.commonplace.outline.as_ref().unwrap().confirm.is_some();
        assert!(asks(&app), "{}", app.msg);
        assert!(app.unavailable_action(&Action::Undo).is_some());
        app.on_desk_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(!asks(&app));
        app.run_action(Action::Undo);
        assert!(app.msg.contains("Undid placing Moved note"), "{}", app.msg);
        assert!(app.unavailable_action(&Action::Undo).is_some());
    }

    #[test]
    fn rc36_cr258_4958175098_undo_during_running_query_does_not_undo_placement() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut app = test_app(dir.path());
        app.switch_desk_view(DeskView::Outline);
        let date = app.commonplace.outline.as_ref().unwrap().date;
        let undo = {
            let store = app.commonplace.open_store().unwrap();
            let today = store.ensure_today(date).unwrap();
            let note = store
                .create_note_with_text(
                    Place {
                        parent: Some(today),
                        after: None,
                    },
                    "Moved note",
                )
                .unwrap();
            store.place_existing(note, Some(today), None).unwrap().undo
        };
        {
            let (Some(store), Some(outline)) =
                (&mut app.commonplace.store, &mut app.commonplace.outline)
            else {
                panic!("store and outline");
            };
            let loc = outline.location.clone();
            outline.load(store, loc).unwrap();
            outline.last_change = undo.map(|u| (u, "placing Moved note".to_owned()));
        }
        app.run_connection_action(ConnectionAction::EditQuery);
        if let connections::View::Query(query) = &mut app
            .commonplace
            .outline
            .as_mut()
            .unwrap()
            .panel
            .as_mut()
            .unwrap()
            .view
        {
            query.set_running_for_test();
        } else {
            panic!("expected query view");
        }
        assert!(
            app.commonplace
                .outline
                .as_ref()
                .unwrap()
                .last_change
                .is_some(),
            "precondition: background placement undo is recorded"
        );
        app.undo_desk_input(false);
        assert!(
            app.commonplace
                .outline
                .as_ref()
                .unwrap()
                .last_change
                .is_some(),
            "Ctrl-Z during a running query must not fall through and undo a saved placement"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn nrev_142_003_undo_during_export_prompt_and_confirm_keeps_placement() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut app = test_app(dir.path());
        app.switch_desk_view(DeskView::Outline);
        let date = app.commonplace.outline.as_ref().unwrap().date;
        let undo = {
            let store = app.commonplace.open_store().unwrap();
            let today = store.ensure_today(date).unwrap();
            let note = store
                .create_note_with_text(
                    Place {
                        parent: Some(today),
                        after: None,
                    },
                    "Moved note",
                )
                .unwrap();
            store.place_existing(note, Some(today), None).unwrap().undo
        };
        {
            let (Some(store), Some(outline)) =
                (&mut app.commonplace.store, &mut app.commonplace.outline)
            else {
                panic!("store and outline");
            };
            let loc = outline.location.clone();
            outline.load(store, loc).unwrap();
            outline.last_change = undo.map(|u| (u, "placing Moved note".to_owned()));
        }
        let target = dir.path().join("export_out");
        std::fs::create_dir_all(&target).unwrap();
        app.commonplace.markdown_export = Some(export_markdown::MarkdownExportState::Prompt {
            editor: Box::new(Editor::from_text("initial")),
            error: None,
        });
        app.on_desk_key(KeyEvent::new(KeyCode::End, KeyModifiers::NONE));
        app.on_desk_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
        app.on_desk_key(KeyEvent::new(KeyCode::Char('z'), KeyModifiers::CONTROL));
        match &app.commonplace.markdown_export {
            Some(export_markdown::MarkdownExportState::Prompt { editor, .. }) => {
                assert_eq!(
                    editor.text(),
                    "initial",
                    "Ctrl-Z must undo inside the export prompt"
                );
            }
            _ => panic!("expected Prompt state"),
        }
        assert!(
            app.commonplace
                .outline
                .as_ref()
                .unwrap()
                .last_change
                .is_some(),
            "Ctrl-Z during export prompt must keep placement undo record intact"
        );
        let consent =
            match grimoire_brain::graph::markdown::inspect_export_destination(&target).unwrap() {
                grimoire_brain::graph::markdown::DestinationCheck::Ready(c)
                | grimoire_brain::graph::markdown::DestinationCheck::NeedsConfirm(c) => c,
            };
        app.commonplace.markdown_export =
            Some(export_markdown::MarkdownExportState::ConfirmReplace {
                destination: target,
                consent,
            });
        app.on_desk_key(KeyEvent::new(KeyCode::Char('z'), KeyModifiers::CONTROL));
        assert!(matches!(
            app.commonplace.markdown_export,
            Some(export_markdown::MarkdownExportState::ConfirmReplace { .. })
        ));
        assert!(
            app.commonplace
                .outline
                .as_ref()
                .unwrap()
                .last_change
                .is_some(),
            "Ctrl-Z during ConfirmReplace must keep placement undo record intact"
        );
    }

    #[test]
    fn nrev_142_001_open_source_and_reattach_protect_capture_and_dirty_bookmarks() {
        use grimoire_brain::pdf_reference::{
            PdfSourceDisplay, PdfSourceReference, PdfSourceTarget, RECORD_VERSION,
        };

        let dir = tempfile::TempDir::new().unwrap();
        let mut app = test_app(dir.path());
        let pdf_data = dir.path().join("pdf-data");
        app.set_pdf_data_dir(pdf_data.clone());
        app.switch_desk_view(DeskView::Outline);
        let date = app.commonplace.outline.as_ref().unwrap().date;

        let pdf_bytes = b"%PDF-1.4\n1 0 obj<<>>endobj\ntrailer<<>>\n%%EOF\n";
        let pdf_src = dir.path().join("target.pdf");
        std::fs::write(&pdf_src, pdf_bytes).unwrap();
        let alt_bytes = b"%PDF-1.4\n1 0 obj<< /Alt 1 >>endobj\ntrailer<<>>\n%%EOF\n";
        let alt_src = dir.path().join("replacement.pdf");
        std::fs::write(&alt_src, alt_bytes).unwrap();

        let (ed_same, media_same, note_same, _ed_reattach, note_reattach) = {
            let store = app.commonplace.open_store().unwrap();
            let ed_same = store
                .create_work(
                    Place::default(),
                    grimoire_brain::library::Edition::new(
                        grimoire_brain::library::bibliography_for_work(
                            grimoire_brain::model::Builtin::Book,
                            "Same PDF",
                            &[],
                        ),
                        0,
                    ),
                )
                .unwrap();
            let media_same = store.attach_media(ed_same, &pdf_src).unwrap();
            let ref_same = PdfSourceReference {
                version: RECORD_VERSION,
                target: PdfSourceTarget {
                    edition: ed_same,
                    media_sha256: media_same.sha256.clone(),
                    page_index: 0,
                },
                display: PdfSourceDisplay {
                    title: "Same PDF".into(),
                    credits: String::new(),
                    page_label: None,
                    page_count: Some(1),
                    quote: None,
                },
                anchor: None,
            };
            let today = store.ensure_today(date).unwrap();
            let note_same = store
                .save_pdf_capture(
                    Place {
                        parent: Some(today),
                        after: None,
                    },
                    "open source note",
                    &ref_same,
                )
                .unwrap();

            let ed_reattach = store
                .create_work(
                    Place::default(),
                    grimoire_brain::library::Edition::new(
                        grimoire_brain::library::bibliography_for_work(
                            grimoire_brain::model::Builtin::Book,
                            "Replaced PDF",
                            &[],
                        ),
                        0,
                    ),
                )
                .unwrap();
            let _replacement = store.attach_media(ed_reattach, &alt_src).unwrap();
            let ref_old = PdfSourceReference {
                version: RECORD_VERSION,
                target: PdfSourceTarget {
                    edition: ed_reattach,
                    media_sha256: "a".repeat(64),
                    page_index: 0,
                },
                display: PdfSourceDisplay {
                    title: "Replaced PDF".into(),
                    credits: String::new(),
                    page_label: None,
                    page_count: Some(1),
                    quote: None,
                },
                anchor: None,
            };
            let note_reattach = store
                .save_pdf_capture(
                    Place {
                        parent: Some(today),
                        after: None,
                    },
                    "reattach note",
                    &ref_old,
                )
                .unwrap();
            (ed_same, media_same, note_same, ed_reattach, note_reattach)
        };

        // Seed an open PDF with an unsaved capture form draft.
        let open_sha = "b".repeat(64);
        app.commonplace
            .read
            .pdf
            .seed_dirty_page_for_test(ed_same, open_sha.clone(), 2, &pdf_data);
        app.commonplace.read.pdf.seed_test_capture(
            ed_same,
            open_sha.clone(),
            2,
            "My unsaved draft note",
        );

        let select_note = |app: &mut App, target_id: grimoire_brain::model::NodeId| {
            let (Some(store), Some(outline)) =
                (&mut app.commonplace.store, &mut app.commonplace.outline)
            else {
                panic!("store and outline");
            };
            let loc = outline.location.clone();
            outline.load(store, loc).unwrap();
            let pos = outline
                .rows
                .iter()
                .position(|row| row.id == target_id)
                .expect("note in outline");
            outline.location.selected = pos;
        };

        // Both Open source (Shift-O) and Reattach (Shift-R) must refuse and keep the draft.
        select_note(&mut app, note_same);
        app.open_selected_pdf_source(false);
        assert!(app.msg.contains("open PDF note"), "msg: {}", app.msg);
        assert_eq!(
            app.commonplace.read.pdf.test_capture_text().as_deref(),
            Some("My unsaved draft note")
        );

        select_note(&mut app, note_reattach);
        app.open_selected_pdf_source(true);
        assert!(app.msg.contains("open PDF note"), "msg: {}", app.msg);
        assert_eq!(
            app.commonplace.read.pdf.test_capture_text().as_deref(),
            Some("My unsaved draft note")
        );

        // Clear capture, add a pending bookmark, and force a bookmark write failure by making
        // the sidecar path a directory (rename over a directory fails with EISDIR).
        let sidecar = pdf_data.join("reader").join(format!("{open_sha}.pdf.json"));
        std::fs::create_dir_all(&sidecar).unwrap();
        app.commonplace
            .read
            .pdf
            .seed_dirty_page_for_test(ed_same, open_sha.clone(), 2, &pdf_data);
        app.commonplace
            .read
            .pdf
            .push_test_dirty_bookmark(2, "Unsaved mark");

        select_note(&mut app, note_same);
        app.open_selected_pdf_source(false);
        assert_eq!(
            app.commonplace.read.pdf.test_open_sha256(),
            Some(open_sha.as_str()),
            "failed bookmark flush must keep the open PDF"
        );
        assert!(
            app.commonplace.read.pdf.test_has_bookmark("Unsaved mark"),
            "failed bookmark flush must keep the pending bookmark"
        );

        // Once the blocking directory is removed, retrying flushes the bookmark and opens target.
        std::fs::remove_dir(&sidecar).unwrap();
        app.open_selected_pdf_source(false);
        assert!(
            sidecar.is_file(),
            "pending bookmark must be flushed on retry"
        );
        let saved: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&sidecar).unwrap()).unwrap();
        assert_eq!(saved["bookmarks"][0]["name"].as_str(), Some("Unsaved mark"));
        assert_eq!(
            app.commonplace.read.pdf.test_open_sha256(),
            Some(media_same.sha256.as_str())
        );
    }

    /// What recovery offers for the project.
    fn recovered(app: &App) -> Vec<String> {
        let project = grimoire_core::project::Project::load(&app.project.root).unwrap();
        let found = grimoire_core::recovery::pending(&project);
        found.into_iter().map(|p| p.text).collect()
    }

    fn type_in(app: &mut App, text: &str) {
        for c in text.chars() {
            app.on_desk_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        }
    }

    /// The notes at the top of Outline, read from the disk.
    fn saved_notes(app: &mut App) -> Vec<String> {
        app.commonplace.new_session_for_test();
        let store = app.commonplace.open_store().unwrap();
        let today = store
            .ensure_today(chrono::Local::now().date_naive())
            .unwrap();
        let rows = [None, Some(today)].map(|at| store.children(at, 0, 120).unwrap());
        rows.into_iter().flatten().map(|row| row.body).collect()
    }

    /// The window goes while a note on a PDF is being edited in one pane, and
    /// there's a new note in the other.
    #[cfg(target_os = "linux")]
    #[test]
    fn notes_that_are_open_in_outline_survive_the_window() {
        for typed in ["", " oil"] {
            let dir = tempfile::TempDir::new().unwrap();
            let mut app = test_app(dir.path());
            app.switch_desk_view(DeskView::Outline);
            type_in(&mut app, "nThe tide table");
            app.commonplace.select_side(true);
            let today = chrono::Local::now().date_naive();
            app.commonplace.open_today(today).unwrap();
            let store = app.commonplace.open_store().unwrap();
            let note = store
                .create_note_with_text(Place::default(), "Lamp")
                .unwrap();
            let reference = sample_pdf_reference(dummy_edition_key(store), "abc");
            let form = super::super::read::pdf::capture::CaptureForm::for_existing(
                note, "Lamp", &reference,
            );
            app.commonplace.outline.as_mut().unwrap().pdf_edit = Some(form);
            type_in(&mut app, typed);
            // Asking to leave keeps nothing: the note is still open.
            assert!(!app.try_quit());
            app.rescue();
            assert_eq!(recovered(&app), [""; 0]);

            app.prepare_sync_after_close();
            let saved = saved_notes(&mut app);
            assert!(saved.iter().any(|n| n == "The tide table"), "{saved:?}");
            let kept: &[&str] = if typed.is_empty() { &[] } else { &["Lamp oil"] };
            assert_eq!(recovered(&app), kept);
        }
    }

    /// The library can't be written when the window goes.
    #[test]
    fn a_note_or_a_card_that_cant_be_saved_survives_the_window() {
        for key in ["n", "C"] {
            let dir = tempfile::TempDir::new().unwrap();
            let mut app = test_app(dir.path());
            app.switch_desk_view(DeskView::Outline);
            type_in(&mut app, "nLamp");
            app.on_desk_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
            type_in(&mut app, key);
            type_in(&mut app, "The tide table");
            app.commonplace.store = None;
            let blocked = dir.path().join("blocked");
            std::fs::write(&blocked, "A file, not a folder.").unwrap();
            app.commonplace.set_paths(blocked, dir.path().join("cache"));
            assert!(!app.prepare_sync_after_close(), "{key}");
            let found = recovered(&app);
            assert_eq!(found.len(), 1, "{key}: {found:?}");
            assert!(found[0].contains("The tide table"), "{key}: {found:?}");
        }
    }

    /// An empty form for a new note is open on a PDF in Read.
    #[cfg(target_os = "linux")]
    fn with_a_note_on_a_pdf(dir: &std::path::Path) -> App {
        crate::ui_tests::own_data();
        let mut app = test_app(dir);
        app.deck.simulate();
        app.deck.lock_available = true;
        app.switch_desk_view(DeskView::Outline);
        let edition = dummy_edition_key(app.commonplace.open_store().unwrap());
        let sha = "c".repeat(64);
        let pdf = &mut app.commonplace.read.pdf;
        pdf.seed_dirty_page_for_test(edition, sha.clone(), 2, &dir.join("pdf"));
        pdf.seed_test_capture(edition, sha, 2, "");
        app.switch_desk_view(DeskView::Read);
        app
    }

    /// The lock comes up, as it does before sleep, and is unlocked again.
    #[cfg(target_os = "linux")]
    fn lock(app: &mut App) {
        app.request_console_lock();
        assert!(
            std::mem::take(&mut app.deck.lock_requested),
            "it locks: {}",
            app.msg
        );
    }

    /// The words this laptop keeps for the project until it's opened again.
    #[cfg(target_os = "linux")]
    fn kept_here(app: &App) -> Vec<String> {
        fn look(dir: &std::path::Path, found: &mut Vec<String>) {
            for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    look(&path, found);
                } else if path.extension().is_some_and(|e| e == "md") {
                    found.push(std::fs::read_to_string(path).unwrap());
                }
            }
        }
        let mut found = Vec::new();
        look(
            &grimoire_core::recovery::away::folder(&app.project.root),
            &mut found,
        );
        found.sort();
        found
    }

    /// The battery can run flat while the laptop sleeps.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_note_that_is_open_when_the_laptop_sleeps_is_offered_after_a_flat_battery() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut app = with_a_note_on_a_pdf(dir.path());
        type_in(&mut app, "Lamp oil");
        lock(&mut app);
        assert_eq!(
            app.commonplace.read.pdf.test_capture_text().as_deref(),
            Some("Lamp oil"),
            "the note is still open"
        );
        // It isn't in the way of anything that asks about recovered words while it's open.
        assert_eq!(recovered(&app), [""; 0]);
        drop(app);

        let project = grimoire_core::project::Project::load(dir.path()).unwrap();
        let app = App::new(project).unwrap();
        let Overlay::Recover { items, .. } = &app.overlay else {
            panic!("nothing is offered");
        };
        let offered: Vec<_> = items
            .iter()
            .map(|i| (i.title.as_str(), i.text.as_str()))
            .collect();
        assert_eq!(offered, [("Note", "Lamp oil")]);
        assert_eq!(kept_here(&app), [""; 0]);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn each_sleep_keeps_only_the_newest_words_until_the_note_is_done() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut app = with_a_note_on_a_pdf(dir.path());
        lock(&mut app);
        assert_eq!(kept_here(&app), [""; 0], "nothing is written in it yet");
        type_in(&mut app, "Lamp");
        lock(&mut app);
        assert_eq!(kept_here(&app), ["Lamp"]);
        type_in(&mut app, " oil");
        app.tick_deck();
        assert_eq!(kept_here(&app), ["Lamp"], "the note is still open");
        lock(&mut app);
        assert_eq!(kept_here(&app), ["Lamp oil"]);
        lock(&mut app);
        assert_eq!(kept_here(&app), ["Lamp oil"]);
        app.on_desk_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert_eq!(app.commonplace.read.pdf.test_capture_text(), None);
        app.tick_deck();
        assert_eq!(kept_here(&app), [""; 0]);
        assert_eq!(recovered(&app), [""; 0]);
    }

    /// Two notes are open, and one is saved before the other.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_saved_note_takes_only_its_own_copy_along() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut app = with_a_note_on_a_pdf(dir.path());
        type_in(&mut app, "Lamp oil");
        app.switch_desk_view(DeskView::Outline);
        type_in(&mut app, "nThe tide table");
        lock(&mut app);
        assert_eq!(kept_here(&app), ["Lamp oil", "The tide table"]);
        // The other pane comes to the front and goes back again.
        app.commonplace.select_side(true);
        app.tick_deck();
        assert_eq!(kept_here(&app), ["Lamp oil", "The tide table"]);
        app.commonplace.select_side(false);
        assert!(app.save_outline_note(), "{}", app.msg);
        app.tick_deck();
        assert_eq!(kept_here(&app), ["Lamp oil"]);
    }

    /// The laptop wakes, more is written, and then the window goes.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_note_kept_at_sleep_is_offered_once_when_the_window_goes_later() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut app = with_a_note_on_a_pdf(dir.path());
        type_in(&mut app, "Lamp");
        lock(&mut app);
        assert_eq!(kept_here(&app), ["Lamp"]);
        type_in(&mut app, " oil");
        assert!(app.prepare_sync_after_close(), "{}", app.msg);
        assert_eq!(kept_here(&app), [""; 0]);
        assert_eq!(recovered(&app), ["Lamp oil"]);
    }

    /// A laptop that stays unlocked in a bag is worse.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_note_that_cant_be_kept_doesnt_stop_the_lock_and_says_so() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut app = with_a_note_on_a_pdf(dir.path());
        type_in(&mut app, "Lamp oil");
        let place = grimoire_core::recovery::away::folder(&app.project.root);
        std::fs::create_dir_all(place.parent().unwrap()).unwrap();
        std::fs::write(&place, "A file, not a folder.").unwrap();
        lock(&mut app);
        assert!(
            app.msg.contains("Couldn't keep the open note"),
            "{}",
            app.msg
        );
        assert_eq!(
            app.commonplace.read.pdf.test_capture_text().as_deref(),
            Some("Lamp oil")
        );
        std::fs::remove_file(&place).unwrap();
        lock(&mut app);
        assert_eq!(kept_here(&app), ["Lamp oil"]);
    }

    /// A new note on a PDF that was never saved.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_new_note_on_a_pdf_is_asked_about_and_survives_the_window() {
        let dir = tempfile::TempDir::new().unwrap();
        let other = tempfile::TempDir::new().unwrap();
        grimoire_core::project::scaffold(other.path()).unwrap();
        let mut app = test_app(dir.path());
        app.switch_desk_view(DeskView::Outline);
        let edition = dummy_edition_key(app.commonplace.open_store().unwrap());
        let sha = "b".repeat(64);
        let pdf = &mut app.commonplace.read.pdf;
        pdf.seed_dirty_page_for_test(edition, sha.clone(), 2, &dir.path().join("pdf"));
        pdf.seed_test_capture(edition, sha.clone(), 2, "");
        app.switch_desk_view(DeskView::Read);
        // An empty form keeps nobody here.
        assert!(app.try_quit(), "{}", app.msg);

        type_in(&mut app, "Lamp oil");
        let text = |app: &App| app.commonplace.read.pdf.test_capture_text();
        assert_eq!(text(&app).as_deref(), Some("Lamp oil"));
        assert!(!app.try_quit(), "the note isn't saved");
        assert!(app.msg.contains("Finish or cancel"), "{}", app.msg);
        // Another project closes the PDF.
        assert!(!app.open_book(other.path()));
        assert_eq!(text(&app).as_deref(), Some("Lamp oil"));
        let shutdown = crate::app::wros::PowerWait::Shutdown;
        assert!(!app.power_off(shutdown));
        assert!(app.msg.contains("Finish or cancel"), "{}", app.msg);
        app.rescue();
        assert_eq!(recovered(&app), [""; 0]);

        app.on_desk_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(app.try_quit(), "{}", app.msg);
        assert_eq!(recovered(&app), [""; 0]);

        let pdf = &mut app.commonplace.read.pdf;
        pdf.seed_test_capture(edition, sha, 2, "");
        type_in(&mut app, "Lamp oil");
        assert!(app.prepare_sync_after_close(), "{}", app.msg);
        assert_eq!(recovered(&app), ["Lamp oil"]);
    }
}

#[test]
fn r3_app_release_outline() {
    let dir = tempfile::tempdir().unwrap();
    let mut desk = CommonplaceDesk::default();
    desk.set_paths(dir.path().join("notes"), dir.path().join("cache"));
    desk.side_visible = true;
    desk.select_side(true);
    desk.let_go();
    assert!(!desk.active_side && !desk.side_visible);
}
