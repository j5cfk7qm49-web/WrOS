//! Application state and key handling.

use anyhow::Result;
use ratatui::layout::Rect;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use crate::books;
use crate::catalogue;
use crate::music::{self, Music};
use crate::palette::{self, Action, Side, Title};
use crate::scene::{Mode, Pomodoro};
use crate::theme::{self, Theme};
use crate::visualizer::Visualizer;
use grimoire_core::codex;
use grimoire_core::cork;
use grimoire_core::create::{self, New, Plan};
use grimoire_core::days::{self, Day};
use grimoire_core::documents::{Assignment, Pane};
use grimoire_core::editor::{self, Editor};
use grimoire_core::export;
use grimoire_core::history;
use grimoire_core::manuscript;
use grimoire_core::project::{self, Area, DiskChange, Kind, Project};
use grimoire_core::projects_shelf::ShelfBook;
use grimoire_core::recovery;
use grimoire_core::resume;
use grimoire_core::search;
use grimoire_core::sessions;
use grimoire_core::settings::Settings;
use grimoire_core::spell;
use grimoire_core::timeline::Entry;

mod aids;
pub(crate) mod backup;
mod box_views;
mod chapter_alone;
pub(crate) mod checks;
pub(crate) mod click;
pub(crate) mod continuity;
mod day_words;
pub(crate) mod desks;
mod documents;
mod drive_copies;
#[cfg(target_os = "linux")]
pub(crate) mod headings;
pub(crate) mod journal;
pub(crate) mod layout;
pub(crate) mod lexicon;
pub(crate) mod milestones;
pub(crate) mod outline;
pub(crate) mod overlays;
pub(crate) use layout as pair;
pub(crate) mod page;
#[cfg(target_os = "linux")]
pub(crate) mod page_view;
pub(crate) mod pins;
pub(crate) mod productivity;
pub(crate) mod project_names;
pub(crate) mod prose_dashboard;
pub(crate) mod read;
pub(crate) mod review_notes;
pub(crate) mod shell;
pub(crate) mod spark;
mod strip;
pub(crate) mod study;
#[cfg(target_os = "linux")]
pub(crate) mod text_pictures;
mod timeline;
pub(crate) mod workflow;
pub(crate) mod wros;
pub use aids::{MarkRow, Sprint, filter_marks as aids_filter};
use day_words::DayTotals;
pub(crate) use overlays::import::ImportState;

/// A scene being read aloud: the voice at work on its own thread, the
/// scene's sentences, and which one it's on.
pub struct Reading {
    pub reader: crate::voice::Reader,
    pub sentences: Vec<crate::voice::Sentence>,
    pub at: usize,
    pub voice: String,
    pub queue: Vec<(PathBuf, String)>,
    pub history: Vec<(PathBuf, String)>,
    pub source_path: PathBuf,
    pub source_revision: (u64, u64),
    /// The voice itself and its pace, to start it again at another speed.
    pub engine: crate::voice::Engine,
    pub speed: f32,
}

/// Save a couple of seconds after typing stops…
const AUTOSAVE_IDLE: Duration = Duration::from_secs(2);
/// …and never let unsaved words sit longer than this, however fast you type.
const AUTOSAVE_MAX: Duration = Duration::from_secs(20);
/// After a failed save, try again this often rather than on every tick.
const RETRY: Duration = Duration::from_secs(10);
/// How often to look for changes made to the book by something else — a
/// sync client, Obsidian, the phone. A `stat` per scene; files are only read
/// when their size or time moved.
const DISK_CHECK: Duration = Duration::from_secs(2);
const CHALLENGE_NOTICE_PREFIX: &str = "Today's challenge: ";
/// Said once when the folder of an open project goes away; see
/// [`App::hold_words`].
const PROJECT_AWAY: &str = "the project's folder isn't there just now · keep writing: \
     your words are kept on this computer and saved once it's back";

#[derive(Debug, Clone, PartialEq)]
pub enum SaveState {
    Clean,
    Saved(Instant),
    Failed(String),
    /// Words that can't be written yet — the file can't be read right now,
    /// or went missing for a moment — held in memory and recovery until it
    /// can be checked. Not a failure; retried on the same backoff.
    Waiting(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    Tree,
    Editor,
    /// Independent editable secondary document.
    Secondary,
    Pins,
    /// The note open beside the scene.
    Codex,
    /// Another scene, read-only, beside the one being written.
    Beside,
    Clearing,
}

/// Something done to the book's files from the tree, kept so it can be taken
/// back.
/// The recovered-words choices, in the order they're listed.
pub const RECOVER_CHOICES: [&str; 3] = [
    "Restore them (the saved versions go into each scene's history)",
    "Keep the saved versions (the recovered words go to the trash)",
    "Decide later (offered again next time)",
];

/// A scene or note as it was in a session: which session, where the file was
/// then (from the project's folder), and all that it said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Then {
    pub hash: String,
    pub path: PathBuf,
    pub text: String,
}

impl Then {
    /// What it was called.
    fn title(&self) -> String {
        sessions::version_title(&self.path, &self.text)
    }
}

#[derive(Debug, Clone)]
enum TreeStep {
    /// Things moved on disk: a delete (to the trash) or a move. Each batch was
    /// one rename-all; a drag is several. `links` if `[[links]]` followed.
    Moved {
        what: String,
        batches: Vec<Vec<(PathBuf, PathBuf)>>,
        links: bool,
    },
    /// A rename, with what it takes to undo it to the letter: the file name,
    /// a scene's `title:`, and the links that followed.
    Renamed { done: project::Renamed, new: String },
    /// The sections were put in a new order.
    Sections {
        what: String,
        before: Vec<grimoire_core::project::Area>,
        after: Vec<grimoire_core::project::Area>,
    },
    /// Something new. Undoing it sends it to the trash (where it waits, words
    /// and all), and redoing brings it back from there.
    Created {
        what: String,
        path: PathBuf,
        trashed: Option<PathBuf>,
    },
    /// A replace across the book: each changed scene's text before and after,
    /// so one Ctrl-Z takes the whole thing back.
    Replaced {
        what: String,
        id: u64,
        scenes: Vec<(PathBuf, String, String)>,
        metrics: HashMap<PathBuf, grimoire_core::measure::Counts>,
    },
    /// What's written about a scene or a note (how far along, what happens,
    /// who tells it): all of its frontmatter, before and after.
    Details {
        what: String,
        path: PathBuf,
        before: Option<String>,
        after: Option<String>,
    },
    /// A conflict copy settled: what moved (to the trash, or into place as a
    /// scene of its own) and whole files whose text changed, so one Ctrl-Z
    /// puts both versions back as they were.
    Settled {
        what: String,
        moves: Vec<(PathBuf, PathBuf)>,
        texts: Vec<(PathBuf, String, String)>,
        links: bool,
    },
}

/// What an App starts from that doesn't live in the book: the music, theme
/// and settings files in ~/.config, and whether to start its background
/// work (loading the dictionary and keeping local writing sessions).
pub struct Setup {
    pub music: music::Config,
    pub theme: Theme,
    pub settings: Settings,
    pub background: bool,
}

impl Setup {
    /// What a real launch uses: this user's own config, background work on.
    pub fn from_config() -> Setup {
        // rc20's Spotify player leaves a reusable login behind; WrOS forgets it before the
        // music settings are read.
        music::migrate_off_spotify(&grimoire_core::paths::home(), music::on_wros());
        Setup {
            music: music::Config::load(),
            theme: theme::load(),
            settings: Settings::load(),
            background: true,
        }
    }
}

/// A PDF to make off the main thread: what it is ("PDF", "paperback PDF"),
/// and the work.
pub(in crate::app) type PdfJob = (&'static str, PdfWork);
pub(in crate::app) type PdfWork =
    Box<dyn FnOnce() -> anyhow::Result<grimoire_core::pdf::Made> + Send>;
/// What one of them came to.
pub(crate) type PdfDone = (&'static str, Result<grimoire_core::pdf::Made, String>);

/// An automatic merge left alone after a rollback: the copy, and the scene
/// and copy as they stood then (contents and when each was last written).
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct HeldMerge {
    pub copy: PathBuf,
    pub scene: (grimoire_core::sync::Fingerprint, Option<WriteStamp>),
    pub theirs: (grimoire_core::sync::Fingerprint, Option<WriteStamp>),
}

/// When a file was last changed: its modified time, and on Unix its change
/// time too, which a sync client or a revert can't set back.
pub(crate) type WriteStamp = (Option<std::time::SystemTime>, i64, i64);

pub(crate) fn write_stamp(path: &Path) -> Option<WriteStamp> {
    let meta = fs::metadata(path).ok()?;
    #[cfg(unix)]
    let changed = {
        use std::os::unix::fs::MetadataExt;
        (meta.ctime(), meta.ctime_nsec())
    };
    #[cfg(not(unix))]
    let changed = (0, 0);
    Some((meta.modified().ok(), changed.0, changed.1))
}

pub struct App {
    pub productivity: productivity::Productivity,
    pub spark: spark::Spark,
    pub checks: checks::Checks,
    pub lexicon: lexicon::Lexicon,
    pub prose_dashboard: prose_dashboard::Dashboard,
    pub continuity: continuity::Continuity,
    pub milestones: milestones::Milestones,
    pub review_notes: review_notes::Review,
    pub deck: wros::Deck,
    pub pins: pins::Pins,
    pub journal: journal::Journal,
    pub workflow: workflow::Workflow,
    pub views: documents::Views,
    pub desk_view: outline::DeskView,
    pub(crate) box_views: box_views::BoxViews,
    pub pair: pair::State,
    pub commonplace: outline::CommonplaceDesk,
    pub project: Project,
    pub visible: Vec<usize>,
    pub parents: Vec<Option<usize>>,
    pub sel: usize,
    pub tree_scroll: usize,
    /// The highlight and pane height the outline last scrolled to keep in
    /// view; it only follows again when one of them changes.
    pub tree_seen: (usize, usize),
    pub open: Option<usize>,
    pub editor: Editor,
    pub focus: Focus,
    /// Where the caret is in the one-line box being typed in, counted in
    /// characters; `None` is the end. One box takes typing at a time.
    pub caret: Option<usize>,
    /// The manuscript's word count at the start of today: "today" is what it
    /// has grown by since. See [`App::tick_today`].
    pub(crate) baseline: DayTotals,
    baseline_date: String,
    challenge_days_checked: HashSet<String>,
    pub msg: String,
    pub quit: bool,
    pub edit_width: usize,
    pub edit_height: usize,
    pub pomo: Pomodoro,
    /// What the small pane under the tree is showing. ←/→ cycles it.
    pub pane_mode: Mode,
    pub music: Music,
    /// Present while a playing title needs to scroll in the message area.
    pub(crate) marquee: Option<crate::motion::Marquee>,
    /// Listens to system audio, but only while the spectrum view is showing.
    pub viz: Visualizer,
    /// When the player last asked for the queue, so it stays current while open.
    pub player_fetched: Option<std::time::Instant>,
    /// Animation counter, bumped once per event-loop tick.
    pub frame: u64,
    /// True when the terminal can actually report Cmd/Super — which needs the
    /// Kitty keyboard protocol. Ctrl always works regardless.
    pub super_keys: bool,
    /// Set during draw: short terminals drop these panes, and Tab must not
    /// focus something that isn't on screen.
    pub scene_visible: bool,
    /// On WrOS, where Spotify can't be chosen as a source yet.
    pub wros_music: bool,
    /// Inner rects recorded during draw, so clicks can be routed to a pane.
    pub rect_tree: Rect,
    pub rect_editor: Rect,
    pub rect_scene: Rect,
    /// The Music view's rows as drawn (row index), so a click can choose one.
    pub music_row_hits: Vec<(Rect, usize)>,
    /// The Music view's selected row (crate::music_view::rows).
    pub music_row: usize,
    /// Where the create keys on the tree's bottom edge were drawn, so a
    /// click on one does what pressing it would.
    pub create_hits: Vec<(Rect, New)>,
    /// Where the view switcher on the scene pane's bottom edge was drawn:
    /// each view's name, and the arrows either side.
    pub view_hits: Vec<(Rect, Mode)>,
    /// The info bar's visible gauges and the progress bar's clickable meter.
    pub(crate) widget_hits: Vec<(Rect, crate::gauges::Widget)>,
    pub(crate) bar_pointer: Option<(u16, u16)>,
    pub(crate) console_bar_cue: bool,
    /// The widget panel as drawn and the index of its first visible row.
    widget_panel: std::cell::Cell<(Rect, usize)>,
    pub(crate) progress_hit: Rect,
    /// In a graphical session (native or under sway), where Alt and a menu's
    /// letter opens that menu; a terminal keeps Alt-b and Alt-f for words.
    pub alt_menus: bool,
    /// Where the Settings box and its rows were drawn, for the mouse.
    pub settings_area: std::cell::Cell<Rect>,
    pub settings_hits: std::cell::RefCell<Vec<(Rect, usize)>>,
    /// The menu bar's title last used: Esc lights it again (File at first).
    pub bar_last: Title,
    /// The pins had focus (or the Pinboard was open) at the last tick.
    pub pins_were_here: bool,
    /// Where the menu bar's titles and the open dropdowns' rows were drawn,
    /// for the mouse.
    pub bar_hits: std::cell::RefCell<Vec<(Rect, overlays::BarHit)>>,
    pub theme: Theme,
    pub overlay: Overlay,
    /// Autosave bookkeeping: the last keystroke that changed text, when the
    /// oldest unsaved change was made, and how the last save went.
    pub last_edit: Option<Instant>,
    pub unsaved_since: Option<Instant>,
    pub save_state: SaveState,
    last_attempt: Option<Instant>,
    /// Scenes whose pre-session text is already in history.
    pre_snapshotted: HashSet<PathBuf>,
    /// Scenes as they were before the session's first change, still waiting
    /// for room in the history.
    unkept: HashMap<PathBuf, String>,
    /// Why earlier versions can't be kept right now, if they can't.
    no_history: Option<String>,
    /// The last save put words beside a scene or in the Trash, and said so.
    put_beside: bool,
    /// The project's folder isn't there, and the writer has been told.
    pub(crate) away: bool,
    /// What the author's or the look box held when it couldn't be saved.
    stuck_on: Option<project::ProjectMeta>,
    /// Undo for scenes that aren't open, so switching back still undoes.
    undo_stash: HashMap<PathBuf, editor::History>,
    /// What was at each path when the writer was asked about deleting it for good.
    asked_about: HashMap<PathBuf, Option<u64>>,
    /// What was done in the tree — deletes, renames, moves, new things — so
    /// Ctrl-Z outside the editor can take it back, and Ctrl-Y put it again.
    tree_undo: Vec<TreeStep>,
    tree_redo: Vec<TreeStep>,
    /// How the find bar matches (whole words, exact case unless loosened).
    pub find_opts: search::Opts,
    /// A replace across the book is the last thing done (or undone), so Ctrl-Z
    /// (or Ctrl-Y) in the editor means all of it, not just this scene.
    replace_undoable: bool,
    replace_redoable: bool,
    /// Spellcheck underlines are showing.
    pub spell_on: bool,
    /// Search online catalogues from @ and Add a source.
    pub catalogue_on: bool,
    #[cfg_attr(not(test), allow(dead_code))]
    pub catalogue_fetch: Arc<dyn catalogue::Fetch>,
    /// Drawing on the Linux console. It does not know underline colours
    /// (`ESC[58;…m`) and reads them as faint, blink and font switches, and it
    /// turns dark backgrounds black.
    pub linux_console: bool,
    /// The native renderer has the private-use glyphs for the top bar.
    pub tile_glyphs: bool,
    /// Which English it knows.
    pub spell_lang: spell::Language,
    /// The tree shows a symbol beside each row.
    pub icons_on: bool,
    /// The dictionary, once it has loaded in the background.
    pub speller: Option<spell::Speller>,
    /// Words ignored until this window closes, across dictionary reloads.
    ignored_words: HashSet<String>,
    /// The writer's own word list, accepted in every book. None in tests, so
    /// nothing ever reads or writes the real one there.
    pub user_dict: Option<PathBuf>,
    speller_rx: Option<std::sync::mpsc::Receiver<spell::Speller>>,
    /// A tree row being dragged to a new place: (row it started on, row now under the pointer).
    pub tree_drag: Option<(usize, usize)>,
    /// The whole terminal's size at the last draw, for layouts that depend on it.
    pub screen: (u16, u16),
    /// Every notebook note and the names that mean it.
    pub codex_index: Vec<codex::Entry>,
    /// A note open beside the scene.
    pub codex: Option<CodexPane>,
    pub rect_codex: Rect,
    /// A scene open read-only beside the one being written. It takes the same
    /// place as a note, so only one of them shows at a time.
    pub beside: Option<BesidePane>,
    pub rect_beside: Rect,
    /// Focus mode: only the prose and any urgent warnings.
    pub focus_mode: bool,
    /// The desk draws the bars, the menus and the boxes over it on surfaces of
    /// their own, so a view draws none.
    pub bars_apart: bool,
    /// Where the names of the views that share a tile were drawn last.
    pub(crate) strip_hits: Vec<(Rect, outline::DeskView)>,
    /// The widest a line of prose runs (0: the whole pane), and whether focus
    /// mode keeps the line being written mid-screen. From settings.toml.
    pub line_width: usize,
    pub typewriter: bool,
    /// The scene as Typst, while its box is open.
    pub(crate) source: Option<overlays::Source>,
    /// Formatting shows while typing. Without it, its signs do.
    pub formatting: bool,
    /// How headings look then.
    pub headings: grimoire_core::settings::Headings,
    #[cfg(target_os = "linux")]
    pub(crate) big_letters: headings::BigLetters,
    #[cfg(target_os = "linux")]
    pub(crate) text_pictures: text_pictures::TextPictures,
    /// The outline stays beside the page while writing.
    pub outline_beside: bool,
    /// The line above a chapter that is alone on the screen: where you are,
    /// and the next chapter.
    pub(crate) path_hits: [Rect; 2],
    cite_names: page::CiteNames,
    /// The chapter as it will print.
    #[cfg(target_os = "linux")]
    pub(crate) page_view: page_view::PageView,
    pub pomodoro_chime: bool,
    /// The editor's whole pane, for clicks: `rect_editor` is only the column
    /// the prose is set in.
    pub rect_prose: Rect,
    /// Set during draw: the writing area is wide enough for a pane beside it.
    pub side_room: bool,
    /// Where the cursor was at the last draw, so the view only follows it
    /// when it moves (and a wheel scroll isn't undone).
    last_caret: Option<(usize, usize, usize, usize, usize, bool)>,
    /// Per-view wheel/restore scrolling stays independent of the caret.
    manual_scroll: bool,
    /// The last place written to resume.md, so it's only rewritten on a move.
    last_resume: Option<(PathBuf, usize)>,
    /// Session history is on for this book (checked once at launch).
    pub sessions_on: bool,
    pub(crate) timeline: Option<timeline::Timeline>,
    /// The book file behind the project's folder. An old project has none.
    pub(crate) book_file: Option<crate::book_file::BookFile>,
    /// This project is being moved to the new format.
    pub(crate) moving: Option<overlays::new_format::Moving>,
    /// What this project said before is being forgotten.
    pub(crate) forgetting: Option<crate::backup_service::Job<()>>,
    /// A PDF being made from the manuscript, off the main thread.
    /// PDFs being made off the main thread: which one ("PDF",
    /// "paperback PDF") and how it went, one message each.
    pdf_job: Option<std::sync::mpsc::Receiver<PdfDone>>,
    /// The manuscript PDF whose real note export can complete lesson 34.
    footnote_export_pending: Option<PathBuf>,
    /// LibreOffice, looked for the first time the export dialog opens.
    office: Option<Option<grimoire_core::pdf::Office>>,
    /// Words repeated close together are lit in the open scene.
    pub echo_on: bool,
    /// A writing sprint under way: a word goal while the timer's focus runs.
    pub sprint: Option<Sprint>,
    /// When the disk was last checked for changes made elsewhere.
    last_disk_check: Option<Instant>,
    /// Files were added, removed or parked on disk: re-read the tree as soon
    /// as nothing unsaved is at risk.
    pub(crate) tree_stale: bool,
    /// Automatic Drive merges rolled back because the copy couldn't go to
    /// Trash. Not tried again until the scene or the copy is written again,
    /// so copies don't pile up.
    held_merges: Vec<HeldMerge>,
    /// The sync service the book's folder is in, if any (said at launch).
    pub cloud: Option<grimoire_core::cloud::Client>,
    /// The project whose file names were last checked (rc22 renamed them), and whether
    /// renaming is held off for this session (Go back put the old names back).
    pub(crate) names_checked: Option<PathBuf>,
    pub(crate) names_held: bool,
    /// A project found with old names, waiting until they may be renamed.
    pub(crate) names_waiting: Option<PathBuf>,
    /// The book still keeps its writing history in `.git` inside it.
    pub history_in_book: bool,
    /// When re-reading the tree last failed; it isn't tried again until
    /// [`RETRY`] has passed.
    reload_failed: Option<Instant>,
    /// How the help was last drawn, so its keys match what's on screen.
    pub help_fit: std::cell::Cell<HelpFit>,
    /// Where the About box's link to the studio sits, for a click.
    pub about_link: std::cell::Cell<Rect>,
    /// Where About's line for Catfinity, the studio's game, was drawn.
    pub about_game_link: std::cell::Cell<Rect>,
    /// Where the merge panel drew each version, and how far each can scroll.
    pub merge_panes: std::cell::Cell<[(Rect, usize); 2]>,
    /// The last address handed to a browser (tests read it; nothing opens).
    pub last_opened: Option<String>,
    /// Addresses and folders handed to the system, until each is open or failed.
    openers: Vec<std::sync::mpsc::Receiver<String>>,
    /// Whether this app starts threads and reads ~/.config; off in tests.
    background: bool,
    /// The reading aloud in progress, if there is one.
    pub reading: Option<Reading>,
    /// The corkboard to come back to after naming, renaming or deleting a
    /// card from it.
    pub cork_back: Option<(Overlay, Focus)>,
    /// How many columns the corkboard's cards had when it was drawn.
    pub cork_room: std::cell::Cell<usize>,
    /// What a click does on the box that's up, by where it was drawn.
    pub box_hits: std::cell::RefCell<Vec<(Rect, click::Hit)>>,
    /// The key a click on a box stands for, until it's pressed.
    pub clicked: Option<ratatui::crossterm::event::KeyEvent>,
    /// The sessions list a change was opened from, kept so that closing the
    /// change comes back to the same session and the same row.
    pub sessions_back: Option<Overlay>,
    /// How far a text with changes in it can be read, up and down from where
    /// it opens; set as it's drawn.
    pub reads: std::cell::Cell<(isize, isize)>,
    /// A search across the book that a match was opened from: what was
    /// looked for, the replacement if one was typed, and the row.
    pub book_find: Option<(String, Option<String>, usize)>,
    /// A Template Sheet's form, waiting for the note being named to fill.
    pub from_sheet: Option<String>,
    /// The folder new projects go in, copies are saved under, and a project can
    /// be moved to: `~/Documents`.
    pub books_home: PathBuf,
    /// The last click on the page: when, where, and how many in a row.
    last_click: Option<(Instant, u16, u16, u8)>,
    /// What was last copied or cut, for Ctrl-V when the system clipboard
    /// can't be read (and in tests, which never touch it).
    pub clip: String,
    /// When the day's words were last written down for the Progress page,
    /// and what they were.
    day_noted: Option<(Instant, Day)>,
    /// Where the last book and the recent ones are kept; `None` in tests,
    /// which set it to a temp file when they want a list.
    pub state_file: Option<PathBuf>,
    /// The shelf's rows, read from disk at most every few seconds (every key and redraw
    /// of the shelf reuses them).
    pub(crate) shelf_cache: std::cell::RefCell<Option<(Instant, Vec<ShelfRow>)>>,
    pub(crate) import_media: overlays::import::ImportMedia,
}

/// Set while the help is drawn: how far the article can scroll, how many
/// lines a page is, and whether the topics sit beside it.
#[derive(Debug, Clone, Copy, Default)]
pub struct HelpFit {
    pub max: usize,
    pub page: usize,
    pub wide: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CodexPane {
    pub entry: codex::Entry,
    pub appears: Vec<codex::Appearance>,
    pub sel: usize,
    pub scroll: usize,
}

impl CodexPane {
    pub fn appearances_layout(&self, inner: Rect) -> (Rect, std::ops::Range<usize>) {
        let height = (self.appears.len() + 2)
            .min(usize::from(inner.height / 2))
            .max(3)
            .min(usize::from(inner.height)) as u16;
        let area = Rect {
            y: inner.bottom().saturating_sub(height),
            height,
            ..inner
        };
        let room = usize::from(height.saturating_sub(1));
        let start = self.sel.saturating_sub(room.saturating_sub(1));
        (area, start..(start + room).min(self.appears.len()))
    }
}

/// A second scene shown read-only beside the one being written, for
/// continuity. Held by path so it survives the tree being re-read.
#[derive(Debug, Clone, PartialEq)]
pub struct BesidePane {
    pub path: PathBuf,
    pub scroll: usize,
}

/// What's being typed on a corkboard card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardField {
    Synopsis,
    Pov,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ExportReview {
    lines: Vec<String>,
    scroll: u16,
    max_scroll: std::cell::Cell<u16>,
}

/// The book's backup, as the bar's line shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackupMark {
    /// Backed up. Settings shows the snapshot time.
    Done,
    Running,
    /// Queued until the backup place can be reached.
    Waiting,
    /// The last automatic backup failed; stays until one works.
    Failed,
}

/// A row on the book shelf.
#[derive(Debug, Clone)]
pub enum ShelfRow {
    /// The book and whether it is open now.
    Book(ShelfBook, bool),
    Import,
    OpenCopy,
    NewBook,
}

#[derive(Debug, Clone, PartialEq)]
pub enum HistoryItem {
    Version {
        when: chrono::DateTime<chrono::Local>,
        label: Option<String>,
        text: String,
        from_timeline: bool,
    },
    Session(String),
}

/// One page of a scene's saved copies for the history list, and where the next one starts.
pub(crate) fn saved_copies(
    root: &Path,
    scene: &Path,
    after: Option<&Path>,
) -> (Vec<HistoryItem>, Option<PathBuf>) {
    let (copies, more) = history::page(root, scene, after);
    let older = copies.last().filter(|_| more).map(|v| v.file.clone());
    let items = copies
        .into_iter()
        .map(|v| HistoryItem::Version {
            when: v.when,
            label: v.file.file_name().and_then(|name| {
                let name = name.to_string_lossy();
                if name.contains("-from-backup-") {
                    Some("From backup".into())
                } else if name.contains("-from-drive-") {
                    Some("From Drive".into())
                } else {
                    None
                }
            }),
            text: v.text,
            from_timeline: false,
        })
        .collect();
    (items, older)
}

#[derive(Debug, Clone)]
pub enum HistoryTimeline {
    Off,
    Reading(Rc<mpsc::Receiver<timeline::SceneVersions>>),
    Ready,
    Unavailable,
}

impl PartialEq for HistoryTimeline {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Reading(a), Self::Reading(b)) => Rc::ptr_eq(a, b),
            (Self::Off, Self::Off)
            | (Self::Ready, Self::Ready)
            | (Self::Unavailable, Self::Unavailable) => true,
            _ => false,
        }
    }
}

/// Modal state. Only one can be up at a time.
#[derive(Debug, Clone, PartialEq)]
pub enum Overlay {
    None,
    Widget {
        kind: crate::gauges::Widget,
        sel: usize,
    },
    ProjectSources(Box<overlays::SourceDialog>),
    PaperDetails {
        details: project::MlaDetails,
        enabled: bool,
        field: usize,
        seen: Option<grimoire_core::sync::Fingerprint>,
        back: Option<Box<Overlay>>,
    },
    Deck(wros::Page),
    Pins,
    Journal,
    Scratchpad,
    Handoff,
    Lexicon,
    ProseDashboard,
    Continuity,
    Milestones,
    ReviewNotes,
    Checks {
        page: checks::Page,
    },
    Spark {
        page: spark::Page,
        sel: usize,
        scroll: Option<usize>,
    },
    Productivity {
        page: productivity::Page,
        sel: usize,
        scroll: Option<usize>,
    },
    ProductivityInput {
        kind: productivity::Input,
        buf: String,
        back: productivity::Page,
    },
    PinCategory {
        id: u64,
        buf: String,
    },
    /// The bars, lit on a view tile, a title or a bottom control. An open
    /// dropdown highlights row `sel` and can open a Tools side group beside it.
    Bar {
        title: Title,
        tile: Option<outline::DeskView>,
        control: Option<crate::gauges::Widget>,
        open: bool,
        sel: usize,
        side: Option<(Side, usize)>,
    },
    /// Naming a whole new book. A plain name goes beside the book that's
    /// open; a path (`~/…`, `/…`) goes exactly there. `shape` is what it
    /// starts as, and `part` what its big pieces are called.
    NewBook {
        sel: usize,
        buf: String,
        shape: project::Template,
        part: usize,
    },
    /// The page a new writer meets first, over a desk that's ready.
    Welcome {
        sel: usize,
    },
    /// Words each week, the pace lately, and when the book's goal comes.
    Progress,
    /// A scene's (or note's) details: status, POV, synopsis, target, in
    /// exports; a note's other names.
    Details {
        path: PathBuf,
        sel: usize,
        fields: Vec<crate::app::overlays::DetailField>,
        status: String,
        pov: String,
        synopsis: String,
        target: String,
        compile: bool,
        aliases: String,
    },
    /// The project's word goal, a day to be done by and a day's words: typed,
    /// or one of a few to start from.
    Goals {
        sel: usize,
        book: String,
        by: String,
        day: String,
        fresh: bool,
    },
    /// Reading the scene aloud: the sentence being read is highlighted, and
    /// the keys pause, skip and stop.
    Reading,
    /// Choosing the voice that reads aloud, from the ones this computer
    /// has (found once, when the list opens).
    Voices {
        sel: usize,
        list: Vec<crate::voice::Engine>,
    },
    /// The books in Documents and recent books elsewhere, to switch to one.
    Books {
        sel: usize,
    },
    Import(ImportState),
    /// Deleting the book at `root`, picked from `Books` at row `back`. A demo
    /// book needs only Delete chosen; any other book also needs its folder's
    /// name typed in `typed`.
    DeleteBook {
        root: PathBuf,
        typed: String,
        yes: bool,
        back: usize,
    },
    /// Browsing presets. `restore` is put back if you press Esc.
    Themes {
        sel: usize,
        restore: Theme,
    },
    /// Choosing where music comes from.
    Sources {
        sel: usize,
    },
    /// Editing the custom theme swatch by swatch.
    Custom {
        field: usize,
        buf: String,
    },
    /// Naming a new scene, chapter, part or folder. The name starts as the
    /// plan's suggestion, selected, so typing replaces it and ↵ accepts it.
    Create {
        plan: Plan,
        buf: String,
        /// Still showing the suggestion untouched.
        fresh: bool,
    },
    /// Renaming whatever the tree has selected. The current name starts
    /// selected, so typing replaces it and ↵ keeps it.
    Rename {
        path: PathBuf,
        buf: String,
        fresh: bool,
        /// What it is, in the book's own words: "chapter", "act", "note".
        noun: String,
    },
    /// Deleting is one keypress from gone and there is no undo, so it asks —
    /// by name, with the word count it's about to take with it.
    /// Every conflict copy in the book, to settle one at a time.
    Conflicts {
        sel: usize,
    },
    /// One copy, shown beside its scene: take it, keep the scene, or keep both.
    Settle {
        copy: PathBuf,
        sel: usize,
        /// The scene and the copy as they were shown. Only these two are
        /// settled: a version that arrived since hasn't been read by anyone.
        seen: (
            Option<grimoire_core::sync::Fingerprint>,
            Option<grimoire_core::sync::Fingerprint>,
        ),
    },
    /// A Drive copy merged paragraph by paragraph: each clash, one at a time.
    /// Each version scrolls on its own; `side` is the one the keys move
    /// (0 yours, 1 Drive's).
    Merge {
        /// The tutorial uses sample paragraphs without a file to settle.
        copy: Option<PathBuf>,
        pieces: Vec<grimoire_core::merge::Piece>,
        choices: Vec<grimoire_core::merge::Choice>,
        side: usize,
        scroll: [usize; 2],
    },
    /// The help: a topic list and the article picked from it. Typing
    /// searches; `reading` is the article having the keys. `back` is the box
    /// it was opened over, put back when it closes.
    /// Which version this is and who made it.
    About,
    /// Supporting Grimoire's development, on Ko-fi.
    Donate,
    Help {
        query: String,
        sel: usize,
        reading: bool,
        scroll: usize,
        back: Option<Box<Overlay>>,
    },
    Confirm {
        path: PathBuf,
        name: String,
        noun: String,
        words: usize,
        /// It's already in the trash, so this one really is the end of it.
        permanent: bool,
        trash_entries: Option<Vec<PathBuf>>,
    },
    /// Words that couldn't be saved last time, offered back on launch.
    Recover {
        items: Vec<recovery::Pending>,
        /// Which choice is highlighted: see [`RECOVER_CHOICES`]. Only Enter
        /// acts, so a stray key at launch can't decide for you.
        sel: usize,
    },
    /// Public Markdown footnote references and unused definitions, with source jump.
    Footnotes {
        sel: usize,
        rows: Vec<overlays::FootnoteRow>,
    },
    FootnoteReader(Box<overlays::FootnoteReader>),
    /// Ctrl-T: every `%% note %%` and TK in the book, to jump to.
    Marks {
        query: String,
        sel: usize,
        rows: Vec<MarkRow>,
    },
    /// Starting a sprint: how many words, how many minutes.
    Sprint {
        words: String,
        minutes: String,
        on_minutes: bool,
        /// The field still shows its suggestion; the first digit replaces it.
        fresh: bool,
    },
    /// Ctrl-K: find any action, scene, note or theme by name.
    Palette {
        query: String,
        sel: usize,
        entries: Vec<palette::Entry>,
        /// Opened by a tap of Super: it sits just under the lit menu bar,
        /// and ←→ go from it into the menus.
        under_bar: bool,
    },
    /// Find (and replace) in the open scene: a bar under the prose, which
    /// stays visible so the matches light up in place.
    Find {
        query: String,
        with: Option<String>,
        on_with: bool,
        from: (usize, usize),
    },
    /// Find (and replace) across the whole book.
    FindBook {
        query: String,
        with: Option<String>,
        on_with: bool,
        hits: Vec<search::Hit>,
        sel: usize,
        /// Showing "replace N in M scenes? y/n".
        confirm: bool,
    },
    /// Near-miss spellings of notebook names.
    Names {
        drifts: Vec<search::Drift>,
        sel: usize,
    },
    /// Session history isn't on yet: offer to turn it on.
    SessionsOff,
    /// Every saved writing session, newest first; Enter shows what changed.
    Sessions {
        list: Vec<sessions::Session>,
        sel: usize,
        /// What the next session would be saved as, if anything has changed.
        pending: Option<String>,
        backup: String,
        /// The scenes one session changed, and which is selected.
        changes: Option<(usize, Vec<sessions::Change>, usize)>,
    },
    /// One scene's changes in one session, as a word diff.
    SessionDiff {
        title: String,
        /// Which session this is, as a sentence.
        says: String,
        before: String,
        after: String,
        /// How far somebody has read on from the first change, up or down.
        scroll: isize,
        /// The scene at the end of the session, and as it was before it:
        /// what can be brought back.
        back: [Option<Then>; 2],
    },
    /// Export for readers: formats, which acts, how much, then the result.
    Export {
        /// Word, PDF, Paperback, EPUB, Markdown.
        formats: [bool; 5],
        /// The paperback's trim size, ←/→ on its row.
        trim: grimoire_core::export_print::Trim,
        /// Each act by path, with its title and whether it's included.
        parts: Vec<(PathBuf, String, bool)>,
        /// How much of the project goes in.
        sample: overlays::HowMuch,
        sel: usize,
        /// The TKs found when Export was pressed; pressing it again exports
        /// anyway.
        tks: Option<Vec<String>>,
        /// Read-only review of the selected loaded source, never persisted.
        review: Option<ExportReview>,
        /// What happened, once it has run: lines to show.
        done: Option<Vec<String>>,
    },
    /// How the submission manuscript looks, as rows. `back` is the dialog to return to.
    Look {
        sel: usize,
        look: grimoire_core::submission::Manuscript,
        back: Option<Box<Overlay>>,
    },
    /// How the paperback's pages look, as rows.
    Paperback {
        sel: usize,
        look: project::PaperbackMeta,
        back: Option<Box<Overlay>>,
    },
    /// What a shop wants to know about the ebook, as rows to fill in.
    Ebook {
        sel: usize,
        fields: Vec<String>,
        /// What there is to say about the cover, as things are.
        cover: String,
        back: Option<Box<Overlay>>,
    },
    /// The byline and the title page's contact block.
    Author {
        sel: usize,
        fields: Vec<String>,
        /// How many of the fields are lines of the address.
        address: usize,
        back: Option<Box<Overlay>>,
    },
    /// A picture for the scene: where the file is, and the words under it.
    InsertPicture {
        sel: usize,
        fields: Vec<String>,
    },
    /// Where this project is kept, and what can be done about it: how many
    /// files it is and how much room they take, counted once on opening.
    Kept {
        sel: usize,
        files: usize,
        bytes: u64,
    },
    /// Two-choice box for File › Export Commonplace….
    ExportCommonplace {
        sel: usize,
    },
    /// Moving to the new format, and the plain copies changed outside.
    NewFormat(overlays::new_format::NewFormat),
    /// The scene as Typst (`App::source`).
    Source,
    /// Forgetting what the project said before.
    Forget(overlays::forget::Forget),
    /// Destination folder prompt for Export WrOS library….
    ExportWrosLibrary {
        buf: String,
    },
    CopyPath {
        buf: String,
        back: usize,
    },
    /// Every word "Always ignore" taught the spellcheck, to take one back:
    /// the word, and whether it's this book's (or the writer's, everywhere).
    Taught {
        sel: usize,
        words: Vec<(String, bool)>,
    },
    Spelling {
        line: usize,
        start: usize,
        end: usize,
        word: String,
        suggestions: Vec<String>,
        sel: usize,
        /// Opened by clicking the word, not F8: keys it doesn't use go on to
        /// the editor, so clicking a word to fix it by hand still works.
        inline: bool,
    },
    /// Index cards for one act, chapter by chapter.
    Cork {
        /// The act shown, by path (indices move when the tree reloads);
        /// None for a book without acts.
        scope: Option<PathBuf>,
        sel: usize,
        /// Only this POV's cards are lit.
        pov: Option<String>,
        typing: Option<(
            CardField,
            String,
            PathBuf,
            Option<grimoire_core::sync::Fingerprint>,
        )>,
    },
    /// A scene's kept versions, with what changed since each.
    History {
        scene: PathBuf,
        title: String,
        versions: Vec<HistoryItem>,
        /// The last saved copy read, when older ones are still on disk.
        older: Option<PathBuf>,
        timeline: HistoryTimeline,
        sel: usize,
        scroll: usize,
    },
    /// The music player: what's playing, the queue, playlists, and search.
    Player {
        tab: Tab,
        sel: usize,
        /// Keep the selection on the playing track until you move it yourself.
        follow: bool,
        /// Typed into search, and into the playlist finder.
        query: String,
        find: String,
        typing: bool,
    },
}

/// The player's three lists, in Tab order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Queue,
    Playlists,
    Search,
}

impl Tab {
    pub fn next(self) -> Tab {
        match self {
            Tab::Queue => Tab::Playlists,
            Tab::Playlists => Tab::Search,
            Tab::Search => Tab::Queue,
        }
    }
    pub fn prev(self) -> Tab {
        self.next().next()
    }
}

fn hit(r: Rect, x: u16, y: u16) -> bool {
    r.width > 0 && r.height > 0 && x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height
}

impl App {
    /// What to print in front of a shortcut, given what this terminal can send.
    pub fn mod_label(&self) -> &'static str {
        if self.super_keys { "⌘" } else { "^" }
    }

    pub fn new(project: Project) -> Result<Self> {
        // Tests that open a project directly must not run the writer's startup
        // migrations or start background work with their settings.
        if cfg!(test) {
            return Self::with(
                project,
                Setup {
                    music: music::Config::default(),
                    theme: theme::default_theme(),
                    settings: Settings::default(),
                    background: false,
                },
            );
        }
        let mut app = Self::with(project, Setup::from_config())?;
        app.state_file = Some(books::state_path());
        app.sync_boot_theme_if_changed(Path::new("/etc/wros/boot-theme.toml"));
        if app.overlay == Overlay::None {
            app.review_library_changes(false);
        }
        Ok(app)
    }

    /// An App from what [`Setup`] hands it: nothing read from ~/.config, and
    /// with `background` off no threads started — how the tests build one.
    pub fn with(mut project: Project, setup: Setup) -> Result<Self> {
        // Recovery looks for stranded words even with background work off.
        #[cfg(test)]
        crate::ui_tests::own_data();
        let deck = wros::Deck::load(&project.root, setup.background);
        let views = documents::Views::new(&project.root)?;
        let pins = pins::Pins::load(&project.root);
        let productivity = productivity::Productivity::load(&project.root);
        let spark = spark::Spark::load(&project.root);
        let personal_root = setup
            .background
            .then(|| std::env::var_os("HOME").map(PathBuf::from))
            .flatten();
        let checks = checks::Checks::load(&project.root, personal_root);
        let prose_dashboard = prose_dashboard::Dashboard::load(&project.root);
        let continuity = continuity::Continuity::load(&project.root);
        let milestones = milestones::Milestones::load(&project.root);
        let review_notes = review_notes::Review::load(&project.root);
        let workflow = workflow::Workflow::load(&project.root);
        let complete = !project.nodes.iter().any(|n| {
            n.in_manuscript
                && n.kind == Kind::Scene
                && (n.read_only || n.disk.unavailable.is_some())
        });
        let journal =
            journal::Journal::load(&project.root, complete.then(|| project.total_words()));
        let parents = project.parents();
        // Tests keep to their own corner: beside the book they made.
        let books_home = if setup.background {
            grimoire_core::shelf::home()
        } else {
            project
                .root
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| project.root.clone())
        };
        // A book no one has opened yet: no day's baseline, nowhere to resume,
        // no words. It opens on the Novel Format guide instead of an empty
        // scene. Checked before load_baseline writes the first baseline.
        let never_opened = !project.root.join(".grimoire/progress.toml").exists()
            && resume::read(&project.root).is_none()
            && project.total_words() == 0;
        let guide = project
            .nodes
            .iter()
            .position(|n| n.area == project::Area::Format && n.kind == Kind::Scene)
            .filter(|_| never_opened);
        let baseline_date = today_string();
        let baseline = load_baseline(&project, &baseline_date)?;
        // Open the first scene straight away so launching lands you on prose
        // rather than an empty pane. Focus stays on the tree, so a stray
        // keystroke can't wander into the manuscript.
        let first_scene = (0..project.nodes.len())
            .find(|&i| project.nodes[i].kind == Kind::Scene && project.nodes[i].in_manuscript);
        // A three-act book is a hundred rows fully open. Fold the manuscript
        // and then open only the way down to that first scene, so the shape of
        // the book is legible above the prose instead of burying it. A small
        // book is under the threshold and behaves as it always did. From here
        // on, folding is remembered across reloads.
        let scenes = project
            .nodes
            .iter()
            .filter(|n| n.kind == Kind::Scene && n.in_manuscript)
            .count();
        if scenes > 12 {
            for n in &mut project.nodes {
                if n.kind == Kind::Container && n.in_manuscript {
                    n.expanded = false;
                }
            }
            if let Some(i) = first_scene {
                let mut up = parents[i];
                while let Some(pi) = up {
                    project.nodes[pi].expanded = true;
                    up = parents[pi];
                }
            }
        }
        let visible = project.visible();

        Ok(Self {
            productivity,
            spark,
            checks,
            lexicon: lexicon::Lexicon::default(),
            prose_dashboard,
            continuity,
            milestones,
            review_notes,
            deck,
            pins,
            journal,
            workflow,
            views,
            desk_view: outline::DeskView::default(),
            box_views: box_views::BoxViews::default(),
            pair: Default::default(),
            commonplace: outline::CommonplaceDesk::default(),
            project,
            visible,
            parents,
            sel: 0,
            tree_scroll: 0,
            tree_seen: (usize::MAX, 0),
            open: None,
            editor: productivity::source_editor(""),
            focus: Focus::Tree,
            caret: None,
            baseline,
            baseline_date,
            challenge_days_checked: HashSet::new(),
            msg: String::new(),
            quit: false,
            edit_width: 60,
            edit_height: 20,
            pomo: Pomodoro::default(),
            pane_mode: Mode::Pomodoro,
            music: Music::dormant(setup.music),
            marquee: None,
            // A real launch asks whether this is WrOS; a test (background off) says no
            // unless it sets the field itself.
            wros_music: setup.background && music::on_wros(),
            viz: Visualizer::new(),
            player_fetched: None,
            frame: 0,
            super_keys: false,
            scene_visible: true,
            rect_tree: Rect::default(),
            rect_editor: Rect::default(),
            rect_scene: Rect::default(),
            music_row_hits: Vec::new(),
            music_row: 0,
            create_hits: Vec::new(),
            view_hits: Vec::new(),
            widget_hits: Vec::new(),
            bar_pointer: None,
            console_bar_cue: false,
            widget_panel: std::cell::Cell::default(),
            progress_hit: Rect::default(),
            alt_menus: false,
            settings_area: std::cell::Cell::default(),
            settings_hits: std::cell::RefCell::default(),
            bar_last: Title::default(),
            pins_were_here: false,
            bar_hits: std::cell::RefCell::default(),
            theme: setup.theme,
            overlay: Overlay::None,
            last_edit: None,
            unsaved_since: None,
            save_state: SaveState::Clean,
            last_attempt: None,
            pre_snapshotted: HashSet::new(),
            unkept: HashMap::new(),
            no_history: None,
            put_beside: false,
            away: false,
            stuck_on: None,
            undo_stash: HashMap::new(),
            asked_about: HashMap::new(),
            tree_undo: Vec::new(),
            tree_redo: Vec::new(),
            find_opts: search::Opts::default(),
            replace_undoable: false,
            replace_redoable: false,
            spell_on: setup.settings.spellcheck,
            catalogue_on: setup.settings.catalogue_search,
            catalogue_fetch: catalogue::default_fetch(),
            linux_console: false,
            tile_glyphs: false,
            spell_lang: spell::Language::parse(&setup.settings.spelling),
            icons_on: setup.settings.icons,
            speller: None,
            ignored_words: HashSet::new(),
            user_dict: setup.background
                .then(|| spell::user_dictionary(&grimoire_core::paths::config_dir())),
            speller_rx: None,
            tree_drag: None,
            screen: (120, 40),
            codex_index: Vec::new(),
            codex: None,
            rect_codex: Rect::default(),
            beside: None,
            rect_beside: Rect::default(),
            focus_mode: false,
            bars_apart: false,
            strip_hits: Vec::new(),
            line_width: setup.settings.line_width,
            typewriter: setup.settings.typewriter,
            source: None,
            formatting: setup.settings.formatting,
            headings: setup.settings.headings,
            #[cfg(target_os = "linux")]
            big_letters: Default::default(),
            #[cfg(target_os = "linux")]
            text_pictures: Default::default(),
            outline_beside: setup.settings.outline_beside,
            path_hits: Default::default(),
            cite_names: Default::default(),
            #[cfg(target_os = "linux")]
            page_view: Default::default(),
            pomodoro_chime: setup.settings.pomodoro_chime,
            rect_prose: Rect::default(),
            side_room: true,
            last_caret: None,
            manual_scroll: false,
            last_resume: None,
            sessions_on: false,
            timeline: None,
            book_file: None,
            moving: None,
            forgetting: None,
            pdf_job: None,
            footnote_export_pending: None,
            office: None,
            echo_on: false,
            sprint: None,
            last_disk_check: None,
            tree_stale: false,
            held_merges: Vec::new(),
            cloud: None,
            names_checked: None,
            names_held: false,
            names_waiting: None,
            history_in_book: false,
            reload_failed: None,
            help_fit: std::cell::Cell::default(),
            about_link: std::cell::Cell::default(),
            about_game_link: std::cell::Cell::default(),
            merge_panes: std::cell::Cell::default(),
            last_opened: None,
            openers: Vec::new(),
            background: setup.background,
            day_noted: None,
            reading: None,
            cork_back: None,
            cork_room: std::cell::Cell::default(),
            box_hits: std::cell::RefCell::default(),
            clicked: None,
            sessions_back: None,
            reads: Default::default(),
            book_find: None,
            from_sheet: None,
            books_home,
            clip: String::new(),
            last_click: None,
            state_file: None,
            shelf_cache: Default::default(),
            import_media: Default::default(),
        })
        .map(|mut app: App| {
            if setup.background {
                app.load_speller();
            }
            app.rebuild_codex();
            if setup.background && sessions::git_available() {
                if crate::installed_session() {
                    app.timeline = Some(timeline::Timeline::start(app.project.root.clone()));
                } else {
                    app.sessions_on = sessions::is_enabled(&app.project.root);
                }
            }
            if let Err(e) = recovery::away::bring_home(&app.project) {
                app.deck.shell.notices.push(&format!(
                    "Words kept while this project's folder was away couldn't come back into it: {e:#}"
                ));
            }
            let adopted = recovery::adopt_interrupted_saves(&app.project);
            let items = recovery::pending(&app.project);
            if !items.is_empty() {
                app.overlay = Overlay::Recover { items, sel: 0 };
            }
            if let Some(i) = guide.or(first_scene) {
                app.editor = app.page_editor(&app.project.nodes[i].body);
                app.open = Some(i);
                if let Some(pos) = app.visible.iter().position(|&v| v == i) {
                    app.sel = pos;
                }
            }
            if guide.is_some() {
                app.msg =
                    "a new project, and this is how it’s laid out · Tab to read, Esc for the menu"
                        .into();
            }
            app.resume_where_left();
            app.note_where_it_syncs(setup.background);
            if setup.background {
                app.book_file = crate::book_file::BookFile::start(&app.project.root);
                app.note_format();
            }
            if let Err(e) = app.ensure_document_claims() {
                app.msg = format!("document identity warning: {e}; no unsafe save will be attempted");
            }
            app.init_wros(setup.background);
            app.refresh_pin_sources();
            app.refresh_journal_source();
            app.refresh_workflow_sources();
            // Say what couldn't be read, once, so an empty row isn't a mystery.
            let unreadable = app
                .project
                .nodes
                .iter()
                .filter(|n| n.disk.unavailable.is_some())
                .count();
            if let Some(why) = &app.project.meta_unreadable {
                app.msg = format!("{why} · opened with the defaults, and it won't be rewritten");
            } else if unreadable > 0 {
                app.msg = format!(
                    "{unreadable} file{} can't be read right now (not downloaded, or offline?) · shown, kept, and never saved over",
                    if unreadable == 1 { "" } else { "s" }
                );
            }
            // After the warnings above, so that none of them takes its place.
            if adopted > 0 {
                let after = std::mem::take(&mut app.msg);
                app.msg = format!(
                    "a save was cut off · {adopted} version{} kept in the scene's history, or the Trash if it's gone{}{after}",
                    if adopted == 1 { "" } else { "s" },
                    if after.is_empty() { "" } else { " · " },
                );
            }
            app.apply_handoff_startup();
            app.capture_productivity();
            app.refresh_productivity_snapshot();
            if app.productivity.sprint.as_ref().is_some_and(|s| s.held_unsettled)
                && app.productivity.ledger.complete
            {
                // Settle the recovered interval before the first editor input.
                app.checkpoint_productivity(true);
            }
            app
        })
    }

    /// Say quietly which sync service the book is in — and, once per book,
    /// that writing history kept inside a synced folder is at risk, with the
    /// way out. Only on a real launch (`announce`); tests start silent.
    pub(crate) fn note_where_it_syncs(&mut self, announce: bool) {
        let root = self.project.root.clone();
        self.cloud = grimoire_core::cloud::detect(&root);
        self.history_in_book = self.timeline.is_none() && sessions::history_in_book(&root);
        let Some(client) = self.cloud.filter(|_| announce) else {
            return;
        };
        let told = root.join(".grimoire").join("history-notice");
        if self.history_in_book && !told.exists() {
            self.msg = format!(
                "writing history is inside this {} folder, where sync can damage it · \
                 Esc › Move writing history out (your writing is safe either way)",
                client.label()
            );
            let _ = fs::create_dir_all(root.join(".grimoire"));
            let _ = fs::write(&told, "shown\n");
        } else if self.msg.is_empty() {
            self.msg = format!("in {} · conflicts are caught and kept", client.label());
        } else {
            self.msg = format!("{} · in {}", self.msg, client.label());
        }
    }

    fn move_history_out(&mut self) {
        if self.timeline.is_some() {
            return;
        }
        let root = self.project.root.clone();
        match sessions::move_history_out(&root) {
            Ok(dir) => {
                self.history_in_book = false;
                self.sessions_on = sessions::is_enabled(&root);
                self.msg = format!(
                    "writing history moved out of the project to {} (the old copy is in the trash)",
                    dir.display()
                );
            }
            Err(e) => self.msg = format!("history not moved: {e}"),
        }
    }

    /// Function keys drive the timer and the music, from either pane, so they
    /// never collide with typing.
    pub fn on_function_key(&mut self, n: u8) {
        match n {
            2 => self.pomo.toggle(),
            3 => {
                self.pomo.reset();
                self.msg = "timer reset".into();
                self.end_sprint("timer reset, sprint stopped");
            }
            4 => self.music.send(music::Cmd::Prev),
            5 => self.music.send(music::Cmd::PlayPause),
            6 => self.music.send(music::Cmd::Next),
            7 => self.open_player(),
            8 => self.spelling(),
            10 => self.toggle_outline(),
            11 => self.toggle_secondary(),
            _ => {}
        }
    }

    pub fn refresh_visible(&mut self) {
        self.visible = self.project.visible();
        if self.sel >= self.visible.len() {
            self.sel = self.visible.len().saturating_sub(1);
        }
    }

    /// Breadcrumb for the editor pane title.
    pub fn open_title(&self) -> String {
        let Some(i) = self.open else {
            return "no scene".into();
        };
        let scene = &self.project.nodes[i].title;
        match self.parents[i] {
            Some(p) => format!("{} / {}", self.project.nodes[p].title, scene),
            None => scene.clone(),
        }
    }

    /// Push editor contents back into the open node.
    pub fn flush(&mut self) {
        self.page_follows_source();
        self.capture_productivity();
        self.flush_active_editor();
        if let Some(other) = &self.views.other
            && let Some(i) = other.open
        {
            let text = other.editor.text();
            if text != self.project.nodes[i].body {
                self.project.nodes[i].body = text;
                self.mark_changed(i);
            }
        }
    }
    fn flush_active_editor(&mut self) {
        if let Some(i) = self.open {
            let text = self.editor.text();
            if text != self.project.nodes[i].body {
                self.project.nodes[i].body = text;
                self.mark_changed(i);
                self.last_caret = None;
                self.manual_scroll = false;
                if !self.project.nodes[i].read_only && self.focus.is_editor() {
                    self.observe_deck(grimoire_core::tutorial::Event::TextEdited);
                    if self.views.active == Pane::Secondary {
                        self.observe_deck(grimoire_core::tutorial::Event::SecondaryEdited);
                    }
                }
                // Typed since: Ctrl-Z is about this scene again.
                self.replace_undoable = false;
                self.replace_redoable = false;
            }
        }
    }

    /// A scene's text changed in memory; autosave will pick it up.
    fn mark_changed(&mut self, i: usize) {
        if self.project.nodes[i].read_only {
            self.refuse_read_only(i);
            return;
        }
        self.project.nodes[i].dirty = true;
        let now = Instant::now();
        self.last_edit = Some(now);
        self.unsaved_since.get_or_insert(now);
    }

    /// A file that isn't UTF-8 is shown, never changed: whatever just
    /// happened to it in memory is put back from disk, and the writer is told
    /// why. Writing it would replace the bytes that couldn't be read.
    fn refuse_read_only(&mut self, i: usize) {
        if let Some(why) = self.project.nodes[i].disk.unavailable.clone()
            && self.project.nodes[i].never_read()
        {
            if self.open == Some(i) {
                self.editor = self.page_editor("");
            }
            self.msg = format!(
                "{} can't be edited yet: {}",
                self.project.nodes[i].title, why.why
            );
            return;
        }
        let _ = self.project.nodes[i].read_disk();
        if self.open == Some(i) {
            let (cy, cx) = (self.editor.cy, self.editor.cx);
            self.editor = self.page_editor(&self.project.nodes[i].body);
            self.editor.place(cy, cx);
        }
        self.msg = format!(
            "{} isn't UTF-8 text, so WrOS shows it but won't change it. Resave it as UTF-8 to edit it here",
            self.project.nodes[i].title
        );
    }

    fn open_scene(&mut self, idx: usize) {
        self.flush();
        if let Err(e) = self.ensure_document_claims() {
            self.rescue();
            self.save_state = SaveState::Failed(e.to_string());
            self.msg = format!("cannot replace either editor: {e}; both buffers kept");
            return;
        }
        let path = self.project.nodes[idx].path.clone();
        if self.view_open(Pane::Secondary) == Some(idx) {
            self.views.secondary_visible = true;
            self.activate_editor(Pane::Secondary);
            self.msg =
                "already open in the independent editor · no duplicate buffer created".into();
            return;
        }
        if let Ok(relative) = path.strip_prefix(&self.project.root) {
            match self.views.registry.owner_for(relative) {
                Ok(Some(Pane::Primary)) => {
                    self.activate_editor(Pane::Primary);
                    self.msg =
                        "already open in the primary editor · selection and undo retained".into();
                    return;
                }
                Ok(Some(Pane::Secondary)) => {
                    self.views.secondary_visible = true;
                    self.activate_editor(Pane::Secondary);
                    self.msg =
                        "already open in the independent editor · no duplicate buffer created"
                            .into();
                    return;
                }
                Err(e)
                    if !self.project.nodes[idx].read_only
                        && !self.project.nodes[idx].never_read() =>
                {
                    self.msg = format!("can't verify document: {e}");
                    return;
                }
                _ => {}
            }
        }
        self.activate_editor(Pane::Primary);
        // Always the file as it is now: something else may have written it
        // since the book was read.
        let mut parked = None;
        match self.project.check_disk(idx, true) {
            Ok(change @ (DiskChange::Gone | DiskChange::GoneParked(_))) => {
                self.take_disk_change(idx, change);
                return;
            }
            Ok(change) => {
                let beside = matches!(change, DiskChange::Parked(_));
                self.take_disk_change(idx, change);
                parked = beside.then(|| self.msg.clone());
            }
            Err(_) => {}
        }
        if !self.project.nodes[idx].read_only && !self.project.nodes[idx].never_read() {
            let Ok(relative) = path.strip_prefix(&self.project.root) else {
                self.msg = "can't edit a file outside the project".into();
                return;
            };
            match self.views.registry.assign(Pane::Primary, relative) {
                Ok(Assignment::Assigned) => {}
                Ok(Assignment::OwnedBy(_)) => {
                    self.msg = "that file already has an editor".into();
                    return;
                }
                Err(e) => {
                    self.msg = format!("can't verify document: {e}");
                    return;
                }
            }
        } else {
            self.views.registry.release(Pane::Primary);
            // Read-only viewing remains available even when identity cannot
            // be verified; no write path is enabled by this best-effort claim.
            if let Ok(relative) = path.strip_prefix(&self.project.root) {
                let _ = self.views.registry.assign(Pane::Primary, relative);
            }
        }
        self.save_resume(false);
        // Park this scene's undo so coming back to it still undoes.
        if let Some(i) = self.open {
            let path = self.project.nodes[i].path.clone();
            self.undo_stash.insert(path, self.editor.take_history());
        }
        self.editor = self.page_editor(&self.project.nodes[idx].body);
        if let Some(h) = self.undo_stash.remove(&self.project.nodes[idx].path) {
            self.editor.set_history(h);
        }
        self.open = Some(idx);
        self.focus = self.editor_focus();
        self.msg = parked.unwrap_or_default();
    }

    /// Ctrl-S. Autosave does this on its own; pressing it is never wrong.
    pub fn save(&mut self) {
        let before = self.project.dirty_count();
        self.flush();
        let pending = self.project.dirty_count().max(before);
        // Words still waiting on a file that can't be checked yet aren't
        // saved, and the status bar already says they're waiting.
        self.put_beside = false;
        if self.commit_saves() && !matches!(self.save_state, SaveState::Waiting(_)) {
            let recorded = self.checkpoint_productivity(true);
            // Where the words went instead is what the writer has to know.
            if !self.put_beside {
                self.msg = match pending {
                    0 => "all saved".into(),
                    1 => "saved".into(),
                    n => format!("saved {n} scenes"),
                };
                if pending > 0 && self.no_history.is_some() {
                    self.say_no_history();
                }
            }
            if !self.journal.warning.is_empty() {
                self.msg.push_str(&format!("; {}", self.journal.warning));
            }
            if !recorded {
                self.msg
                    .push_str(&format!("; {}", self.productivity.warning));
            }
        }
    }

    /// The words are safe on disk, but there's no going back to an earlier
    /// version of them: a writer should know that.
    fn say_no_history(&mut self) {
        let why = self.no_history.as_deref().unwrap_or("no room for them");
        self.msg = format!("saved, but earlier versions can't be kept just now ({why})");
    }

    /// Keep the scene as it was before this session first changed it, so "how
    /// it was this morning" is never lost. When it can't be kept yet, the text
    /// waits here: the save that follows writes over the only other copy.
    fn keep_from_before(&mut self, path: PathBuf) -> Result<()> {
        if self.pre_snapshotted.contains(&path) {
            return Ok(());
        }
        let before = match self.unkept.remove(&path) {
            Some(before) => before,
            None => match fs::read_to_string(&path) {
                Ok(before) => before,
                Err(_) => return Ok(()),
            },
        };
        if let Err(e) = history::snapshot(&self.project.root, &path, &before, None) {
            self.unkept.insert(path, before);
            return Err(e);
        }
        self.pre_snapshotted.insert(path);
        Ok(())
    }

    /// Write every changed scene, keeping history as it goes. On a failure
    /// the words go to recovery and the status bar says so. True when
    /// everything that needed saving was saved.
    pub fn commit_saves(&mut self) -> bool {
        self.commit_saves_inner(true)
    }

    /// A recovery copy is enough to leave the project open or close it safely.
    /// Its files can only be changed when the project itself is here.
    fn save_before_project_change(&mut self) -> bool {
        if !self.commit_saves() {
            return false;
        }
        if self.folder_is_away() {
            self.msg = "The project's folder isn't there. Try again when it is back.".into();
            return false;
        }
        true
    }

    fn commit_saves_inner(&mut self, record_timeline: bool) -> bool {
        self.flush();
        self.last_attempt = Some(Instant::now());
        if self.folder_is_away() {
            return self.hold_words();
        }
        if let Err(e) = self.ensure_document_claims() {
            self.rescue();
            self.save_state = SaveState::Failed(e.to_string());
            self.msg =
                format!("saving paused: {e}. Both buffers retained; recovery copies attempted.");
            return false;
        }
        let root = self.project.root.clone();
        let dirty: Vec<usize> = (0..self.project.nodes.len())
            .filter(|&i| self.project.nodes[i].dirty && self.project.nodes[i].kind == Kind::Scene)
            .collect();
        if dirty.is_empty() {
            self.unsaved_since = None;
            // What an earlier save couldn't keep may find room now.
            for path in self.unkept.keys().cloned().collect::<Vec<_>>() {
                let _ = self.keep_from_before(path);
            }
            return true;
        }
        // A history that can't be written is no reason to hold back the words.
        // The timeline has them too, when it works.
        let plain_history = self.timeline.as_ref().is_none_or(|t| !t.last_record_ok());
        let mut no_history = None;
        // Those that an earlier save couldn't keep are tried again too.
        let mut first: Vec<PathBuf> = self.unkept.keys().cloned().collect();
        for &i in &dirty {
            let path = &self.project.nodes[i].path;
            if !self.unkept.contains_key(path) {
                first.push(path.clone());
            }
        }
        for path in first {
            if let Err(e) = self.keep_from_before(path)
                && plain_history
            {
                no_history = Some(project::short_reason(&e));
            }
        }
        let report = self.project.save_dirty();
        if !report.saved.is_empty() {
            // Quit can be tried again before the next tick sees the edit.
            self.deck.shell.backup.copies.stay();
            let now = Instant::now();
            if let Some(book) = &mut self.book_file {
                book.saved(now);
            }
            self.deck.shell.backup.sync.saved(now);
            self.deck.shell.backup.auto.observe(now, true);
            self.note_saved_after_move(&root);
        }
        self.put_beside |= !report.parked.is_empty() || !report.gone.is_empty();
        for (i, copy) in &report.parked {
            self.take_disk_change(*i, DiskChange::Parked(copy.clone()));
        }
        for (i, copy) in &report.gone {
            self.take_disk_change(*i, DiskChange::GoneParked(copy.clone()));
        }
        // Waiting on a file that can't be read or checked yet: the words stay
        // unsaved in memory, and a copy goes to recovery in case Grimoire
        // closes before the file comes back.
        let no_copy = self.keep_safe(&report.waiting).err();
        let notes_changed = report
            .saved
            .iter()
            .any(|&i| !self.project.nodes[i].in_manuscript);
        let mut fallback_snapshot = false;
        for &i in &report.saved {
            let n = &self.project.nodes[i];
            if plain_history {
                match history::snapshot(&root, &n.path, &n.file_text(), Some(history::GAP)) {
                    Ok(kept) => fallback_snapshot |= kept,
                    Err(e) => no_history = Some(project::short_reason(&e)),
                }
            }
            recovery::clear(&root, &n.path);
        }
        if record_timeline
            && !report.saved.is_empty()
            && let Some(timeline) = &mut self.timeline
        {
            timeline.saved(Instant::now(), fallback_snapshot);
        }
        if notes_changed || (self.codex.is_some() && !report.saved.is_empty()) {
            self.rebuild_codex();
        }
        if report.failed.is_empty() {
            for (i, _) in report.parked.iter().chain(&report.gone) {
                recovery::clear(&root, &self.project.nodes[*i].path);
            }
            if let Some(why) = no_copy {
                self.save_state = SaveState::Failed(why.clone());
                self.msg =
                    format!("{why}. Keep this project open and copy your words somewhere safe.");
                return false;
            }
            if let Some(&i) = report.waiting.first() {
                let n = &self.project.nodes[i];
                let why = n
                    .disk
                    .unavailable
                    .as_ref()
                    .map(|u| u.why.clone())
                    .unwrap_or_else(|| "its file is missing just now".into());
                let wait = format!("{} can't be saved yet: {why}", n.title);
                if !matches!(&self.save_state, SaveState::Waiting(w) if *w == wait) {
                    self.msg =
                        format!("{wait}. Your words are kept and will be saved once it can be.");
                }
                self.save_state = SaveState::Waiting(wait);
                self.save_resume(false);
                return true;
            }
            self.save_state = SaveState::Saved(Instant::now());
            if self.project.dirty_count() == 0 {
                self.journal_saved(&report.saved);
            }
            self.unsaved_since = None;
            self.save_resume(false);
            let news = no_history.is_some() && self.no_history.is_none();
            // A scene that was changed elsewhere is said first. This can wait
            // for the next save.
            if !news || report.parked.is_empty() && report.gone.is_empty() {
                self.no_history = no_history;
                if news {
                    self.say_no_history();
                }
            }
            return true;
        }
        let mut kept = no_copy.is_none();
        for (i, _) in &report.failed {
            kept &= recovery::keep_somewhere(&self.project, *i).is_ok();
        }
        let (i, why) = &report.failed[0];
        let title = self.project.nodes[*i].title.clone();
        self.save_state = SaveState::Failed(why.clone());
        self.msg = if kept {
            format!(
                "couldn't save {title} ({why}) · your words are kept safe and will be offered back"
            )
        } else {
            format!(
                "couldn't save {title} ({why}), and couldn't keep a copy either; copy your text somewhere"
            )
        };
        false
    }

    /// Copies of words that can't go to their files yet, in case WrOS closes
    /// before they can. An error, in words, when one of them has no safe place.
    fn keep_safe(&self, waiting: &[usize]) -> std::result::Result<(), String> {
        let mut lost = Ok(());
        // What stands where the project was isn't its own: nothing is put there.
        let away = self.folder_is_away();
        for &i in waiting {
            let n = &self.project.nodes[i];
            let kept = if away {
                recovery::away::keep(&self.project, i)
            } else {
                recovery::keep_somewhere(&self.project, i)
            };
            if let Err(e) = kept
                && lost.is_ok()
            {
                lost = Err(format!(
                    "couldn't save {}, or keep a copy of it ({})",
                    n.title,
                    project::short_reason(&e)
                ));
            }
        }
        lost
    }

    /// Has the project's folder gone? One that's emptied down to WrOS's own
    /// files is still there.
    ///
    /// Once it has gone, something else in its place isn't this project: a
    /// drive with another one on it.
    fn folder_is_away(&self) -> bool {
        let root = &self.project.root;
        (!project::is_here(root) && !root.join(".grimoire").is_dir())
            || self.project.root_was_replaced()
            || (self.away && !self.project.is_still_there())
    }

    /// The project's folder isn't there: a drive was pulled out, a network
    /// drive dropped, the folder was moved while it was open. Nothing in it
    /// was deleted. The whole project stays open, and the words that aren't in
    /// it yet wait on this computer. False when they have no safe place.
    fn hold_words(&mut self) -> bool {
        let unsaved: Vec<usize> = (0..self.project.nodes.len())
            .filter(|&i| self.project.nodes[i].dirty && self.project.nodes[i].kind == Kind::Scene)
            .collect();
        let told = std::mem::replace(&mut self.away, true);
        if !told {
            // A save can see the returning folder before the next disk check.
            self.put_beside = false;
        }
        let retry = matches!(self.save_state, SaveState::Failed(_));
        if let Err(why) = self.keep_safe(&unsaved) {
            self.save_state = SaveState::Failed(why.clone());
            self.msg = format!(
                "the project's folder isn't there just now, and {why}. Keep it open and copy your words somewhere safe."
            );
            return false;
        }
        self.save_state = SaveState::Waiting(PROJECT_AWAY.into());
        self.unsaved_since = None;
        if !told || retry {
            self.msg = PROJECT_AWAY.into();
        }
        true
    }

    /// Save, and say whether this can close without losing a word: all of it is
    /// in its scenes, or on this computer while the project's folder is away.
    pub(crate) fn words_are_safe(&mut self) -> bool {
        self.commit_saves() && (self.project.dirty_count() == 0 || self.folder_is_away())
    }

    /// Was something written that isn't safe yet? While the project's folder is
    /// away, words are safe on this computer, though its scenes don't have them.
    pub(crate) fn words_wait(&self) -> bool {
        self.project.dirty_count() > 0 && (self.unsaved_since.is_some() || !self.folder_is_away())
    }

    /// The project's folder is there again: what waited for it can be saved.
    fn welcome_back(&mut self) {
        self.away = false;
        self.set_baseline(self.baseline);
        if !self.commit_saves() || self.project.dirty_count() != 0 || self.put_beside {
            return;
        }
        if self.no_history.is_some() {
            self.say_no_history();
        } else {
            self.msg = "the project's folder is back · all saved".into();
        }
    }

    /// Something to read once a project has closed while its folder was away:
    /// where the words are that couldn't go into it.
    pub fn parting_words(&self) -> Option<String> {
        (self.away && self.project.dirty_count() > 0).then(|| {
            format!(
                "The project's folder isn't there just now. What you wrote since is kept on this \
                 computer, and offered when you open the project again:\n  {}",
                recovery::away::folder(&self.project.root).display()
            )
        })
    }

    /// "Today" starts again at midnight, even with Grimoire left open.
    /// A selection or scroll moved in the pins is written once they're left.
    /// Leaving the pins writes their place, once. The wheel over them from
    /// another pane only moves them in memory; quitting writes that.
    pub fn tick_pins(&mut self) {
        let here = self.focus == Focus::Pins || self.overlay == Overlay::Pins;
        if std::mem::replace(&mut self.pins_were_here, here) && !here {
            self.pins.flush();
        }
    }

    pub fn tick_today(&mut self) {
        self.tick_today_at(today_string());
    }

    pub(crate) fn tick_today_at(&mut self, date: String) {
        if date != self.baseline_date {
            // The day that's ending goes into the Progress page's record.
            self.note_day(true);
            self.day_noted = None;
            self.baseline_date = date;
            self.set_baseline(DayTotals::project(&self.project, true));
            if self.msg.starts_with(CHALLENGE_NOTICE_PREFIX) {
                self.msg.clear();
            }
        }
        self.note_day(false);
        self.say_todays_challenge();
    }

    fn say_todays_challenge(&mut self) {
        use grimoire_core::challenges;
        use grimoire_core::statefile::{self, Validate};

        let date = self.baseline_date.as_str();
        if self.overlay != Overlay::None || self.challenge_days_checked.contains(date) {
            return;
        }
        self.challenge_days_checked.insert(date.to_owned());
        // Opening the desk only reads an existing assignment. Challenges… assigns exercises.
        if self.productivity.config.challenges
            && let Ok(path) = challenges::path(date)
            && let Ok(Some(bytes)) = statefile::read(&self.project.root, &path)
            && let Ok(day) = serde_json::from_slice::<challenges::Day>(&bytes)
            && day.date == date
            && day.validate().is_ok()
            && let Some(exercise) = day
                .assignments
                .first()
                .and_then(|a| challenges::exercise(&a.record_id))
        {
            self.msg = format!("{CHALLENGE_NOTICE_PREFIX}{}", exercise.title);
        }
    }

    /// Write the day's words down for the Progress page when they've changed:
    /// at most every half minute while writing, and always when `now`.
    pub fn note_day(&mut self, now: bool) {
        let recent = self
            .day_noted
            .is_some_and(|(at, _)| at.elapsed() < Duration::from_secs(30));
        if recent && !now {
            return;
        }
        let (counts, without_footnotes) = self.day_counts();
        // A day nothing was written stays off the record.
        if self.day_noted.is_none()
            && counts.written == 0
            && without_footnotes.is_none_or(|c| c.written == 0)
        {
            return;
        }
        let Ok(date) = chrono::NaiveDate::parse_from_str(&self.baseline_date, "%Y-%m-%d") else {
            return;
        };
        let day = Day {
            date,
            total: counts.total,
            written: counts.written,
            without_footnotes,
        };
        if self.day_noted.is_none_or(|(_, previous)| previous != day)
            && days::record(&self.project.root, day).is_ok()
        {
            self.day_noted = Some((Instant::now(), day));
        }
    }

    pub(crate) fn today_is_rest_day(&self) -> bool {
        self.productivity
            .config
            .schedule
            .as_ref()
            .is_some_and(|schedule| schedule.rest_days.contains(&self.baseline_date))
    }

    /// Deleting a scene, or bringing one back, isn't writing: it moves the
    /// day's starting point by the same amount, so "today" doesn't change.
    fn keep_today(&mut self, before: DayTotals, after: DayTotals) {
        if after != before {
            let adjusted = |baseline: usize, before: usize, after: usize| {
                (baseline + after).saturating_sub(before)
            };
            self.set_baseline(DayTotals {
                total: adjusted(self.baseline.total, before.total, after.total),
                without_footnotes: self
                    .baseline
                    .without_footnotes
                    .zip(before.without_footnotes)
                    .zip(after.without_footnotes)
                    .map(|((baseline, before), after)| adjusted(baseline, before, after)),
            });
            if before.total != after.total
                && let Some(s) = &mut self.sprint
            {
                s.start = adjusted(s.start, before.total, after.total);
            }
        }
    }

    fn set_baseline(&mut self, n: DayTotals) {
        // A new date needs its own baseline even if the word total stayed the same.
        self.baseline = n;
        let dir = self.project.root.join(".grimoire");
        write_baseline(&dir, &dir.join("progress.toml"), &self.baseline_date, n);
    }

    /// After a failed or waiting save, the next try waits out [`RETRY`] —
    /// however it's asked for.
    fn may_retry(&self) -> bool {
        match self.save_state {
            SaveState::Failed(_) | SaveState::Waiting(_) => {
                self.last_attempt.is_none_or(|t| t.elapsed() >= RETRY)
            }
            _ => true,
        }
    }

    pub fn autosave_tick(&mut self) {
        if self.project.dirty_count() == 0 {
            self.unsaved_since = None;
            return;
        }
        let idle = self.last_edit.is_none_or(|t| t.elapsed() >= AUTOSAVE_IDLE);
        let overdue = self
            .unsaved_since
            .is_some_and(|t| t.elapsed() >= AUTOSAVE_MAX);
        if (idle || overdue) && self.may_retry() {
            self.commit_saves();
        }
    }

    /// Called every tick. Every couple of seconds, look for scenes changed,
    /// added or removed on disk by something else and take them in; see
    /// [`Project::check_disk`]. Nothing written elsewhere is overwritten, and
    /// nothing unsaved here is dropped: it's parked beside the scene instead.
    pub fn sync_tick(&mut self) {
        let due = self
            .last_disk_check
            .is_none_or(|t| t.elapsed() >= DISK_CHECK);
        if due {
            self.last_disk_check = Some(Instant::now());
            self.flush();
            if self.folder_is_away() {
                if !self.away {
                    self.commit_saves();
                    self.away = true;
                    if !matches!(self.save_state, SaveState::Failed(_)) {
                        self.msg = PROJECT_AWAY.into();
                    }
                }
                return;
            }
            if self.away {
                self.welcome_back();
            }
            if let Err(e) = self.ensure_document_claims() {
                self.rescue();
                self.save_state = SaveState::Failed(e.to_string());
                self.last_attempt = Some(Instant::now());
                self.msg =
                    format!("document identity changed: {e}. Both buffers kept; reloading paused.");
                return;
            }
            let mut notes_changed = false;
            let split = self.baseline.without_footnotes.is_some();
            for i in 0..self.project.nodes.len() {
                let before = DayTotals::scene(&self.project.nodes[i], split);
                // An error is a file caught mid-write by a sync client: next time.
                if let Ok(change) = self.project.check_disk(i, false) {
                    notes_changed |=
                        change != DiskChange::Same && !self.project.nodes[i].in_manuscript;
                    // A scene downloading isn't writing: "today" doesn't move.
                    if change == DiskChange::Available {
                        self.keep_today(before, DayTotals::scene(&self.project.nodes[i], split));
                    }
                    self.take_disk_change(i, change);
                }
            }
            self.refresh_pin_sources();
            self.refresh_journal_source();
            self.refresh_workflow_sources();
            if notes_changed {
                // A note's names feed the codex and the spellchecker.
                self.refresh_names();
            }
            if !self.tree_stale && self.project.tree_is_stale() {
                self.tree_stale = true;
            }
        }
        if self.tree_stale {
            self.reload_after_sync();
        }
    }

    /// Say what a change on disk meant, and show it if it's the open scene.
    fn take_disk_change(&mut self, i: usize, change: DiskChange) {
        let title = self.project.nodes[i].title.clone();
        let open =
            self.open == Some(i) || self.views.other.as_ref().is_some_and(|v| v.open == Some(i));
        let name = |p: &Path| {
            p.file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default()
        };
        if change != DiskChange::Same
            && let Some(book) = &mut self.book_file
        {
            book.saved(Instant::now());
        }
        match change {
            DiskChange::Same => {}
            DiskChange::Adopted => {
                if open {
                    self.update_document_editor(i);
                    let m = self.mod_label();
                    self.msg = format!(
                        "{title} was changed outside WrOS · showing that version ({m}Z goes back)"
                    );
                }
            }
            DiskChange::Parked(copy) => {
                if open {
                    self.update_document_editor(i);
                }
                self.msg = format!(
                    "{title} was changed elsewhere while you were writing · that version is the scene now, and yours is beside it as “{}”",
                    name(&copy)
                );
                self.tree_stale = true;
            }
            DiskChange::Gone => {
                if open {
                    self.msg = format!("{title} was moved or deleted outside WrOS");
                }
                self.tree_stale = true;
            }
            DiskChange::GoneParked(copy) => {
                self.msg = format!(
                    "{title} was moved or deleted outside WrOS · your unsaved words are in the Trash as “{}”",
                    name(&copy)
                );
                self.tree_stale = true;
            }
            DiskChange::Unavailable(why) => {
                // An empty file may stay empty: the next start offers these.
                let kept = why == project::Unavailable::empty() && self.keep_safe(&[i]).is_ok();
                if open || self.project.nodes[i].dirty {
                    self.msg = if kept {
                        format!(
                            "{title}: {} · the words here are kept, and offered next time if they aren't back by then",
                            why.why
                        )
                    } else {
                        format!(
                            "{title}: {} · what's here is kept, and nothing is saved over it until it can be read",
                            why.why
                        )
                    };
                }
            }
            DiskChange::Available => {
                if !self.project.nodes[i].dirty {
                    recovery::clear(&self.project.root, &self.project.nodes[i].path);
                }
                if open {
                    self.update_document_editor(i);
                    self.msg = format!("{title} can be read again");
                }
            }
        }
    }

    /// Take in files added or removed elsewhere. Unsaved words are saved (or
    /// parked) first, so re-reading the tree can't drop them; if something
    /// can't be saved yet, this waits for a later tick.
    fn reload_after_sync(&mut self) {
        // A save that failed waits out its backoff here too, and a re-read
        // that failed isn't tried again every frame.
        if !self.may_retry() || self.reload_failed.is_some_and(|t| t.elapsed() < RETRY) {
            return;
        }
        if !self.commit_saves() || self.project.dirty_count() != 0 {
            // Waiting is not failure, but it is NOT permission to detach a
            // dirty missing/unreadable document. A later disk check parks it.
            return;
        }
        self.tree_stale = false;
        if let Err(e) = self.reload_tree() {
            self.msg = format!("couldn't re-read the project: {e}");
            self.reload_failed = Some(Instant::now());
            self.tree_stale = true;
            return;
        }
        self.reload_failed = None;
        if let Err(e) = self.ensure_document_claims() {
            self.rescue();
            self.save_state = SaveState::Failed(e.to_string());
            self.msg = format!("reloaded, but saving paused: {e}; both buffers kept");
        }
    }

    /// The scene open in `pane` isn't where it `was` any more. If the same
    /// words turned up somewhere else, it was moved or renamed there: follow
    /// it. Not to one that was `alike` all along, as a new project's empty
    /// scenes are; and where a whole part moved, to the one in the same place
    /// in it. Between two that fit equally well there's no telling. Otherwise
    /// it closes, or the next words would be typed into nothing.
    fn follow_or_close(&mut self, pane: Pane, was: &project::Node, alike: &[PathBuf]) {
        let same_place = |p: &Path| {
            let parts = p.components().rev().zip(was.path.components().rev());
            parts.take_while(|(a, b)| a == b).count()
        };
        let fits: Vec<(usize, usize)> = was
            .seen
            .map(|fp| {
                (self.project.nodes.iter().enumerate())
                    .filter(|(j, n)| {
                        n.kind == Kind::Scene
                            && !n.parked
                            && !self.project.in_trash(*j)
                            && n.seen == Some(fp)
                            && !alike.contains(&n.path)
                    })
                    .map(|(j, n)| (same_place(&n.path), j))
                    .collect()
            })
            .unwrap_or_default();
        let best = fits.iter().map(|&(place, _)| place).max();
        let mut nearest = fits.iter().filter(|&&(place, _)| Some(place) == best);
        let moved = match (nearest.next(), nearest.next()) {
            (Some(&(_, j)), None) => Some(j),
            _ => None,
        };
        // Never two views of one document.
        if let Some(j) = moved.filter(|&j| self.view_open(pane.other()) != Some(j)) {
            self.with_editor_view(pane, |app| {
                app.open = Some(j);
                if app.editor.text() != app.project.nodes[j].body {
                    // What wasn't saved is kept already: show what the moved
                    // file says, or the next key would write over it.
                    app.editor.set_text(&app.project.nodes[j].body);
                }
            });
            if self.views.active == pane {
                self.reveal(j);
            }
            self.msg = format!(
                "{} was moved outside WrOS · followed it",
                self.project.nodes[j].title
            );
            return;
        }
        self.undo_stash.remove(&was.path);
        self.with_editor_view(pane, |app| {
            app.open = None;
            app.editor = app.page_editor("");
        });
        if pane == Pane::Secondary {
            self.views.secondary_visible = false;
        }
        if self.focus.pane() == Some(pane) {
            self.focus = Focus::Tree;
        }
    }

    /// Save everything before quitting — and where you were, and the session
    /// if session history is on. False (with a message) if something couldn't
    /// be saved; its words are in recovery either way.
    pub fn try_quit(&mut self) -> bool {
        self.project_settings_are_safe() && self.finish_quit()
    }

    /// The save pass also used when the session is already closing.
    pub(crate) fn finish_quit(&mut self) -> bool {
        self.save_for_exit() && self.sync_before_leave() && self.copy_before_leave()
    }

    /// The same as [`App::sync_tick`], without the wait.
    #[cfg(test)]
    pub(crate) fn look_at_the_disk(&mut self) {
        self.last_disk_check = None;
        self.sync_tick();
    }

    pub(crate) fn project_settings_are_safe(&mut self) -> bool {
        if self.stuck_on.is_some() {
            self.msg = "Finish with the project settings box before leaving.".into();
            return false;
        }
        true
    }

    fn save_before_leaving(&mut self) -> bool {
        self.project_settings_are_safe() && self.save_for_exit()
    }

    fn save_for_exit(&mut self) -> bool {
        self.page_follows_source();
        if !self.keep_detached_source() {
            return false;
        }
        // Outline is independent of the missing project.
        if self.folder_is_away() {
            return self.words_are_safe() && self.notes_are_safe();
        }
        if !self.commit_saves() || self.project.dirty_count() != 0 || !self.notes_are_safe() {
            return false;
        }
        if !self.checkpoint_productivity(true) {
            self.msg = format!(
                "Exit observation not recorded: {}. Pending metric groups retained; explicit force quit may lose uncheckpointed metrics (not saved prose).",
                self.productivity.warning
            );
            return false;
        }
        self.save_resume(true);
        self.save_deck();
        self.note_day(true);
        if !self.journal_exit_checkpoint() {
            return false;
        }
        if crate::installed_session() {
            self.end_timeline_session(chrono::Local::now());
        } else if self.sessions_on && sessions::has_writing(&self.project.root) {
            // Keep this local snapshot even when a Git remote is configured.
            let _ = sessions::commit_session(&self.project.root, chrono::Local::now());
        }
        true
    }

    /// Last resort after a crash: keep every unsaved scene in recovery rather
    /// than trusting a half-broken state to write the real files. False when
    /// some of them have no safe copy anywhere.
    pub fn rescue(&mut self) -> bool {
        let flushed =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.flush())).is_ok();
        let unsaved: Vec<usize> = (0..self.project.nodes.len())
            .filter(|&i| self.project.nodes[i].dirty && self.project.nodes[i].kind == Kind::Scene)
            .collect();
        let source_safe = self.keep_detached_source();
        self.keep_safe(&unsaved).is_ok() && source_safe && flushed
    }

    // ---- undo, cut and paste -------------------------------------------

    fn apply_frontmatter_and_reindex(&mut self, idx: usize, front: Option<String>) {
        Self::apply_frontmatter(&mut self.project.nodes[idx], front);
        self.rebuild_codex();
    }

    fn apply_frontmatter(node: &mut grimoire_core::project::Node, front: Option<String>) {
        node.front = front;
        node.pov = node.meta("pov");
        node.status = node.meta("status");
        node.compile = !node.parked
            && node
                .meta("compile")
                .map(|v| !matches!(v.to_lowercase().as_str(), "false" | "no" | "0"))
                .unwrap_or(true);
        node.title = grimoire_core::project::display_title(&node.path, node.front.as_deref());
    }

    /// Is there something done in the tree to take back (`back`), or to do
    /// again? That goes without an open scene too.
    pub(crate) fn has_tree_step(&self, back: bool) -> bool {
        let steps = if back {
            &self.tree_undo
        } else {
            &self.tree_redo
        };
        !steps.is_empty()
    }

    pub fn undo(&mut self) {
        if !self.focus.is_editor() || self.open.is_none() || self.replace_undoable {
            self.tree_step(true);
            return;
        }
        let current_front = self.open.map(|i| self.project.nodes[i].front.clone());
        if let Some(meta) = self.editor.undo_step_with_meta(current_front) {
            let mut front_changed = false;
            if let (Some(i), Some(front)) = (self.open, meta)
                && !self.project.nodes[i].read_only
                && self.project.nodes[i].front != front
            {
                self.apply_frontmatter_and_reindex(i, front);
                front_changed = true;
            }
            self.flush();
            if front_changed && let Some(i) = self.open {
                self.mark_changed(i);
            }
        } else {
            self.msg = "nothing to undo".into();
        }
    }

    pub fn redo(&mut self) {
        if !self.focus.is_editor() || self.open.is_none() || self.replace_redoable {
            self.tree_step(false);
            return;
        }
        let current_front = self.open.map(|i| self.project.nodes[i].front.clone());
        if let Some(meta) = self.editor.redo_step_with_meta(current_front) {
            let mut front_changed = false;
            if let (Some(i), Some(front)) = (self.open, meta)
                && !self.project.nodes[i].read_only
                && self.project.nodes[i].front != front
            {
                self.apply_frontmatter_and_reindex(i, front);
                front_changed = true;
            }
            self.flush();
            if front_changed && let Some(i) = self.open {
                self.mark_changed(i);
            }
        } else {
            self.msg = "nothing to redo".into();
        }
    }

    pub fn cut(&mut self) {
        if !self.focus.is_editor() || self.open.is_none() {
            return;
        }
        if self.editor.has_selection() && self.page_keeps(None) {
            return;
        }
        match self.editor.selected_text_for_cut() {
            Some(text) if !text.is_empty() => {
                let n = text.chars().count();
                self.clip = text.clone();
                if !self.background || copy_to_clipboard(&text) {
                    self.editor.delete_selection();
                    self.flush();
                    self.msg = format!("Cut {n} character{}", if n == 1 { "" } else { "s" });
                } else {
                    self.msg = "could not copy to the clipboard, so nothing was cut".into();
                }
            }
            _ => self.msg = "nothing selected".into(),
        }
    }

    /// Ctrl-V: what's on the computer's clipboard, or failing that what
    /// was last copied here.
    pub fn paste_clipboard(&mut self) {
        if matches!(
            self.overlay,
            Overlay::PaperDetails { .. } | Overlay::ProjectSources(_)
        ) {
            let text = self.clipboard_text();
            self.paste(&text);
            return;
        }
        if self.overlay == Overlay::Source {
            let text = self.clipboard_text();
            self.paste_source(&text);
            return;
        }
        if matches!(
            self.overlay,
            Overlay::Footnotes { .. } | Overlay::FootnoteReader(_) | Overlay::Help { .. }
        ) {
            return;
        }
        if self.overlay == Overlay::Continuity {
            let text = self.clipboard_text();
            self.paste_continuity(&text);
            return;
        }
        if self.overlay == Overlay::Milestones {
            let text = self.clipboard_text();
            self.paste_milestones(&text);
            return;
        }
        if self.overlay == Overlay::ReviewNotes {
            let text = self.clipboard_text();
            self.paste_review_notes(&text);
            return;
        }
        if self.overlay == Overlay::ProseDashboard {
            let text = self.clipboard_text();
            self.paste_prose_dashboard(&text);
            return;
        }
        if self.overlay == Overlay::Lexicon && self.lexicon.page == lexicon::Page::Query {
            let text = self.clipboard_text();
            self.paste_lexicon(&text);
            return;
        }
        if self.overlay == Overlay::Deck(wros::Page::Settings)
            && matches!(
                self.deck.shell.nav.current(),
                shell::Route::BackupForm
                    | shell::Route::WifiConnect
                    | shell::Route::MusicServerForm
                    | shell::Route::UpdateBundleForm
                    | shell::Route::ManualClock
                    | shell::Route::KeyboardWizard
            )
        {
            let text = self.clipboard_text();
            self.paste(&text);
            return;
        }
        if self.overlay != Overlay::None {
            if self.overlay_takes_text() {
                self.paste_overlay(&self.clipboard_text());
            }
            return;
        }
        if !self.focus.is_editor() || self.open.is_none() {
            self.msg = "open a scene and click into it to paste".into();
            return;
        }
        let text = self.clipboard_text();
        if text.is_empty() {
            self.msg = "the clipboard is empty".into();
            return;
        }
        self.paste(&text);
    }

    /// What Ctrl-V would paste.
    pub fn clipboard_text(&self) -> String {
        if self.background {
            read_clipboard().unwrap_or_else(|| self.clip.clone())
        } else {
            self.clip.clone()
        }
    }

    /// A move on the page with Shift (select as it goes) or by word (Ctrl,
    /// Alt): a word left or right, a paragraph up or down, the top or the
    /// end of the scene.
    pub fn editor_move(&mut self, key: Key, select: bool, by_word: bool) {
        if select {
            self.editor.extend_from_here();
        } else {
            self.editor.clear_selection();
        }
        if !by_word && self.page_move(key) {
            return;
        }
        let rows = self.editor.layout(self.edit_width);
        match key {
            Key::Left if by_word => self.editor.word_left(),
            Key::Right if by_word => self.editor.word_right(),
            Key::Up if by_word => self.editor.paragraph_up(),
            Key::Down if by_word => self.editor.paragraph_down(),
            Key::Home if by_word => self.editor.scene_start(),
            Key::End if by_word => self.editor.scene_end(),
            Key::Left => self.editor.left(),
            Key::Right => self.editor.right(),
            Key::Up => self.editor.up(&rows),
            Key::Down => self.editor.down(&rows),
            Key::Home => self.editor.home(&rows),
            Key::End => self.editor.end(&rows),
            Key::PageUp => {
                for _ in 0..self.edit_height.max(1) {
                    self.editor.up(&rows);
                }
            }
            Key::PageDown => {
                for _ in 0..self.edit_height.max(1) {
                    self.editor.down(&rows);
                }
            }
            _ => {}
        }
    }

    /// Ctrl-Backspace / Ctrl-Delete: a word at a time.
    pub fn delete_word(&mut self, back: bool) {
        if self.page_keeps(Some(if back { Key::Backspace } else { Key::Delete })) {
            return;
        }
        if !self.editor.delete_selection() {
            if back {
                self.editor.delete_word_back();
            } else {
                self.editor.delete_word_forward();
            }
        }
        self.flush();
    }

    /// The next English for spellcheck, remembered, and the dictionary
    /// built again for it.
    pub fn next_spelling_language(&mut self) {
        self.spell_lang = self.spell_lang.next();
        let key = self.spell_lang.key().to_string();
        if self.background {
            Self::save_setting(|s| s.spelling = key);
            self.load_speller();
        } else if self.speller.is_some() {
            let mut s = spell::Speller::for_language(self.spell_lang);
            s.add_words(self.speller_words());
            self.speller = Some(s);
        }
        self.msg = format!("spelling in {}", self.spell_lang.name());
    }

    /// Ctrl-A: the whole scene.
    pub fn select_all(&mut self) {
        if self.focus.is_editor() && self.open.is_some() {
            self.editor.select_all();
            let words = self
                .editor
                .selected_text()
                .map_or(0, |t| grimoire_core::notes::count_words(&t));
            self.msg = format!(
                "the whole scene is selected · {} words",
                thousands_plain(words)
            );
        } else {
            self.msg = "open a scene and click into it to select it all".into();
        }
    }

    /// Italics (`*`) or bold (`**`) on the selection or the word at the
    /// cursor, or off again.
    pub fn emphasis(&mut self, mark: &str) {
        if !self.focus.is_editor() || self.open.is_none() {
            self.msg = "open a scene and select some words first".into();
            return;
        }
        let was = (self.editor.text(), self.editor.look());
        if self.editor.toggle_wrap(mark) {
            if was == (self.editor.text(), self.editor.look()) {
                let name = if mark == "*" { "italics" } else { "bold" };
                self.msg = format!("{name} can't start or stop here; select whole words");
            } else if self.editor.selection().is_none() {
                // Nothing on the page shows it yet.
                let (look, name) = match mark {
                    "*" => (self.editor.look()[0], "italic"),
                    _ => (self.editor.look()[1], "bold"),
                };
                self.msg = if look {
                    format!("what you type next is {name}")
                } else {
                    format!("what you type next isn't {name}")
                };
            } else {
                self.msg.clear();
            }
            self.flush();
        } else {
            self.msg = "select some words in one paragraph, or put the cursor in a word".into();
        }
    }

    /// Whether the outline's highlight is on something in the Trash.
    pub fn selection_in_trash(&self) -> bool {
        self.visible
            .get(self.sel)
            .is_some_and(|&i| self.project.in_trash(i) && !self.project.roots.contains(&i))
    }

    /// Take the selected thing out of the Trash, back where it was.
    pub fn restore_selected(&mut self) {
        let Some(idx) = self.visible.get(self.sel).copied() else {
            return;
        };
        let path = self.project.nodes[idx].path.clone();
        let trash = project::trash_dir(&self.project.root);
        // Anything in the Trash comes back: a whole folder, or one scene
        // out of a deleted chapter (to that chapter, where it still is).
        if !self.project.in_trash(idx) || path == trash {
            self.msg = "that isn't in the Trash".into();
            return;
        }
        self.flush();
        if !self.save_before_project_change() {
            return;
        }
        let name = self.project.nodes[idx].title.clone();
        let before = self.day_totals();
        match project::restore_with_moves(&self.project.root, &path) {
            Ok(project::Restored {
                path: to,
                moves: renames,
                note,
            }) => {
                let links = renames.len() > 1;
                self.follow_many(&renames);
                self.record(TreeStep::Moved {
                    what: format!("restore {name}"),
                    batches: vec![renames],
                    links,
                });
                if let Err(e) = self.reload_tree() {
                    self.msg = format!("restored, but couldn't re-read the tree: {e}");
                    return;
                }
                self.keep_today(before, self.day_totals());
                if let Some(i) = self.project.nodes.iter().position(|n| n.path == to) {
                    self.reveal(i);
                }
                let m = self.mod_label();
                self.msg = match note {
                    // It couldn't go exactly where it was: say where it is.
                    Some(note) => format!("restored {name} · {note}"),
                    None => format!("restored {name} · {m}Z puts it back in the Trash"),
                };
                // Recovered words aren't in the outline. They are asked about.
                if to.starts_with(recovery::dir(&self.project.root)) {
                    let items = recovery::pending(&self.project);
                    if !items.is_empty() {
                        self.overlay = Overlay::Recover { items, sel: 0 };
                    }
                }
            }
            Err(e) => self.msg = format!("couldn't restore it: {e:#}"),
        }
    }

    /// Text pasted into the terminal arrives in one piece.
    pub fn paste(&mut self, text: &str) {
        self.note_input();
        if matches!(self.overlay, Overlay::PaperDetails { .. }) {
            self.paste_overlay(text);
            return;
        }
        if matches!(self.overlay, Overlay::ProjectSources(_)) {
            self.paste_project_sources(text);
            return;
        }
        if self.overlay == Overlay::Source {
            self.paste_source(text);
            return;
        }
        if matches!(
            self.overlay,
            Overlay::Footnotes { .. } | Overlay::FootnoteReader(_) | Overlay::Help { .. }
        ) {
            return;
        }
        if self.overlay == Overlay::Continuity {
            self.paste_continuity(text);
            return;
        }
        if self.overlay == Overlay::Milestones {
            self.paste_milestones(text);
            return;
        }
        if self.overlay == Overlay::ReviewNotes {
            self.paste_review_notes(text);
            return;
        }
        if self.overlay == Overlay::ProseDashboard {
            self.paste_prose_dashboard(text);
            return;
        }
        if self.overlay == Overlay::Lexicon {
            self.paste_lexicon(text);
            return;
        }
        if self.overlay == Overlay::Deck(wros::Page::Settings)
            && self.deck.shell.nav.current() == shell::Route::BackupForm
        {
            self.paste_backup_form(text);
            return;
        }
        if self.overlay == Overlay::Deck(wros::Page::Settings)
            && self.deck.shell.nav.current() == shell::Route::WifiConnect
        {
            self.paste_wifi_form(text);
            return;
        }
        if self.overlay == Overlay::Deck(wros::Page::Settings)
            && self.deck.shell.nav.current() == shell::Route::ChangePassword
        {
            self.paste_password_form(text);
            return;
        }
        if self.overlay == Overlay::Deck(wros::Page::Settings)
            && self.deck.shell.nav.current() == shell::Route::MusicServerForm
        {
            self.paste_music_server_form(text);
            return;
        }
        if self.overlay == Overlay::Deck(wros::Page::Settings)
            && self.deck.shell.nav.current() == shell::Route::UpdateBundleForm
        {
            self.paste_update_form(text);
            return;
        }
        if self.overlay == Overlay::Deck(wros::Page::Settings)
            && self.deck.shell.nav.current() == shell::Route::ManualClock
        {
            self.paste_clock_form(text);
            return;
        }
        if self.overlay == Overlay::Deck(wros::Page::Settings)
            && self.deck.shell.nav.current() == shell::Route::KeyboardWizard
        {
            self.paste_keyboard_wizard(text);
            return;
        }
        if matches!(self.overlay, Overlay::Checks { .. }) {
            self.msg = "Writing checks is a reader; pasted commands ignored.".into();
            return;
        }
        if !self.focus.is_editor() || self.open.is_none() {
            return;
        }
        if !self.page_keeps(None) {
            self.editor.replace_selection_with(text);
            self.flush();
        }
    }

    // ---- the command palette -------------------------------------------

    pub fn open_palette(&mut self) {
        self.flush();
        let entries = palette::entries(self);
        self.overlay = Overlay::Palette {
            query: String::new(),
            sel: 0,
            entries,
            under_bar: false,
        };
    }

    /// Point the tree at a node: unfold the way down to it and select it.
    pub fn reveal(&mut self, idx: usize) {
        let mut up = self.parents[idx];
        while let Some(pi) = up {
            self.project.nodes[pi].expanded = true;
            up = self.parents[pi];
        }
        self.refresh_visible();
        if let Some(pos) = self.visible.iter().position(|&v| v == idx) {
            self.sel = pos;
        }
    }

    /// Tree actions act on the tree's selection. From the editor, that should
    /// be the scene you're writing, not wherever the tree was left.
    fn select_open_scene(&mut self) {
        if self.focus.is_editor()
            && let Some(i) = self.open
        {
            self.reveal(i);
        }
    }

    pub(crate) fn essay_section_selected(&self) -> bool {
        if !self.project.meta.is_essay() {
            return false;
        }
        let selected = if self.focus.is_editor() {
            self.open
        } else {
            self.visible.get(self.sel).copied()
        };
        selected.is_none_or(|i| {
            matches!(
                self.project.nodes[i].area,
                Area::Manuscript | Area::Format | Area::Trash
            )
        })
    }

    /// Insert one original Markdown footnote at the active writing cursor.
    /// The content is still edited in the existing scene, not in a parallel
    /// note store. One undo restores the source before the generated markup.
    pub fn insert_new_footnote(&mut self) {
        let Some(i) = self.open.filter(|_| self.focus.is_editor()) else {
            self.msg = "Focus an editable scene before inserting a footnote.".into();
            return;
        };
        if self.project.nodes[i].read_only || self.project.nodes[i].never_read() {
            self.msg = "This source is read-only; footnote insertion was canceled.".into();
            return;
        }
        if self.editor.has_selection() {
            self.msg = "Clear the selection and place the caret for the footnote reference.".into();
            return;
        }
        if self.page_keeps(None) {
            return;
        }
        let ready = (|| -> Result<()> {
            self.ensure_document_claims()?;
            self.check_document(self.views.active)?;
            let node = &self.project.nodes[i];
            anyhow::ensure!(
                node.seen.is_some()
                    && grimoire_core::sync::Fingerprint::read(&node.path) == node.seen,
                "backing source changed or is unreadable; reconcile it before inserting"
            );
            Ok(())
        })();
        if let Err(error) = ready {
            self.msg = format!("Footnote not inserted: {error}");
            return;
        }
        let Some(line) = self.editor.lines.get(self.editor.cy) else {
            self.msg = "The editor caret is unavailable; nothing changed.".into();
            return;
        };
        if self.editor.cx > line.chars().count() {
            self.msg = "The editor caret is out of range; nothing changed.".into();
            return;
        }
        let byte_offset: usize = self.editor.lines[..self.editor.cy]
            .iter()
            .map(|text| text.len() + 1)
            .sum::<usize>()
            + line
                .chars()
                .take(self.editor.cx)
                .map(char::len_utf8)
                .sum::<usize>();
        let original = self.editor.text();
        let insertion = match grimoire_core::footnotes::insert_footnote(&original, byte_offset) {
            Ok(insertion) => insertion,
            Err(e) => {
                self.msg = format!("Footnote not inserted: {e}");
                return;
            }
        };
        // Programmatic source insertion is a single undoable editor step. It
        // is not measured as freshly written prose or awarded as a tutorial
        // text-edit exercise. Actual typing into the definition follows the
        // usual editor, autosave, history and productivity code paths.
        self.editor.set_text(&insertion.markdown);
        self.editor
            .place(insertion.cursor_line, insertion.cursor_column);
        self.project.nodes[i].body = insertion.markdown;
        self.mark_changed(i);
        self.last_caret = None;
        self.manual_scroll = false;
        self.replace_undoable = false;
        self.replace_redoable = false;
        self.msg = format!(
            "[^{}] added · write its definition here · undo restores the original",
            insertion.label
        );
    }

    pub(crate) fn unavailable_action(&self, action: &Action) -> Option<&'static str> {
        if self.desk_view != outline::DeskView::Write
            && matches!(
                action,
                Action::Rename
                    | Action::Delete
                    | Action::Restore
                    | Action::MoveUp
                    | Action::MoveDown
                    | Action::Details
                    | Action::History
                    | Action::Corkboard
                    | Action::NextTk
                    | Action::NextDraft
                    | Action::ToggleOutline
                    | Action::TogglePins
                    | Action::ToggleSecondary
                    | Action::SecondaryPicker
                    | Action::BesidePicker
                    | Action::EditSecondary(_)
                    | Action::Beside(_)
            )
            && !(self.desk_view == outline::DeskView::Second
                && matches!(
                    action,
                    Action::ToggleSecondary | Action::SecondaryPicker | Action::EditSecondary(_)
                ))
        {
            return Some("Switch to Write to use this project command.");
        }
        if matches!(action, Action::FocusMode)
            && self.desk_view != outline::DeskView::Write
            && self.pair.mode == pair::Mode::Solo
        {
            return Some("Switch to Write to use this project command.");
        }
        if !self.desk_accepts_input() {
            return None;
        }
        match action {
            Action::Undo if self.has_outline_undo() => None,
            Action::Undo | Action::Redo if !self.has_active_desk_editor() => {
                Some("Open a note or text field first.")
            }
            Action::Paste if !self.has_active_desk_editor() && !self.box_view_takes_text() => {
                Some("Open a note or text field first.")
            }
            Action::Save if !self.has_active_outline_draft() => {
                Some("Open an Outline note to save it.")
            }
            Action::Cut
            | Action::Copy
            | Action::SelectAll
            | Action::Italic
            | Action::Bold
            | Action::Format(_)
            | Action::Source
            | Action::Page
            | Action::PageBeside
            | Action::InsertFootnote
            | Action::InsertPicture
            | Action::FindInScene
            | Action::FootnoteAtCaret
            | Action::PinCurrent
            | Action::OpenCodex
            | Action::SpellingSuggestions => {
                Some("Focus the manuscript in Write to use this command.")
            }
            _ => None,
        }
    }

    pub fn run_action(&mut self, action: Action) {
        if let Some(reason) = self.unavailable_action(&action) {
            self.msg = reason.into();
            return;
        }
        self.overlay = Overlay::None;
        match action {
            Action::OutlineBeside => self.toggle_outline_beside(),
            Action::Outline(action) => self.run_outline_action(action),
            Action::OutlineConnection(action) => self.run_connection_action(action),
            Action::DeskPair(command) => self.pair_command(command),
            Action::SwitchDeskView(view) => self.switch_desk_view(view),
            Action::OpenWidget(kind) => self.open_widget(kind),
            Action::NewScene | Action::NewChapter | Action::NewPart | Action::NewFolder => {
                self.switch_desk_view(outline::DeskView::Write);
                self.select_open_scene();
                self.start_create(match action {
                    Action::NewScene => New::Scene,
                    Action::NewChapter => New::Chapter,
                    Action::NewPart => New::Part,
                    _ => New::Folder,
                });
            }
            Action::Rename => {
                self.select_open_scene();
                self.start_rename();
            }
            Action::Delete => {
                self.select_open_scene();
                self.start_delete();
            }
            Action::History => self.open_history(),
            Action::Save if self.desk_accepts_input() => {
                self.save_outline_note();
            }
            Action::Save => self.save(),
            Action::Undo | Action::Redo if self.desk_accepts_input() => {
                self.undo_desk_input(action == Action::Redo);
            }
            Action::Paste if self.desk_accepts_input() => {
                self.paste_desk(&self.clipboard_text());
            }
            Action::Undo | Action::Redo => {
                // The tree's own actions are undone from anywhere but the
                // editor; from the editor, it's the typing.
                if action == Action::Undo {
                    self.undo()
                } else {
                    self.redo()
                }
            }
            Action::ProjectMap => self.write_project_map(),
            Action::Compile => self.compile_markdown(),
            Action::Themes => self.open_theme_picker(),
            Action::Theme(name) => {
                if let Some(th) = theme::presets().into_iter().find(|t| t.name == name) {
                    self.theme = th;
                    if theme::save(&self.theme).is_ok() {
                        self.sync_boot_theme();
                    }
                    self.msg = format!("theme: {name}");
                }
            }
            Action::MusicPlayer => self.on_function_key(7),
            Action::MusicSource => {
                let cur = self.music.source;
                let sel = music::Source::ALL
                    .iter()
                    .position(|s| *s == cur)
                    .unwrap_or(0);
                self.overlay = Overlay::Sources { sel };
            }
            Action::PlayPause => self.on_function_key(5),
            Action::NextTrack => self.on_function_key(6),
            Action::PrevTrack => self.on_function_key(4),
            Action::Timer => self.on_function_key(2),
            Action::TimerReset => self.on_function_key(3),
            Action::Menu => self.open_bar(None, false),
            Action::Quit => self.quit = self.deck.quit_offered,
            Action::Settings => self.open_settings(),
            Action::Side(side) => self.open_side(side),
            Action::SettingsGroup(group) => {
                self.open_settings_page(shell::Route::Category(group));
            }
            Action::Cut => self.cut(),
            Action::Copy => self.copy_selection(),
            Action::Lock => {
                let before = self.msg.clone();
                let previous_save = self.last_attempt;
                self.request_console_lock();
                let save_failed = self.last_attempt != previous_save
                    && matches!(self.save_state, SaveState::Failed(_));
                if !self.deck.lock_requested
                    && !save_failed
                    && self.msg == before
                    && let Some(notice) = self.deck.shell.notices.latest()
                {
                    self.msg = notice.into();
                }
            }
            Action::Sleep => self.choose_in_settings(shell::SettingsRow::Sleep),
            Action::Restart => self.choose_in_settings(shell::SettingsRow::Restart),
            Action::ShutDown => self.choose_in_settings(shell::SettingsRow::ShutDown),
            Action::InstallToDisk => self.choose_in_settings(shell::SettingsRow::Install),
            Action::BackUpNow => self.choose_in_settings(shell::SettingsRow::BackUpNow),
            // The menu's own key handling brings you back to the group you
            // were in; from anywhere else, the top.
            Action::NewBook => self.overlay = Overlay::new_book(),
            Action::OpenBook => {
                // Opening the shelf always reads Documents afresh.
                self.shelf_cache.take();
                self.overlay = Overlay::Books { sel: 0 };
            }
            Action::Progress => {
                self.note_day(true);
                self.overlay = Overlay::Progress;
            }
            Action::ReadAloud => self.start_reading(),
            Action::Details => self.open_details(),
            Action::SpellingLanguage => self.next_spelling_language(),
            Action::Italic => self.emphasis("*"),
            Action::Bold => self.emphasis("**"),
            Action::Format(to) => self.format(to),
            Action::Paste => self.paste_clipboard(),
            Action::SelectAll => self.select_all(),
            Action::Restore => self.restore_selected(),
            Action::Goals => self.open_goals(),
            Action::Voices => self.open_voices(),
            Action::TaughtWords => self.open_taught(),
            Action::WhereKept => self.open_kept(),
            Action::SaveCopy => self.save_copy(),
            Action::ForgetHistory => self.open_forget(),
            Action::OpenBookAt(root) => {
                let _ = self.open_book(&root);
            }
            Action::Open(path) => {
                self.switch_desk_view(outline::DeskView::Write);
                if let Some(i) = self.source_node_at(&path) {
                    self.reveal(i);
                    self.open_scene(i);
                } else {
                    self.msg = "Source is not loaded in this project; current editor kept".into();
                }
            }
            Action::FocusMode => self.toggle_focus_mode(),
            Action::SystemSettings => self.open_system_settings(),
            Action::Workspaces => {
                self.overlay = Overlay::Deck(wros::Page::Workspaces {
                    sel: self.deck.state.selected,
                })
            }
            Action::Tutorial => self.overlay = Overlay::Deck(wros::Page::Tutorial { sel: 0 }),
            Action::ToggleOutline => self.toggle_outline(),
            Action::StorySpark => self.open_spark(),
            Action::WritingChecks => self.open_checks(),
            Action::Lexicon => self.open_lexicon(),
            Action::ProseDashboard => self.open_prose_dashboard(),
            Action::Continuity => self.open_continuity(),
            Action::Milestones => self.open_milestones(),
            Action::ReadChapterAloud => self.start_chapter_reading(),
            Action::ReadManuscriptAloud => self.start_manuscript_reading(),
            Action::ReviewNotes => self.open_review_notes(),
            Action::Productivity => self.open_productivity(productivity::Page::Overview),
            Action::MeasuredGoals => self.open_productivity(productivity::Page::Goals),
            Action::Calendar => self.open_productivity(productivity::Page::Calendar),
            Action::AdvancedSprints => self.open_productivity(productivity::Page::Sprints),
            Action::Achievements => self.open_productivity(productivity::Page::Achievements),
            Action::DailyChallenges => self.open_productivity(productivity::Page::Challenges),
            Action::Journal => self.open_journal(),
            Action::ApplyPreset(slot, preset) => self.apply_starter_preset(slot, preset),
            Action::Scratchpad => self.open_scratchpad(),
            Action::Handoff => self.open_handoff(),
            Action::LinkScratchpad(id, path) => self.link_scratchpad(id, &path),
            Action::Pinboard => self.open_pinboard(),
            Action::PinCurrent => self.pin_current(),
            Action::TogglePins => self.toggle_pins(),
            Action::PinDocument(path) => self.pin_document(&path, None),
            Action::RelinkPin(id, path) => self.pin_document(&path, Some(id)),
            Action::ToggleSecondary => self.toggle_secondary(),
            Action::SecondaryPicker => self.open_secondary_picker(),
            Action::EditSecondary(path) => {
                if let Some(i) = self.project.nodes.iter().position(|n| n.path == path) {
                    self.open_secondary_node(i);
                }
            }
            Action::BesidePicker => self.open_beside_picker(),
            Action::Beside(path) => {
                if let Some(i) = self.project.nodes.iter().position(|n| n.path == path) {
                    self.show_beside(i);
                }
            }
            Action::LineWidth => self.cycle_line_width(),
            Action::Typewriter => self.toggle_typewriter(),
            Action::Formatting => self.toggle_formatting(),
            Action::Headings => self.next_headings(),
            Action::TreeBeside => self.toggle_tree_beside(),
            Action::Source => self.open_source(),
            Action::Page => self.toggle_page(),
            Action::PageBeside => self.toggle_page_beside(),
            Action::PomodoroChime => {
                self.pomodoro_chime = !self.pomodoro_chime;
                Self::save_setting(|s| s.pomodoro_chime = self.pomodoro_chime);
            }
            Action::Help => self.open_help(None),
            Action::About => self.open_about(),
            Action::Welcome => self.open_welcome(),
            Action::Donate => self.overlay = Overlay::Donate,
            Action::License => self.open_help(Some("license")),
            Action::HelpTopic(id) => self.open_help(Some(id)),
            other => self.run_feature(other),
        }
    }

    /// Actions that belong to a feature with its own section below.
    fn run_feature(&mut self, action: Action) {
        match action {
            Action::Corkboard => self.open_cork(),
            Action::NotesList => self.open_marks(),
            Action::Footnotes => self.open_footnotes(),
            Action::FootnoteAtCaret => self.open_footnote_at_caret(),
            Action::InsertFootnote => self.insert_new_footnote(),
            Action::InsertPicture => self.ask_for_picture(),
            Action::ProjectSources => self.open_project_sources(),
            Action::ProjectSourcesTimeline => self.open_sources_timeline(),
            Action::ProjectSourcesConflict => self.open_sources_conflict(),
            Action::AddProjectSource => self.add_project_source(),
            Action::ImportProjectSources => self.import_project_sources(),
            #[cfg(target_os = "linux")]
            Action::AddEpub => self.add_an_epub(),
            #[cfg(target_os = "linux")]
            Action::ReviewDrops => self.open_library_drops(),
            #[cfg(target_os = "linux")]
            Action::QuoteIntoDraft => self.open_quote_into_draft(),
            #[cfg(target_os = "linux")]
            Action::SaveHighlightToBrain => self.open_epub_capture(true),
            #[cfg(target_os = "linux")]
            Action::AddNoteToBrain => self.open_epub_capture(false),
            Action::MlaPaperDetails => self.open_paper_details(None),
            Action::Conflicts => self.open_conflicts(),
            Action::NextTk => self.next_tk(),
            Action::NextDraft => self.next_draft(),
            Action::EchoWords => self.toggle_echoes(),
            Action::StartSprint => self.start_sprint_dialog(),
            Action::EndSprint => {
                self.pomo.reset();
                self.end_sprint("sprint stopped");
            }
            Action::OpenCodex => self.open_codex(),
            Action::Export => self.open_export(),
            Action::ExportCommonplace => self.open_export_commonplace(),
            Action::ExportWrosLibrary => self.open_export_wros_library(),
            Action::ExportBrainMarkdown => self.open_brain_markdown_export(),
            Action::ManuscriptLook => self.open_look(None),
            Action::AuthorDetails => self.open_author(None),
            Action::PaperbackLook => self.open_paperback(None),
            Action::EbookDetails => self.open_ebook(None),
            Action::Sessions => self.open_sessions(),
            Action::MoveHistoryOut => self.move_history_out(),
            Action::SaveSession => {
                if !self.sessions_on && self.timeline.is_none() {
                    self.open_sessions();
                } else if let Some(label) = self.save_session() {
                    self.msg = format!("session saved: {label}");
                }
            }
            Action::Spellcheck => self.toggle_spellcheck(),
            Action::CatalogueSearch => self.toggle_catalogue_search(),
            Action::Icons => self.toggle_icons(),
            Action::SpellingSuggestions => self.spelling(),
            Action::MoveUp => self.move_selected(true),
            Action::MoveDown => self.move_selected(false),
            Action::FindInScene => self.open_find(),
            Action::FindInBook => self.open_find_book(String::new()),
            Action::CheckNames => self.check_names(),
            other => self.msg = format!("{other:?} isn't available yet"),
        }
    }

    // ---- find and replace ------------------------------------------------

    /// Ctrl-F in a scene. A selected phrase becomes the search.
    pub fn open_find(&mut self) {
        let Some(_) = self.open else {
            self.open_find_book(String::new());
            return;
        };
        self.flush();
        self.focus = self.editor_focus();
        let query = self
            .editor
            .selected_text()
            .filter(|s| !s.contains('\n'))
            .unwrap_or_default();
        let from = self
            .editor
            .selection()
            .map(|(a, _)| a)
            .unwrap_or((self.editor.cy, self.editor.cx));
        self.overlay = Overlay::Find {
            query,
            with: None,
            on_with: false,
            from,
        };
    }

    /// Every match in the open scene, in order.
    fn scene_matches(&self, query: &str) -> Vec<(usize, usize, usize)> {
        self.editor
            .lines
            .iter()
            .enumerate()
            .flat_map(|(l, _)| {
                self.editor
                    .find_in_line(l, query, self.find_opts)
                    .into_iter()
                    .map(move |(s, e)| (l, s, e))
            })
            .collect()
    }

    /// Select the next match after the cursor (or the previous one before the
    /// selection), wrapping at the ends. Returns "3 of 9" style position.
    fn find_step(&mut self, query: &str, forward: bool, from: Option<(usize, usize)>) {
        let all = self.scene_matches(query);
        if all.is_empty() {
            self.editor.clear_selection();
            return;
        }
        let here = from.unwrap_or_else(|| {
            if forward {
                (self.editor.cy, self.editor.cx)
            } else {
                self.editor
                    .selection()
                    .map(|(a, _)| a)
                    .unwrap_or((self.editor.cy, self.editor.cx))
            }
        });
        let pick = if forward {
            all.iter()
                .find(|&&(l, s, _)| (l, s) >= here)
                .or(all.first())
        } else {
            all.iter()
                .rev()
                .find(|&&(l, s, _)| (l, s) < here)
                .or(all.last())
        };
        if let Some(&(l, s, e)) = pick {
            self.editor.select((l, s), (l, e));
        }
    }

    /// "3 of 9" for the find bar, or "no matches".
    pub fn find_position(&self, query: &str) -> String {
        if query.is_empty() {
            return String::new();
        }
        let all = self.scene_matches(query);
        if all.is_empty() {
            return "no matches".into();
        }
        let cur = self
            .editor
            .selection()
            .and_then(|(a, b)| all.iter().position(|&(l, s, e)| (l, s) == a && (l, e) == b));
        match cur {
            Some(i) => format!("{} of {}", i + 1, all.len()),
            None => format!("{} matches", all.len()),
        }
    }

    fn replace_current(&mut self, query: &str, with: &str) {
        let put = self.editor.selection().and_then(|((l1, s), (l2, e))| {
            let line = self.editor.lines.get(l1).filter(|_| l1 == l2)?;
            self.editor
                .find_in_line(l1, query, self.find_opts)
                .contains(&(s, e))
                .then(|| search::replaced(line, (s, e), query, with))
        });
        if let Some(put) = put {
            self.editor
                .replace_selection_with_as(&put, grimoire_core::measure::Origin::Replace);
            self.flush();
        }
        self.find_step(query, true, None);
    }

    /// Ctrl-R while finding: replace every match in this scene, or ask before
    /// replacing across the book.
    pub fn replace_all_key(&mut self) {
        match &mut self.overlay {
            Overlay::Find {
                query,
                with: Some(with),
                ..
            } if !query.is_empty() => {
                let (query, with) = (query.clone(), with.clone());
                let n = self.editor.replace_matches(&query, &with, self.find_opts);
                if n > 0 {
                    self.flush();
                }
                let m = self.mod_label();
                self.msg = match n {
                    0 => "no matches".into(),
                    1 => format!("replaced 1 · {m}Z undoes it"),
                    n => format!("replaced {n} · {m}Z undoes them"),
                };
            }
            Overlay::FindBook {
                query,
                with: Some(_),
                hits,
                confirm,
                ..
            } if !query.is_empty() && !hits.is_empty() => {
                *confirm = true;
            }
            Overlay::Find { .. } | Overlay::FindBook { .. } => {
                self.msg = "Tab to type a replacement first".into();
            }
            _ => {}
        }
    }

    /// ^W / Alt-W in the find bar: whole words only, or inside words too.
    /// ^E / Alt-C: exact case, or any case. What's found is what's replaced.
    pub fn toggle_find_opt(&mut self, whole_words: bool) {
        if whole_words {
            self.find_opts.whole_words = !self.find_opts.whole_words;
        } else {
            self.find_opts.match_case = !self.find_opts.match_case;
        }
        match &mut self.overlay {
            Overlay::Find { query, from, .. } => {
                let (q, from) = (query.clone(), *from);
                self.find_step(&q, true, Some(from));
            }
            Overlay::FindBook {
                query,
                hits,
                sel,
                confirm,
                ..
            } => {
                *hits = search::book(&self.project, &self.parents, query, self.find_opts);
                *sel = 0;
                *confirm = false;
            }
            _ => {}
        }
    }

    /// The find bar's matching, as it reads on screen.
    pub fn find_opts_label(&self) -> String {
        format!(
            "{} · {}",
            if self.find_opts.whole_words {
                "whole words"
            } else {
                "inside words too"
            },
            if self.find_opts.match_case {
                "exact case"
            } else {
                "any case"
            },
        )
    }

    pub fn open_find_book(&mut self, query: String) {
        self.flush();
        // Coming back from a match: the same search, on the same row, so
        // the next one is one key away.
        let (query, with, sel) = match self.book_find.take() {
            Some((q, with, sel)) if query.is_empty() || query == q => (q, with, sel),
            _ => (query, None, 0),
        };
        let hits = search::book(&self.project, &self.parents, &query, self.find_opts);
        self.overlay = Overlay::FindBook {
            query,
            with,
            on_with: false,
            sel: sel.min(hits.len().saturating_sub(1)),
            hits,
            confirm: false,
        };
    }

    /// Change the one highlighted match of a search across the book, and
    /// leave the rest. One step to undo, like replacing them all.
    pub(crate) fn replace_hit(&mut self, hit: &search::Hit, query: &str, with: &str) {
        self.flush();
        if self.timeline.is_some() && self.project.dirty_count() != 0 {
            self.commit_saves_inner(false);
        }
        let Some(i) = self.project.nodes.iter().position(|n| n.path == hit.path) else {
            self.msg = "that match has changed since the search · search again".into();
            return;
        };
        if self.project.nodes[i].read_only {
            self.msg = "that one can't be changed right now".into();
            return;
        }
        let opts = self.find_opts;
        // Change it only if it is still exactly where the list says it is.
        match self.replace_book_sources(
            format!("replace one “{query}” with “{with}”"),
            false,
            Some(&hit.path),
            |editor| {
                let at = (hit.start, hit.end);
                let put = editor
                    .lines
                    .get(hit.line)
                    .filter(|l| {
                        l.as_str() == &*hit.text
                            && editor.find_in_line(hit.line, query, opts).contains(&at)
                    })
                    .map(|l| search::replaced(l, at, query, with));
                let Some(put) = put else {
                    return 0;
                };
                editor.select((hit.line, hit.start), (hit.line, hit.end));
                editor.replace_selection_with_as(&put, grimoire_core::measure::Origin::Replace);
                1
            },
        ) {
            Ok((total, _)) if total > 0 => {
                let m = self.mod_label();
                self.say_replaced(1, format!("replaced that one · {m}Z takes it back"));
            }
            Ok(_) => {
                self.msg = "that match has changed since the search · search again".into();
            }
            Err(e) => {
                self.msg = format!("replace cancelled: {e}");
            }
        }
    }

    /// Open the scene a hit is in, with the match selected.
    fn go_to_hit(&mut self, path: &Path, line: usize, start: usize, end: usize) {
        self.overlay = Overlay::None;
        let Some(i) = self.project.nodes.iter().position(|n| n.path == path) else {
            return;
        };
        self.switch_desk_view(outline::DeskView::Write);
        self.reveal(i);
        self.msg.clear();
        if self.open != Some(i) {
            self.open_scene(i);
        }
        let opened_target = self
            .open
            .and_then(|o| self.project.nodes.get(o))
            .is_some_and(|n| n.path == path);
        if !opened_target {
            if self.msg.is_empty() {
                self.msg = "that scene isn't there any more".into();
            }
            return;
        }
        self.focus = self.editor_focus();
        self.editor.select((line, start), (line, end));
    }

    /// Open the scene a project-search hit is in, verifying the opened scene and live hit first.
    fn go_to_search_hit(&mut self, hit: &search::Hit) {
        // The search waits, to come back to with `/`.
        let (query, note) = if let Overlay::FindBook {
            query,
            with,
            hits,
            sel,
            ..
        } = &self.overlay
        {
            self.book_find = Some((query.clone(), with.clone(), *sel));
            let m = self.mod_label();
            (
                Some(query.clone()),
                format!(
                    "match {} of {} · {m}F twice (or / in the outline) goes back to the list",
                    sel + 1,
                    hits.len()
                ),
            )
        } else {
            (None, String::new())
        };
        self.overlay = Overlay::None;
        let Some(i) = self.project.nodes.iter().position(|n| n.path == hit.path) else {
            self.msg = "that match has changed since the search · search again".into();
            return;
        };
        self.switch_desk_view(outline::DeskView::Write);
        self.reveal(i);
        self.msg.clear();
        if self.open != Some(i) {
            self.open_scene(i);
        }
        let opened_target = self
            .open
            .and_then(|o| self.project.nodes.get(o))
            .is_some_and(|n| n.path == hit.path);
        if !opened_target {
            if self.msg.is_empty() {
                self.msg = "that scene isn't there any more".into();
            }
            return;
        }
        let live_line = self.editor.lines.get(hit.line);
        let still_valid = live_line.is_some_and(|line| {
            line.as_str() == &*hit.text
                && query.as_deref().is_none_or(|q| {
                    q.is_empty()
                        || self
                            .editor
                            .find_in_line(hit.line, q, self.find_opts)
                            .contains(&(hit.start, hit.end))
                })
        });
        if !still_valid {
            self.msg = "that match has changed since the search · search again".into();
            return;
        }
        self.focus = self.editor_focus();
        self.editor
            .select((hit.line, hit.start), (hit.line, hit.end));
        self.msg = note;
    }

    fn replace_in_book_reviewed(
        &mut self,
        query: &str,
        with: &str,
        reviewed: &[search::Hit],
        reviewed_opts: search::Opts,
    ) {
        self.flush();
        if self.timeline.is_some() && self.project.dirty_count() != 0 {
            self.commit_saves_inner(false);
        }
        let live = search::book(&self.project, &self.parents, query, self.find_opts);
        let mut checked_lines = std::collections::HashSet::new();
        let same = self.find_opts == reviewed_opts
            && live.len() == reviewed.len()
            && live.iter().zip(reviewed.iter()).all(|(a, b)| {
                a.path == b.path
                    && a.line == b.line
                    && a.start == b.start
                    && a.end == b.end
                    && (!checked_lines.insert((&a.path, a.line)) || a.text == b.text)
            });
        if !same {
            if let Overlay::FindBook {
                hits, sel, confirm, ..
            } = &mut self.overlay
            {
                *hits = live;
                *sel = (*sel).min(hits.len().saturating_sub(1));
                *confirm = false;
            }
            let m = self.mod_label();
            self.msg = format!(
                "matches changed since the search · review the updated list and press {m}R again"
            );
            return;
        }
        self.overlay = Overlay::None;
        self.switch_desk_view(outline::DeskView::Write);
        let opts = self.find_opts;
        match self.replace_book_sources_inner(
            format!("replace “{query}” with “{with}”"),
            false,
            None,
            false,
            |editor| editor.replace_matches(query, with, opts),
        ) {
            Ok((total, scenes)) => {
                let m = self.mod_label();
                self.say_replaced(
                    scenes,
                    format!(
                        "replaced {total} in {scenes} scene{} — {m}Z takes back all of it",
                        if scenes == 1 { "" } else { "s" }
                    ),
                );
            }
            Err(e) => {
                self.msg = format!("replace cancelled: {e}");
            }
        }
    }

    /// Say what a replace did, once its scenes were saved: `done` when they
    /// all were, else which one wasn't, and why.
    fn say_replaced(&mut self, scenes: usize, done: String) {
        let Some(TreeStep::Replaced { scenes, .. }) = self.tree_undo.last().filter(|_| scenes > 0)
        else {
            self.msg = done;
            return;
        };
        let unsaved: Vec<&str> = scenes
            .iter()
            .filter_map(|(path, _, after)| {
                let n = self.project.nodes.iter().find(|n| &n.path == path)?;
                (n.dirty || &n.body != after).then_some(n.title.as_str())
            })
            .collect();
        self.msg = match unsaved.first() {
            None => done,
            Some(first) => format!(
                "{} saved, {} not saved or in a conflict copy ({first}) · {}",
                scenes.len() - unsaved.len(),
                unsaved.len(),
                self.msg
            ),
        };
    }

    fn replace_book_sources(
        &mut self,
        what: String,
        manuscript_only: bool,
        only: Option<&Path>,
        replace: impl Fn(&mut Editor) -> usize,
    ) -> Result<(usize, usize)> {
        self.replace_book_sources_inner(what, manuscript_only, only, true, replace)
    }

    fn replace_book_sources_inner(
        &mut self,
        what: String,
        manuscript_only: bool,
        only: Option<&Path>,
        save_before: bool,
        replace: impl Fn(&mut Editor) -> usize,
    ) -> Result<(usize, usize)> {
        self.flush();
        if save_before && self.timeline.is_some() && self.project.dirty_count() != 0 {
            self.commit_saves_inner(false);
        }
        let root = self.project.root.clone();
        let mut planned = Vec::new();
        for i in 0..self.project.nodes.len() {
            if self.project.nodes[i].kind != Kind::Scene
                || self.project.in_trash(i)
                || self.project.nodes[i].read_only
                || (manuscript_only && !self.project.nodes[i].in_manuscript)
                || only.is_some_and(|path| self.project.nodes[i].path != path)
            {
                continue;
            }
            let before = self.project.nodes[i].body.clone();
            let mut meter = Editor::from_scene(&before);
            meter.clean = true;
            meter.measure_operations(self.productivity.tracking());
            let n = replace(&mut meter);
            if n == 0 {
                continue;
            }
            let text = meter.text();
            let counts = if self.productivity.tracking() {
                meter.take_mutations().into_iter().fold(
                    grimoire_core::measure::Counts::default(),
                    |mut a, m| {
                        a.plus(m.counts);
                        a
                    },
                )
            } else {
                grimoire_core::measure::Counts {
                    gaps: 1,
                    operations: 1,
                    ..Default::default()
                }
            };
            let path = self.project.nodes[i].path.clone();
            planned.push((i, path, before, text, counts, n));
        }
        if planned.is_empty() {
            return Ok((0, 0));
        }
        // Preflight history snapshots for every affected scene before mutating any.
        for (i, path, _, _, _, _) in &planned {
            history::snapshot(&root, path, &self.project.nodes[*i].file_text(), None).map_err(
                |e| {
                    anyhow::anyhow!(
                        "couldn't save a history copy of {} first ({e})",
                        self.project.nodes[*i].title
                    )
                },
            )?;
        }
        if let Some(timeline) = &self.timeline {
            timeline.record_now(Entry::BeforeReplacing, timeline::CHECKPOINT_WAIT);
        }
        let mut changed = Vec::with_capacity(planned.len());
        let mut metrics = HashMap::with_capacity(planned.len());
        let mut total = 0;
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT_REPLACE: AtomicU64 = AtomicU64::new(0);
        let id = NEXT_REPLACE.fetch_add(1, Ordering::Relaxed);
        for (i, path, before, text, counts, n) in planned {
            self.adopt_project_replace(
                i,
                &text,
                id,
                grimoire_core::measure::Origin::Replace,
                counts,
            );
            self.project.nodes[i].body = text.clone();
            self.mark_changed(i);
            metrics.insert(path.clone(), counts);
            changed.push((path, before, text));
            total += n;
        }
        let scenes = changed.len();
        self.commit_saves();
        if scenes > 0 {
            self.record(TreeStep::Replaced {
                what,
                id,
                scenes: changed,
                metrics,
            });
        }
        Ok((total, scenes))
    }

    /// Put each scene a book-wide replace changed back to `to` (from `from`).
    /// A scene edited since is left alone. Returns how many were left.
    /// Take a settled conflict back (`back`) or settle it again. Backwards the
    /// texts go back first — at the paths they have after the moves — then the
    /// moves are reversed; forwards, the other way round. A file that has
    /// changed since is left as it is rather than written over.
    fn replay_settled(
        &mut self,
        moves: &[(PathBuf, PathBuf)],
        texts: &[(PathBuf, String, String)],
        links: bool,
        back: bool,
    ) -> Result<Option<String>> {
        let root = self.project.root.clone();
        let batch: Vec<(PathBuf, PathBuf)> = if back {
            moves
                .iter()
                .rev()
                .map(|(f, t)| (t.clone(), f.clone()))
                .collect()
        } else {
            moves.to_vec()
        };

        // Preflight all moves and expected texts before mutating anything.
        for (from, to) in &batch {
            if fs::symlink_metadata(from).is_err() {
                anyhow::bail!(
                    "{} isn't there any more",
                    from.file_name().unwrap_or_default().to_string_lossy()
                );
            }
            if fs::symlink_metadata(to).is_ok() && !batch.iter().any(|(f, _)| f == to) {
                anyhow::bail!(
                    "{} is already taken",
                    to.file_name().unwrap_or_default().to_string_lossy()
                );
            }
        }
        for (path, before, after) in texts {
            let expect = if back { after } else { before };
            let check_path = if !back {
                batch
                    .iter()
                    .find(|(_, to)| to == path)
                    .map_or(path, |(from, _)| from)
            } else {
                path
            };
            // Moving again rewrites links, so a moved file only reads as
            // `before` once it has moved. The check after the moves covers it,
            // and puts the moves back if it differs.
            if links && check_path != path {
                continue;
            }
            let now = fs::read_to_string(check_path).map_err(|e| {
                anyhow::anyhow!(
                    "couldn't read {}: {e}",
                    check_path.file_name().unwrap_or_default().to_string_lossy()
                )
            })?;
            if &now != expect {
                anyhow::bail!(
                    "{} has changed since",
                    path.file_name().unwrap_or_default().to_string_lossy()
                );
            }
        }

        let rollback_texts = |written: &[(&PathBuf, &str, &str)]| -> Vec<String> {
            let mut unrestored = Vec::new();
            for (p, old, wrote) in written.iter().rev() {
                let name = p
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                let seen = Some(grimoire_core::sync::Fingerprint::of(wrote));
                if !matches!(
                    grimoire_core::sync::save_guarded(p, old, seen),
                    Ok(grimoire_core::sync::SaveOutcome::Written)
                ) {
                    unrestored.push(name);
                }
            }
            unrestored
        };

        // A failed step's error, with the files it could not put back.
        type PutFailure = (anyhow::Error, Vec<String>);
        let put_texts =
            |want_before: bool| -> std::result::Result<Vec<(&PathBuf, &str, &str)>, PutFailure> {
                let mut written: Vec<(&PathBuf, &str, &str)> = Vec::new();
                for (path, before, after) in texts {
                    let (expect, write) = if want_before {
                        (after.as_str(), before.as_str())
                    } else {
                        (before.as_str(), after.as_str())
                    };
                    let now = match fs::read_to_string(path) {
                        Ok(text) => text,
                        Err(e) => {
                            let unrestored = rollback_texts(&written);
                            let err = anyhow::anyhow!(
                                "couldn't read {}: {e}",
                                path.file_name().unwrap_or_default().to_string_lossy()
                            );
                            return Err((err, unrestored));
                        }
                    };
                    if now != expect {
                        let unrestored = rollback_texts(&written);
                        let err = anyhow::anyhow!(
                            "{} has changed since",
                            path.file_name().unwrap_or_default().to_string_lossy()
                        );
                        return Err((err, unrestored));
                    }
                    let _ = history::snapshot(&root, path, expect, None);
                    // Something else can write it between that look and this.
                    let seen = Some(grimoire_core::sync::Fingerprint::of(expect));
                    let put = match grimoire_core::sync::save_guarded(path, write, seen) {
                        Ok(grimoire_core::sync::SaveOutcome::Written) => Ok(()),
                        Ok(grimoire_core::sync::SaveOutcome::Conflict { .. }) => {
                            Err(anyhow::anyhow!(
                                "{} has changed since",
                                path.file_name().unwrap_or_default().to_string_lossy()
                            ))
                        }
                        Err(e) => Err(e),
                    };
                    if let Err(e) = put {
                        let unrestored = rollback_texts(&written);
                        return Err((e, unrestored));
                    }
                    written.push((path, expect, write));
                }
                Ok(written)
            };

        let mut warning = None;
        if back {
            let written = match put_texts(true) {
                Ok(written) => written,
                Err((e, unrestored)) => {
                    if !unrestored.is_empty() {
                        let _ = self.reload_tree();
                        anyhow::bail!(
                            "{e}; rollback incomplete, couldn't restore: {}",
                            unrestored.join(", ")
                        );
                    }
                    return Err(e);
                }
            };
            if !batch.is_empty() {
                match project::apply_moves(&root, &batch, links) {
                    Ok(note) => warning = note,
                    Err(e) => {
                        let unrestored = rollback_texts(&written);
                        if !unrestored.is_empty() {
                            let _ = self.reload_tree();
                            anyhow::bail!(
                                "{e}; rollback incomplete, couldn't restore: {}",
                                unrestored.join(", ")
                            );
                        }
                        return Err(e);
                    }
                }
                self.close_if_trashed(&batch);
                self.follow_many(&batch);
            }
        } else {
            if !batch.is_empty() {
                warning = project::apply_moves(&root, &batch, links)?;
            }
            if let Err((e, mut unrestored)) = put_texts(false) {
                if !batch.is_empty() {
                    let rev: Vec<(PathBuf, PathBuf)> = batch
                        .iter()
                        .rev()
                        .map(|(f, t)| (t.clone(), f.clone()))
                        .collect();
                    if project::apply_moves(&root, &rev, links).is_err() {
                        for (_, to) in &batch {
                            unrestored.push(
                                to.file_name()
                                    .unwrap_or_default()
                                    .to_string_lossy()
                                    .into_owned(),
                            );
                        }
                    }
                }
                if !unrestored.is_empty() {
                    let _ = self.reload_tree();
                    anyhow::bail!(
                        "{e}; rollback incomplete, couldn't restore: {}",
                        unrestored.join(", ")
                    );
                }
                return Err(e);
            }
            if !batch.is_empty() {
                self.close_if_trashed(&batch);
                self.follow_many(&batch);
            }
        }
        Ok(warning)
    }

    fn swap_replaced(
        &mut self,
        scenes: &[(PathBuf, String, String)],
        id: u64,
        back: bool,
        metrics: &HashMap<PathBuf, grimoire_core::measure::Counts>,
    ) {
        for (path, before, after) in scenes {
            let (from, to) = if back {
                (after, before)
            } else {
                (before, after)
            };
            let Some(i) = self.project.nodes.iter().position(|n| &n.path == path) else {
                continue;
            };
            if !same_words(&self.project.nodes[i].body, from) {
                continue;
            }
            let counts = metrics
                .get(path)
                .copied()
                .unwrap_or(grimoire_core::measure::Counts {
                    gaps: 1,
                    operations: 1,
                    ..Default::default()
                });
            let counts = if back { counts.inverse() } else { counts };
            if !self.adopt_project_replace(
                i,
                to,
                id,
                if back {
                    grimoire_core::measure::Origin::Undo
                } else {
                    grimoire_core::measure::Origin::Redo
                },
                counts,
            ) {
                continue;
            }
            self.project.nodes[i].body = to.clone();
            self.mark_changed(i);
        }
    }

    pub fn check_names(&mut self) {
        self.flush();
        let names = search::names(&self.project, &self.parents);
        if names.is_empty() {
            self.msg = "no notes in the notebook to check names against yet".into();
            return;
        }
        let known = |w: &str| self.is_dictionary_word(w);
        let drifts = search::drift(&self.project, &self.parents, &names, &known);
        if drifts.is_empty() {
            self.msg = format!("every name matches the notebook ({} checked)", names.len());
            return;
        }
        self.overlay = Overlay::Names { drifts, sel: 0 };
    }

    /// Whether a word is ordinary English, so it isn't mistaken for a
    /// misspelt name. Without a dictionary loaded, nothing is. Lowercased, so
    /// "Reach" counts as the word "reach"; a name the writer has added to the
    /// book's own list counts too, since it's meant.
    fn is_dictionary_word(&self, word: &str) -> bool {
        self.speller
            .as_ref()
            .is_some_and(|s| s.is_correct(&word.to_lowercase()))
    }

    // ---- spelling --------------------------------------------------------

    /// Build the base dictionary off the UI thread. Add local words on arrival.
    pub(crate) fn load_speller(&mut self) {
        let lang = self.spell_lang;
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(spell::Speller::for_language(lang));
        });
        self.speller_rx = Some(rx);
    }

    /// Everything the dictionary should accept beyond English: the
    /// notebook's names, this book's list and the writer's own.
    fn speller_words(&self) -> Vec<String> {
        let mut words = spell::names_from_titles(&self.note_titles());
        words.extend(self.ignored_words.iter().cloned());
        words.extend(spell::book_words(&self.project.root));
        if let Some(p) = &self.user_dict {
            words.extend(spell::words_in(p));
        }
        words
    }

    /// The dictionary, built right now on this thread — for tests, which
    /// start no background work.
    #[cfg(test)]
    pub(crate) fn load_speller_now(&mut self) {
        let mut s = spell::Speller::for_language(self.spell_lang);
        s.add_words(self.speller_words());
        self.speller = Some(s);
    }

    fn note_titles(&self) -> Vec<String> {
        self.project
            .nodes
            .iter()
            .enumerate()
            .filter(|(i, n)| {
                n.kind == Kind::Scene && n.area.is_notebook() && !self.project.in_trash(*i)
            })
            .map(|(_, n)| n.title.clone())
            .collect()
    }

    /// Called every tick: pick up the dictionary when it's ready.
    pub fn tick_speller(&mut self) {
        if let Some(rx) = &self.speller_rx
            && let Ok(mut s) = rx.try_recv()
        {
            // Names and taught words can change while the dictionary loads.
            s.add_words(self.speller_words());
            self.speller = Some(s);
            self.speller_rx = None;
            // Now ordinary words can be told apart from names.
            self.rebuild_codex();
        }
    }

    /// New notes may have added names.
    fn refresh_names(&mut self) {
        let words = spell::names_from_titles(&self.note_titles());
        if let Some(s) = &mut self.speller {
            s.add_words(words);
        }
        self.rebuild_codex();
    }

    // ---- picking up where you left off ----------------------------------

    /// Land on the sentence recorded in resume.md, if its scene still exists.
    fn resume_where_left(&mut self) {
        let root = self.project.root.clone();
        let Some(r) = resume::read(&root) else { return };
        let scene = root.join(&r.scene);
        let Some(i) = self
            .project
            .nodes
            .iter()
            // Spelled `é` here and `e` + accent by a Mac: still that scene.
            .position(|n| {
                n.kind == Kind::Scene && grimoire_core::names::same_path(&n.path, &scene)
            })
        else {
            return;
        };
        let scene = self.project.nodes[i].path.clone();
        self.reveal(i);
        self.editor = self.page_editor(&self.project.nodes[i].body);
        self.open = Some(i);
        self.editor.place(r.line, r.column);
        self.focus = self.editor_focus();
        self.last_resume = Some((scene, r.line));
        let place = self.parents[i]
            .map(|p| search::place_of(&self.project, &self.parents, p))
            .unwrap_or_default();
        let here = resume::machine_name();
        let who = if r.machine == here {
            "here".to_string()
        } else {
            format!("on {}", r.machine)
        };
        let when = r.when.format("%a %-I:%M %P");
        // A scene with nothing in it was only ever open, never written in.
        // The scene and when come first, so a narrow status line keeps them.
        let body = &self.project.nodes[i].body;
        let (did, at) = if body.split_whitespace().next().is_some() {
            ("last written", format!(" · paragraph {}", r.line + 1))
        } else {
            ("left open", String::new())
        };
        self.msg = format!(
            "resuming {} · {did} {who}, {when}{at}{}{place}",
            self.project.nodes[i].title,
            if place.is_empty() { "" } else { " · " },
        );
    }

    /// Record where the cursor is, if it has moved to another paragraph or
    /// scene since the last time (or always, when leaving).
    pub(crate) fn save_resume(&mut self, force: bool) {
        self.with_editor_view(Pane::Primary, |app| app.save_primary_resume(force));
    }
    fn save_primary_resume(&mut self, force: bool) {
        let Some(i) = self.open else { return };
        let n = &self.project.nodes[i];
        if !n.in_manuscript && !n.front_matter {
            return;
        }
        let here = (n.path.clone(), self.editor.cy);
        if !force && self.last_resume.as_ref() == Some(&here) {
            return;
        }
        let root = self.project.root.clone();
        let r = resume::Resume {
            scene: resume::relative(&root, &n.path),
            line: self.editor.cy,
            column: self.editor.cx,
            machine: resume::machine_name(),
            when: chrono::Local::now(),
        };
        let place = self.parents[i]
            .map(|p| search::place_of(&self.project, &self.parents, p))
            .unwrap_or_default();
        if resume::write(&root, &r, &n.title, &place).is_ok() {
            self.last_resume = Some(here);
        }
    }

    // ---- writing sessions ------------------------------------------------

    /// Save this session as a snapshot now. Returns its label.
    fn save_session(&mut self) -> Option<String> {
        if !self.commit_saves() {
            return None;
        }
        self.save_resume(true);
        if crate::installed_session() {
            if self.timeline.is_some() {
                self.end_timeline_session(chrono::Local::now());
                self.msg = "saving the session to the project's timeline".into();
            }
            return None;
        }
        let root = self.project.root.clone();
        // Moving the cursor isn't a session; it rides along with the next one.
        if !sessions::has_writing(&root) {
            self.msg = "nothing new since the last session".into();
            return None;
        }
        let label = sessions::pending_label(&root, chrono::Local::now())
            .ok()
            .flatten();
        match sessions::commit_session(&root, chrono::Local::now()) {
            Ok(Some(_)) => label,
            Ok(None) => {
                self.msg = "nothing new since the last session".into();
                None
            }
            Err(e) => {
                self.msg = format!("couldn't save the session: {e}");
                None
            }
        }
    }

    /// Back from a diff to the sessions list (the list is re-read; it's cheap).
    pub fn open_sessions(&mut self) {
        if !sessions::git_available() {
            self.msg =
                "writing sessions need Git · install it from git-scm.com, then try again".into();
            return;
        }
        if !self.sessions_on && self.timeline.is_none() {
            if crate::installed_session() {
                self.msg = "the project's timeline is unavailable".into();
                return;
            }
            self.overlay = Overlay::SessionsOff;
            return;
        }
        self.commit_saves();
        let root = self.project.root.clone();
        match sessions::sessions(&root, 200) {
            Ok(list) => {
                let (pending, backup) = if self.timeline.is_some() {
                    let backup = if self.sync_enabled() {
                        "project timeline · Google Drive sync enabled"
                    } else {
                        "local project timeline"
                    };
                    (None, backup)
                } else {
                    let pending = sessions::pending_label(&root, chrono::Local::now())
                        .ok()
                        .flatten()
                        .filter(|l| l.contains(" · "));
                    (
                        pending,
                        "local writing history · no automatic remote transmission",
                    )
                };
                self.overlay = Overlay::Sessions {
                    list,
                    sel: 0,
                    pending,
                    backup: backup.into(),
                    changes: None,
                };
            }
            Err(e) => self.msg = format!("couldn't read the sessions: {e}"),
        }
    }

    // ---- the codex -------------------------------------------------------

    pub fn rebuild_codex(&mut self) {
        let speller = self.speller.as_ref();
        let ordinary = |w: &str| speller.is_some_and(|s| s.is_correct(w));
        self.codex_index = codex::index(&self.project, &self.parents, &ordinary);
        // Keep an open note current.
        if let Some(pane) = &mut self.codex {
            match self.codex_index.iter().find(|e| e.note == pane.entry.note) {
                Some(e) => {
                    pane.entry = e.clone();
                    pane.appears = codex::appearances(&self.project, &self.parents, e);
                }
                None => self.codex = None,
            }
        }
    }

    /// Ctrl-O: open the note for the name (or [[link]]) under the cursor
    /// beside the scene. From the tree, a selected note opens directly.
    pub fn open_codex(&mut self) {
        self.flush();
        let entry = if self.focus == Focus::Tree {
            self.visible.get(self.sel).and_then(|&i| {
                self.codex_index
                    .iter()
                    .position(|e| e.note == self.project.nodes[i].path)
            })
        } else if self.open.is_some() {
            let (cy, cx) = (self.editor.cy, self.editor.cx);
            let line = &self.editor.lines[cy];
            codex::link_at(line, cx, &self.codex_index).or_else(|| {
                codex::spans(line, &self.codex_index)
                    .into_iter()
                    .find(|&(s, e, _)| cx >= s && cx <= e)
                    .map(|(_, _, i)| i)
            })
        } else {
            None
        };
        // Ctrl-O again, on the same name or on none, puts the note away.
        let showing = self.codex.as_ref().map(|c| c.entry.note.clone());
        if showing.is_some()
            && self.side_room
            && entry.is_none_or(|i| Some(&self.codex_index[i].note) == showing.as_ref())
        {
            self.close_codex();
            return;
        }
        let Some(i) = entry else {
            self.msg = if self.codex_index.is_empty() {
                "no notes yet · add one under Characters or Places".into()
            } else {
                "put the cursor on a name from your notebook".into()
            };
            return;
        };
        let e = self.codex_index[i].clone();
        let appears = codex::appearances(&self.project, &self.parents, &e);
        self.msg = format!(
            "{} · appears in {} scene{}",
            e.title,
            appears.len(),
            if appears.len() == 1 { "" } else { "s" }
        );
        if self.views.secondary_visible && !self.second_apart() {
            self.hide_secondary();
        }
        self.close_beside();
        self.codex = Some(CodexPane {
            entry: e,
            appears,
            sel: 0,
            scroll: 0,
        });
    }

    pub fn on_codex_key(&mut self, key: Key) {
        let Some(pane) = &mut self.codex else {
            self.focus = self.editor_focus();
            return;
        };
        match key {
            Key::Down | Key::Char('j') => {
                pane.sel = (pane.sel + 1).min(pane.appears.len().saturating_sub(1))
            }
            Key::Up | Key::Char('k') => pane.sel = pane.sel.saturating_sub(1),
            Key::PageDown | Key::Char(' ') => pane.scroll += 5,
            Key::PageUp => pane.scroll = pane.scroll.saturating_sub(5),
            Key::Enter => {
                if let Some(a) = pane.appears.get(pane.sel).cloned()
                    && let Some(i) = self.project.nodes.iter().position(|n| n.path == a.scene)
                {
                    self.reveal(i);
                    self.open_scene(i);
                    self.focus = Focus::Codex;
                }
            }
            Key::Char('o') => {
                // Open the note itself for editing.
                let note = pane.entry.note.clone();
                if let Some(i) = self.project.nodes.iter().position(|n| n.path == note) {
                    self.reveal(i);
                    self.open_scene(i);
                }
            }
            Key::Esc | Key::Char('q') => self.close_codex(),
            _ => {}
        }
    }

    /// Change one setting and save, keeping every other one as it is on disk.
    fn save_setting(change: impl FnOnce(&mut Settings)) {
        let mut s = Settings::load();
        change(&mut s);
        let _ = s.save();
    }

    pub fn toggle_icons(&mut self) {
        self.icons_on = !self.icons_on;
        let on = self.icons_on;
        Self::save_setting(|s| s.icons = on);
        self.msg = if self.icons_on {
            "tree icons on".into()
        } else {
            "tree icons off".into()
        };
    }

    pub fn toggle_spellcheck(&mut self) {
        self.spell_on = !self.spell_on;
        let on = self.spell_on;
        Self::save_setting(|s| s.spellcheck = on);
        self.msg = if self.spell_on {
            "spellcheck on".into()
        } else {
            "spellcheck off".into()
        };
    }

    fn toggle_catalogue_search(&mut self) {
        self.catalogue_on = !self.catalogue_on;
        let on = self.catalogue_on;
        if !on {
            self.cancel_read_catalogue();
        }
        Self::save_setting(|s| s.catalogue_search = on);
        self.msg = if on {
            "online search on".into()
        } else {
            "online search off".into()
        };
    }

    pub fn new_catalogue_search(&self) -> catalogue::Search {
        catalogue::Search::new(Arc::clone(&self.catalogue_fetch), self.catalogue_on)
    }

    /// Misspelt words in one paragraph of the open scene, leaving out the word
    /// the cursor is in the middle of typing.
    pub fn misspellings(&self, line: usize) -> Vec<(usize, usize)> {
        let (Some(s), true) = (&self.speller, self.spell_on) else {
            return Vec::new();
        };
        let Some(text) = self.editor.lines.get(line) else {
            return Vec::new();
        };
        let typing = self.view_is_focused() && self.editor.cy == line;
        s.misspellings(text)
            .into_iter()
            .filter(|&(a, b)| !(typing && self.editor.cx >= a && self.editor.cx <= b))
            .collect()
    }

    /// F8: suggestions for the misspelt word at the cursor, or, if the cursor
    /// isn't on one, jump to the next misspelling and offer those.
    pub fn spelling(&mut self) {
        self.spelling_from(false);
    }

    /// The spelling box's "next": the next misspelt word after the one it
    /// leaves, never that word again (#123: a caret at a word's end counts
    /// as on it).
    pub fn spelling_next(&mut self) {
        self.spelling_from(true);
    }

    fn spelling_from(&mut self, next_only: bool) {
        if self.open.is_none() {
            self.msg = "open a scene to check its spelling".into();
            return;
        }
        let Some(speller) = &self.speller else {
            self.msg = "the dictionary is still loading".into();
            return;
        };
        self.focus = self.editor_focus();
        let (cy, cx) = (self.editor.cy, self.editor.cx);
        // Notes and TKs are the writer's own shorthand, not prose to correct.
        let marks = grimoire_core::notes::line_spans(&self.editor.lines);
        let bad = |l: usize| {
            App::misspellings_outside_marks(speller.misspellings(&self.editor.lines[l]), &marks[l])
        };
        let here = bad(cy)
            .into_iter()
            .find(|&(a, b)| !next_only && cx >= a && cx <= b)
            .map(|(a, b)| (cy, a, b));
        let target = here.or_else(|| {
            let len = self.editor.lines.len();
            // From the cursor to the end of the scene, round to the top, and back to the
            // starting line, whose words before the cursor come last (#126: a paragraph is one
            // line, so they used to be missed).
            (0..=len)
                .flat_map(|k| {
                    let l = (cy + k) % len;
                    bad(l).into_iter().map(move |(a, b)| (k, l, a, b))
                })
                .find(|&(k, _, a, _)| match k {
                    0 => a >= cx,
                    k if k == len => a < cx,
                    _ => true,
                })
                .map(|(_, l, a, b)| (l, a, b))
        });
        let Some((line, start, end)) = target else {
            self.msg = "no misspellings in this scene".into();
            return;
        };
        let word: String = self.editor.lines[line]
            .chars()
            .skip(start)
            .take(end - start)
            .collect();
        let suggestions = suggestions_for(speller, &word);
        self.editor.select((line, start), (line, end));
        self.overlay = Overlay::Spelling {
            line,
            start,
            end,
            word,
            suggestions,
            sel: 0,
            inline: false,
        };
    }

    /// After a click in the prose: if the caret landed on a misspelt word
    /// (not inside a `%% note %%`), offer its suggestions right under it.
    /// True if it did.
    pub fn offer_spelling_at_caret(&mut self) -> bool {
        let (Some(speller), true, Some(_)) = (&self.speller, self.spell_on, self.open) else {
            return false;
        };
        let (line, cx) = (self.editor.cy, self.editor.cx);
        let Some(text) = self.editor.lines.get(line) else {
            return false;
        };
        let marks = grimoire_core::notes::line_spans(&self.editor.lines);
        let Some((start, end)) =
            App::misspellings_outside_marks(speller.misspellings(text), &marks[line])
                .into_iter()
                .find(|&(a, b)| cx >= a && cx < b)
        else {
            return false;
        };
        let word: String = text.chars().skip(start).take(end - start).collect();
        let suggestions = suggestions_for(speller, &word);
        self.overlay = Overlay::Spelling {
            line,
            start,
            end,
            word,
            suggestions,
            sel: 0,
            inline: true,
        };
        true
    }

    /// Put `with` where the misspelt word was — one undoable edit — unless
    /// the text has moved under the popup since it opened.
    fn apply_spelling(&mut self, line: usize, start: usize, end: usize, word: &str, with: &str) {
        let still: Option<String> = self
            .editor
            .lines
            .get(line)
            .map(|l| l.chars().skip(start).take(end - start).collect());
        if still.as_deref() != Some(word) {
            self.msg = "the text changed under it · try again".into();
            return;
        }
        self.editor.replace_in_line(line, start, end, with);
        self.flush();
    }

    /// Accept a word from now on: until Grimoire closes, in this book
    /// (dictionary.txt), or in every book (the writer's own list).
    fn ignore_word(&mut self, word: &str, scope: Ignore) {
        match scope {
            Ignore::Now => {
                self.ignored_words.insert(word.to_owned());
                if let Some(s) = &mut self.speller {
                    s.add_words([word.to_string()]);
                }
                self.msg = format!("“{word}” ignored until you close WrOS");
            }
            Ignore::Book => self.add_to_book(word),
            Ignore::Everywhere => {
                let Some(path) = self.user_dict.clone() else {
                    self.msg = "there's no word list for every project here".into();
                    return;
                };
                match spell::add_user_word(&path, word) {
                    Ok(()) => {
                        if let Some(s) = &mut self.speller {
                            s.add_words([word.to_string()]);
                        }
                        self.msg = format!("“{word}” is now a word in every project");
                    }
                    Err(e) => self.msg = format!("couldn't add it: {e}"),
                }
            }
        }
    }

    fn add_to_book(&mut self, word: &str) {
        match spell::add_book_word(&self.project.root, word) {
            Ok(()) => {
                if let Some(s) = &mut self.speller {
                    s.add_words([word.to_string()]);
                }
                self.msg = format!("“{word}” added to this project's dictionary (dictionary.txt)");
            }
            Err(e) => self.msg = format!("couldn't add it: {e}"),
        }
    }

    /// Correct a name everywhere; false when the replacement was cancelled.
    pub(crate) fn fix_name(&mut self, variant: &str, name: &str) -> bool {
        match self.replace_book_sources(
            format!("fix “{variant}” to “{name}”"),
            true,
            None,
            |editor| editor.replace_name(variant, name),
        ) {
            Ok((total, scenes)) => {
                let m = self.mod_label();
                self.say_replaced(
                    scenes,
                    format!(
                        "{variant} → {name} in {total} place{} · {m}Z takes it back",
                        if total == 1 { "" } else { "s" }
                    ),
                );
                true
            }
            Err(e) => {
                self.msg = format!("replace cancelled: {e}");
                false
            }
        }
    }

    // ---- scene history -------------------------------------------------

    pub fn open_history(&mut self) {
        let idx = match self.focus {
            Focus::Editor | Focus::Secondary => self.open,
            _ => self.visible.get(self.sel).copied(),
        };
        let Some(idx) = idx.filter(|&i| self.project.nodes[i].kind == Kind::Scene) else {
            self.msg = "pick a scene to see its history".into();
            return;
        };
        // Keep what's there now, so the list always starts from here.
        self.commit_saves();
        let n = &self.project.nodes[idx];
        let (versions, older) = saved_copies(&self.project.root, &n.path, None);
        if self.timeline.is_none() && versions.is_empty() {
            self.msg = format!("no history for {} yet · it's kept as you write", n.title);
            return;
        }
        let timeline = self
            .timeline
            .as_ref()
            .map_or(HistoryTimeline::Off, |worker| {
                HistoryTimeline::Reading(worker.scene_versions(n.path.clone()).into())
            });
        self.overlay = Overlay::History {
            scene: n.path.clone(),
            title: n.title.clone(),
            versions,
            older,
            timeline,
            sel: 0,
            scroll: 0,
        };
    }

    fn tick_history(&mut self) {
        let Overlay::History {
            versions,
            timeline,
            sel,
            scroll,
            ..
        } = &mut self.overlay
        else {
            return;
        };
        let HistoryTimeline::Reading(read) = timeline else {
            return;
        };
        let fetched = match read.try_recv() {
            Ok(fetched) => fetched,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => None,
        };
        let Some(fetched) = fetched else {
            *timeline = HistoryTimeline::Unavailable;
            return;
        };
        let mut items = Vec::new();
        for v in fetched {
            if let Some(label) = v.session {
                items.push(HistoryItem::Session(label));
            }
            items.push(HistoryItem::Version {
                when: v.when,
                label: Some(v.label),
                text: v.text,
                from_timeline: true,
            });
        }
        if *sel != 0 || *scroll != 0 {
            // The writer has already moved in the list of saved copies.
            *sel += items.len();
        } else if matches!(items.first(), Some(HistoryItem::Session(_))) {
            *sel = 1;
        }
        items.append(versions);
        *versions = items;
        *timeline = HistoryTimeline::Ready;
    }

    fn restore_version(&mut self, scene: &Path, text: &str) {
        let root = self.project.root.clone();
        let Some(idx) = self.project.nodes.iter().position(|n| n.path == scene) else {
            return;
        };
        self.flush();
        if self.project.nodes[idx].read_only || self.project.nodes[idx].never_read() {
            self.refuse_read_only(idx);
            return;
        }
        if self.open != Some(idx) {
            self.open_scene(idx);
        }
        if self.open != Some(idx) {
            self.msg =
                "restore cancelled: the intended document could not be opened; no buffer replaced"
                    .into();
            return;
        }
        if self.project.nodes[idx].read_only || self.project.nodes[idx].never_read() {
            self.refuse_read_only(idx);
            return;
        }
        let entry = Entry::BeforeRestoring(self.project.nodes[idx].title.clone());
        self.checkpoint_before_change(entry);
        // Revalidate after any save inside checkpoint_before_change has settled,
        // then snapshot the exact scene about to be replaced.
        let Some(idx) = self.project.nodes.iter().position(|n| n.path == scene) else {
            self.msg = "restore cancelled: the scene is no longer in the project".into();
            return;
        };
        if self.open != Some(idx) {
            self.msg =
                "restore cancelled: the intended document is no longer open; no buffer replaced"
                    .into();
            return;
        }
        if self.project.nodes[idx].read_only || self.project.nodes[idx].never_read() {
            self.refuse_read_only(idx);
            return;
        }
        if let Err(e) = history::snapshot(&root, scene, &self.project.nodes[idx].file_text(), None)
        {
            self.msg = format!("restore cancelled: couldn't save a history copy first ({e})");
            return;
        }
        let old_front = self.project.nodes[idx].front.clone();
        let (front, body) = grimoire_core::project::split_frontmatter(text);
        let front_only = self.editor.text() == body && old_front != front;
        self.apply_frontmatter_and_reindex(idx, front.clone());
        self.editor.set_text_with_meta(
            &body,
            grimoire_core::measure::Origin::Restore,
            (old_front, front),
        );
        self.flush();
        if front_only {
            self.replace_undoable = false;
            self.replace_redoable = false;
        }
        self.mark_changed(idx);
        self.focus = self.editor_focus();
        self.msg = format!("restored · {}Z undoes it", self.mod_label());
    }

    fn checkpoint_before_change(&mut self, entry: Entry) {
        if self.timeline.is_some() {
            // Flush any earlier restore or edit before asking the worker to read the book.
            // Keep the named checkpoint ahead of a routine record of those same files.
            if self.project.dirty_count() != 0 {
                self.commit_saves_inner(false);
            }
            if let Some(timeline) = &self.timeline {
                timeline.record_now(entry, timeline::CHECKPOINT_WAIT);
            }
        }
    }

    // ---- creating scenes, chapters and parts -------------------------------

    /// Open the naming prompt for `n`, `c`, `p` or `N`, or say why not.
    /// Where things go is `create::plan`'s job.
    pub fn start_create(&mut self, want: New) {
        self.start_create_by(self.visible.get(self.sel).copied(), want);
    }

    /// The same, judged from `sel` instead of the outline's highlight.
    fn start_create_by(&mut self, sel: Option<usize>, want: New) {
        // Made in the Trash, a new scene would quietly land in the
        // manuscript instead. Say so, and make nothing.
        if sel.is_some_and(|i| self.project.in_trash(i)) {
            self.msg = "nothing new starts in the Trash · pick a place in the project first".into();
            return;
        }
        match create::plan(&self.project, &self.parents, sel, want) {
            Ok(plan) => {
                let fresh = !plan.name.is_empty();
                self.overlay = Overlay::Create {
                    buf: plan.name.clone(),
                    plan,
                    fresh,
                };
            }
            Err(why) => {
                self.overlay = Overlay::None;
                self.msg = why;
            }
        }
    }

    /// `f` on a Template Sheet: a new note in Characters or Places (or
    /// Notes) that starts as a copy of the form, ready to fill in. It's
    /// named first, like any new note.
    pub fn start_from_sheet(&mut self) {
        let sheet = self.visible.get(self.sel).copied().filter(|&i| {
            let n = &self.project.nodes[i];
            n.kind == Kind::Scene && n.area == Area::Templates && !self.project.in_trash(i)
        });
        let Some(sheet) = sheet else {
            self.msg = "f fills in a copy of a Template Sheet · highlight one there first".into();
            return;
        };
        let title = self.project.nodes[sheet].title.to_lowercase();
        let wanted = if title.contains("character") {
            Area::Characters
        } else if title.contains("setting") || title.contains("place") {
            Area::Places
        } else {
            Area::Notes
        };
        let section = |a: Area| {
            self.project
                .nodes
                .iter()
                .position(|n| n.kind == Kind::Category && n.area == a)
        };
        let Some(home) = section(wanted).or_else(|| section(Area::Notes)) else {
            self.msg = "there's no Characters, Places or Notes section to put it in".into();
            return;
        };
        match create::plan(&self.project, &self.parents, Some(home), New::Scene) {
            Ok(plan) => {
                self.from_sheet = Some(self.project.nodes[sheet].body.clone());
                self.overlay = Overlay::Create {
                    buf: String::new(),
                    plan,
                    fresh: false,
                };
            }
            Err(why) => self.msg = why,
        }
    }

    fn finish_create(&mut self, plan: Plan, name: String) {
        // Save first, so re-reading the tree can't lose an unsaved sentence.
        self.flush();
        let saved = self.project.dirty_count();
        if !self.save_before_project_change() {
            return;
        }
        // Brand new: nothing parked or kept for an older thing at this path
        // (deleted before its history followed it) is this one's.
        let root = self.project.root.clone();
        let retire = |path: &Path| history::set_aside(&root, path);
        let path = match project::create_with(&plan.dir, &name, plan.folder, &retire) {
            Ok(p) => p,
            Err(e) => {
                self.msg = format!("couldn't create it: {}", project::short_reason(&e));
                return;
            }
        };
        let what = if name.trim().is_empty() {
            plan.noun.clone()
        } else {
            name.trim().to_string()
        };
        self.retire_scene_paths(&path);
        self.record(TreeStep::Created {
            what,
            path: path.clone(),
            trashed: None,
        });
        if let Err(e) = self.reload_tree() {
            self.msg = format!("created, but couldn't re-read the tree: {e}");
            return;
        }
        let mut made = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        if let Some(i) = self.project.nodes.iter().position(|n| n.path == path) {
            made = self.project.nodes[i].title.clone();
            let mut p = self.parents[i];
            while let Some(pi) = p {
                self.project.nodes[pi].expanded = true;
                p = self.parents[pi];
            }
            self.refresh_visible();
            if let Some(pos) = self.visible.iter().position(|&v| v == i) {
                self.sel = pos;
            }
            if plan.folder {
                // The next key is n or c, which only the tree hears.
                self.focus = Focus::Tree;
                // Made from the corkboard, a chapter is asked for its
                // first scene straight away: a board shows cards.
                if plan.made == New::Chapter && self.cork_back.is_some() {
                    self.start_create(New::Scene);
                }
            } else {
                self.open_scene(i);
                // Made from a Template Sheet: it starts as the form.
                if let Some(form) = self.from_sheet.take() {
                    self.editor.set_text(&form);
                    self.flush();
                    self.mark_changed(i);
                    // On disk at once: the note is the form from the start.
                    self.commit_saves();
                }
            }
        }
        // Say what comes next, so an empty chapter isn't a dead end.
        let next = match plan.made {
            New::Chapter => " · n adds a scene to it",
            New::Part => " · c adds a chapter to it",
            _ => "",
        };
        let also = if saved > 0 {
            format!(" · saved {saved} first")
        } else {
            String::new()
        };
        self.msg = format!("made {made}{next}{also}");
    }

    // ---- renaming and deleting ---------------------------------------------

    /// What the selected row is, in the book's own words.
    fn noun_of(&self, idx: usize) -> String {
        let n = &self.project.nodes[idx];
        if n.kind == Kind::Category {
            return "section".into();
        }
        if self.project.in_trash(idx) {
            return if n.kind == Kind::Container {
                "folder".into()
            } else {
                "file".into()
            };
        }
        if !n.in_manuscript {
            if n.kind == Kind::Container {
                return "folder".into();
            }
            return match n.area {
                grimoire_core::project::Area::FrontMatter
                | grimoire_core::project::Area::BackMatter
                | grimoire_core::project::Area::Format => "document",
                grimoire_core::project::Area::Templates => "sheet",
                _ => "note",
            }
            .into();
        }
        match n.kind {
            Kind::Scene => "scene".into(),
            _ => match manuscript::section_of(&self.project, idx) {
                manuscript::Section::Part => self.project.meta.part_noun(),
                _ => "chapter".into(),
            },
        }
    }

    /// The row the tree is on, unless it's one of the section headings.
    fn selected_file(&mut self) -> Option<usize> {
        let idx = self.visible.get(self.sel).copied()?;
        if self.project.nodes[idx].kind == Kind::Category {
            self.msg = "that's a section · pick what's inside it".into();
            return None;
        }
        Some(idx)
    }

    pub fn start_rename(&mut self) {
        let Some(idx) = self.selected_file() else {
            return;
        };
        let n = &self.project.nodes[idx];
        self.overlay = Overlay::Rename {
            path: n.path.clone(),
            buf: n.title.clone(),
            fresh: true,
            noun: self.noun_of(idx),
        };
    }

    /// A word anybody uses, so no name of a note's.
    fn is_ordinary(&self, word: &str) -> bool {
        self.speller.as_ref().is_some_and(|s| s.is_correct(word))
    }

    fn finish_rename(&mut self, path: PathBuf, name: String) {
        self.flush();
        if !self.save_before_project_change() {
            return;
        }
        let done = project::rename_with_dictionary(&path, &name, &|w| self.is_ordinary(w));
        let done = match done {
            Ok(done) => done,
            Err(e) => {
                self.msg = format!("couldn't rename it: {}", project::short_reason(&e));
                return;
            }
        };
        let (to, pending) = (done.to.clone(), done.pending.clone());
        let left_behind = done.left_behind.clone();
        let warnings = done.warnings.clone();
        self.record(TreeStep::Renamed {
            done,
            new: name.trim().to_string(),
        });
        self.follow_paths(&path, &to);
        if let Err(e) = self.reload_tree() {
            self.msg = format!("renamed, but couldn't re-read the tree: {e}");
            return;
        }
        if let Some(i) = self.project.nodes.iter().position(|n| n.path == to) {
            if let Some(pos) = self.visible.iter().position(|&v| v == i) {
                self.sel = pos;
            }
            self.msg = format!("renamed to {}", self.project.nodes[i].title);
            for file in pending {
                let at = file.strip_prefix(&self.project.root).unwrap_or(&file);
                self.msg
                    .push_str(&format!(" · check the links in {}", at.display()));
            }
            for copy in left_behind {
                let name = copy.file_name().unwrap_or_default().to_string_lossy();
                self.msg
                    .push_str(&format!(" · its copy {name} couldn't follow"));
            }
        }
        for warning in warnings {
            self.msg.push_str(&format!(" {warning}"));
        }
    }

    pub fn start_delete(&mut self) {
        // On the Trash itself, delete empties it.
        if let Some(idx) = self.visible.get(self.sel).copied()
            && self.project.nodes[idx].kind == Kind::Category
            && self.project.in_trash(idx)
        {
            self.start_empty_trash();
            return;
        }
        if self.selection_in_trash() {
            // An edit saved after the question would make it a different file.
            self.flush();
            if !self.save_before_project_change() {
                return;
            }
        }
        let Some(idx) = self.selected_file() else {
            return;
        };
        let n = &self.project.nodes[idx];
        self.asked_about = HashMap::from([(n.path.clone(), project::identity(&n.path))]);
        self.overlay = Overlay::Confirm {
            path: n.path.clone(),
            name: n.title.clone(),
            noun: self.noun_of(idx),
            words: self.project.subtree_words(idx),
            permanent: self.project.in_trash(idx),
            trash_entries: None,
        };
    }

    /// Ask before emptying the Trash: the one delete that can't be undone.
    pub fn start_empty_trash(&mut self) {
        self.flush();
        if !self.save_before_project_change() {
            return;
        }
        let trash = project::trash_dir(&self.project.root);
        let Some(idx) = self.project.nodes.iter().position(|n| n.path == trash) else {
            self.msg = "the Trash is already empty".into();
            return;
        };
        let entries: Vec<_> = self
            .project
            .nodes
            .iter()
            .filter(|n| n.path.parent() == Some(trash.as_path()))
            .map(|n| n.path.clone())
            .collect();
        if entries.is_empty() {
            self.msg = "the Trash is already empty".into();
            return;
        }
        self.asked_about = entries
            .iter()
            .map(|p| (p.clone(), project::identity(p)))
            .collect();
        self.overlay = Overlay::Confirm {
            path: trash,
            name: match entries.len() {
                1 => "the 1 thing in the Trash".into(),
                n => format!("all {n} things in the Trash"),
            },
            noun: "the trash".into(),
            words: self.project.subtree_words(idx),
            permanent: true,
            trash_entries: Some(entries),
        };
    }

    fn finish_delete(
        &mut self,
        path: PathBuf,
        name: String,
        permanent: bool,
        trash_entries: Option<Vec<PathBuf>>,
    ) {
        let before = self.day_totals();
        self.delete_path(path, name, permanent, trash_entries);
        self.keep_today(before, self.day_totals());
    }

    fn delete_path(
        &mut self,
        path: PathBuf,
        name: String,
        permanent: bool,
        trash_entries: Option<Vec<PathBuf>>,
    ) {
        self.flush();
        if !self.save_before_project_change() {
            return;
        }
        let root = self.project.root.clone();
        let asked = std::mem::take(&mut self.asked_about);
        // A restore from backup can put a scene back under the very name it had in the Trash.
        // Another window can save a scene inside a folder there, too. `identity` covers everything
        // in a folder: which file each is and when it last changed, however deep.
        let same = |p: &Path| {
            asked
                .get(p)
                .is_some_and(|seen| seen.is_some() && *seen == project::identity(p))
        };
        if permanent && trash_entries.is_none() && !same(&path) {
            self.msg = "it changed while you were being asked · nothing was deleted".into();
            return;
        }
        if permanent
            && path.starts_with(project::trash_dir(&root))
            && let Err(e) = project::checked_trash(&root)
        {
            self.msg = format!("Couldn't open the Trash. {e}");
            return;
        }
        self.close_document_views_under(&path);
        let emptying = trash_entries.is_some();
        let done = if let Some(entries) = trash_entries {
            // Keep anything that arrived after the question was asked.
            (|| -> Result<String> {
                anyhow::ensure!(
                    std::fs::symlink_metadata(&path)?.is_dir(),
                    "the Trash folder changed"
                );
                let (all, mut changed) = (entries.len(), 0);
                for entry in entries {
                    if !same(&entry) {
                        changed += usize::from(entry.symlink_metadata().is_ok());
                        continue;
                    }
                    if let Err(err) = project::destroy(&entry)
                        && !err
                            .downcast_ref::<std::io::Error>()
                            .is_some_and(|err| err.kind() == std::io::ErrorKind::NotFound)
                    {
                        return Err(err);
                    }
                    self.retire_scene_paths(&entry);
                }
                Ok(if project::finish_emptying_trash(&path)? {
                    "the Trash is empty".into()
                } else if changed == all {
                    "it changed while you were being asked · nothing was deleted".into()
                } else if changed > 0 {
                    format!(
                        "deleted the rest · {changed} item{} changed while you were being asked, so {} in the Trash",
                        if changed == 1 { "" } else { "s" },
                        if changed == 1 {
                            "it stays"
                        } else {
                            "they stay"
                        },
                    )
                } else {
                    "deleted the items named in the prompt · other items remain in the Trash".into()
                })
            })()
        } else if permanent {
            project::destroy(&path).map(|_| {
                self.retire_scene_paths(&path);
                String::new()
            })
        } else {
            let m = self.mod_label();
            // A scene's conflict copies go with it: versions of it, and a
            // copy left behind would stand alone as a scene of its own.
            let copies: Vec<PathBuf> = if path.is_file() {
                grimoire_core::sync::copies_of(&path)
                    .into_iter()
                    .map(|(p, _)| p)
                    .collect()
            } else {
                Vec::new()
            };
            project::trash_with_note(&root, &path).map(|(to, warning)| {
                // Undo and history follow it into the trash, so nothing made
                // later at the same path inherits them.
                self.follow_paths(&path, &to);
                let mut batch = vec![(path.clone(), to)];
                let mut warnings: Vec<_> = warning.into_iter().collect();
                for copy in copies {
                    if let Ok((went, warning)) = project::trash_with_note(&root, &copy) {
                        warnings.extend(warning);
                        self.follow_paths(&copy, &went);
                        batch.push((copy, went));
                    }
                }
                let with = match batch.len() - 1 {
                    0 => String::new(),
                    1 => " and its conflict copy".into(),
                    n => format!(" and its {n} conflict copies"),
                };
                self.record(TreeStep::Moved {
                    what: format!("delete {name}{with}"),
                    batches: vec![batch],
                    links: false,
                });
                let mut message = format!("{with} · {m}Z puts it back");
                for warning in warnings {
                    message.push_str(&format!(" {warning}"));
                }
                message
            })
        };
        match done {
            Ok(where_to) => {
                if let Err(e) = self.reload_tree() {
                    self.msg = format!("deleted, but couldn't re-read the tree: {e}");
                    return;
                }
                self.msg = if emptying {
                    where_to
                } else {
                    format!("deleted {name}{where_to}")
                };
            }
            Err(e) => self.msg = format!("couldn't delete it: {}", project::short_reason(&e)),
        }
    }

    /// Something on disk moved from `from` to `to` (a scene or a whole folder):
    /// its history, its parked undo and the session bookkeeping go with it.
    fn follow_paths(&mut self, from: &Path, to: &Path) {
        self.follow_many(&[(from.to_path_buf(), to.to_path_buf())]);
    }

    /// Several things moved at once (a swap, a shift along). Every path is
    /// mapped from where it was before any of them moved, so a swap can't map
    /// something twice.
    fn follow_many(&mut self, renames: &[(PathBuf, PathBuf)]) {
        let root = self.project.root.clone();
        // Core tree operations publish durable document-ID mappings. Refresh
        // only after our own successful move; external metadata reload stays explicit.
        let notes = review_notes::Review::load(&root);
        self.review_notes.store = notes.store;
        self.review_notes.notice = notes.notice;
        self.pin_follow_many(renames);
        let moved = |p: &PathBuf| {
            renames.iter().find_map(|(from, to)| {
                p.strip_prefix(from).ok().map(|rest| {
                    if rest.as_os_str().is_empty() {
                        to.to_path_buf()
                    } else {
                        to.join(rest)
                    }
                })
            })
        };
        self.undo_stash = std::mem::take(&mut self.undo_stash)
            .into_iter()
            .map(|(p, h)| (moved(&p).unwrap_or(p), h))
            .collect();
        self.pre_snapshotted = std::mem::take(&mut self.pre_snapshotted)
            .into_iter()
            .map(|p| moved(&p).unwrap_or(p))
            .collect();
        self.unkept = std::mem::take(&mut self.unkept)
            .into_iter()
            .map(|(p, text)| (moved(&p).unwrap_or(p), text))
            .collect();
        // Every node follows, not just the open one: a scene with unsaved
        // words is found again by its new path when the tree is re-read.
        for n in &mut self.project.nodes {
            if let Some(p) = moved(&n.path) {
                n.path = p;
            }
        }
    }

    /// Re-read the tree from disk, keeping what's folded, which scene is open,
    /// and the editor exactly as it is. Words not on disk yet ride across,
    /// still guarded against the version they were written over: the new tree
    /// comes from the files, and anything unsaved would otherwise go with the
    /// old one.
    /// For the README's screenshots: pick up files a shot just wrote.
    #[cfg(test)]
    pub(crate) fn reload_for_shots(&mut self) {
        let _ = self.reload_tree();
    }

    // A new scene at this name gets its own undo and first snapshot. Keep
    // unkept words until history can actually take them.
    fn retire_scene_paths(&mut self, path: &Path) {
        self.undo_stash.retain(|p, _| !p.starts_with(path));
        self.pre_snapshotted.retain(|p| !p.starts_with(path));
    }

    pub(crate) fn reload_tree(&mut self) -> Result<()> {
        // A project emptied down to its Trash still has its own folder.
        let root = self.project.root.clone();
        if !project::is_here(&root) && !root.join(".grimoire").is_dir() {
            anyhow::bail!(project::AWAY);
        }
        self.flush();
        let unsaved: Vec<project::Node> = self
            .project
            .nodes
            .iter()
            .filter(|n| n.dirty && n.kind == Kind::Scene)
            .cloned()
            .collect();
        let collapsed: Vec<(PathBuf, bool)> = self
            .project
            .nodes
            .iter()
            .filter(|n| n.kind != Kind::Scene)
            .map(|n| (n.path.clone(), n.expanded))
            .collect();
        // What each view shows, and the other scenes with the same words on
        // disk (none yet, often): if it's gone, it isn't one of them.
        let open_was = [Pane::Primary, Pane::Secondary].map(|pane| {
            let open = &self.project.nodes[self.view_open(pane)?];
            let alike: Vec<PathBuf> = (self.project.nodes.iter())
                .filter(|n| n.seen == open.seen && n.path != open.path)
                .map(|n| n.path.clone())
                .collect();
            Some((pane, open.clone(), alike))
        });
        let open_path = self.open.map(|i| self.project.nodes[i].path.clone());
        let other_path = self
            .views
            .other
            .as_ref()
            .and_then(|v| v.open)
            .map(|i| self.project.nodes[i].path.clone());
        let stranded = project::restore_stranded(&root);
        if !stranded.is_empty() {
            self.msg = Self::stranded_note(&stranded);
        }
        let mut next = Project::load(&root)?;
        self.project.hand_over(&mut next);
        // Keep unsaved words separately if we can't carry them into the new
        // tree. If recovery fails, leave the project as it is.
        let mut kept_for_recovery = None;
        let mut carry = Vec::new();
        for old in unsaved {
            let notice = match next
                .nodes
                .iter()
                .enumerate()
                .find(|(_, n)| n.path == old.path)
            {
                Some((i, n)) if n.kind == Kind::Scene && !n.read_only => {
                    carry.push((i, old));
                    continue;
                }
                Some(_) => format!(
                    "WrOS can't read {}. Its unsaved words are kept for recovery.",
                    old.title
                ),
                None => format!(
                    "{} isn't in the project any more · its unsaved words are kept, and offered next time",
                    old.title
                ),
            };
            recovery::keep_unlisted(&root, &old.path, &[])?;
            recovery::keep(&root, &old.path, &old.file_text())?;
            recovery::keep_unlisted(&root, &old.path, &[])?;
            kept_for_recovery = Some(notice);
        }
        // A scene can disappear outside WrOS while its undo is parked.
        // A hidden section or a failed read alone does not prove deletion.
        let listed: HashSet<_> = next.nodes.iter().map(|n| &n.path).collect();
        let keep = |p: &PathBuf| listed.contains(p) || !matches!(p.try_exists(), Ok(false));
        self.undo_stash.retain(|p, _| keep(p));
        self.pre_snapshotted.retain(keep);
        self.project = next;
        for n in &mut self.project.nodes {
            if let Some(&(_, open)) = collapsed.iter().find(|(p, _)| *p == n.path) {
                n.expanded = open;
            }
        }
        self.parents = self.project.parents();
        self.open = open_path.and_then(|p| self.project.nodes.iter().position(|n| n.path == p));
        if let Some(other) = &mut self.views.other {
            other.open =
                other_path.and_then(|p| self.project.nodes.iter().position(|n| n.path == p));
        }
        for (i, old) in carry {
            let n = &mut self.project.nodes[i];
            // The title and other fields follow the kept front matter,
            // not what's on disk.
            Self::apply_frontmatter(n, old.front);
            n.body = old.body;
            n.seen = old.seen;
            n.stat = None;
            self.mark_changed(i);
        }
        // Nothing unsaved in the editor, and the file says something else (a
        // link rewritten by a move or its undo, a change from elsewhere): show
        // the file, or the next keystroke would save the old words over it.
        if let Some(i) = self.open
            && !self.project.nodes[i].dirty
            && self.editor.text() != self.project.nodes[i].body
        {
            let body = self.project.nodes[i].body.clone();
            self.editor.reread(&body);
        }
        // Unsaved node bodies may have been carried across the reload.
        if let Some(other) = &mut self.views.other
            && let Some(i) = other.open
            && other.editor.text() != self.project.nodes[i].body
        {
            other.editor.reread(&self.project.nodes[i].body);
        }
        self.refresh_visible();
        self.refresh_names();
        self.refresh_pin_sources();
        self.refresh_journal_source();
        self.refresh_workflow_sources();
        for (pane, was, alike) in open_was.into_iter().flatten() {
            if self.view_open(pane).is_none() {
                self.follow_or_close(pane, &was, &alike);
            }
        }
        if self.view_open(Pane::Secondary).is_none() {
            self.swap_editor_context(Pane::Primary);
        }
        if let Some(kept) = kept_for_recovery {
            // Whatever made the project be read again says its own piece
            // next, over this one. The notices keep it.
            self.deck.shell.notices.push(&kept);
            self.msg = kept;
        }
        // Whatever changed the outline changed the folder.
        if let Some(book) = &mut self.book_file {
            book.saved(Instant::now());
        }
        self.ensure_document_claims()
    }

    /// Said when [`project::restore_stranded`] brought something back.
    pub fn stranded_note(back: &[PathBuf]) -> String {
        let names: Vec<String> = back
            .iter()
            .take(3)
            .map(|p| {
                let stem = p
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_string();
                stem.trim_start_matches(|c: char| c.is_ascii_digit() || c == '-')
                    .replace('-', " ")
            })
            .collect();
        format!(
            "Recovered {} after an interruption: {}{}",
            back.len(),
            names.join(", "),
            if back.len() > 3 { ", …" } else { "" }
        )
    }

    // ---- undoing what the tree did ---------------------------------------

    fn record(&mut self, step: TreeStep) {
        // A replace across the book or a settled conflict changed the scene
        // being written as a whole: until something is typed, Ctrl-Z in the
        // editor takes back that step, not a keystroke.
        self.replace_undoable =
            matches!(step, TreeStep::Replaced { .. } | TreeStep::Settled { .. });
        self.replace_redoable = false;
        self.tree_undo.push(step);
        if self.tree_undo.len() > 100 {
            self.tree_undo.remove(0);
        }
        self.tree_redo.clear();
    }

    /// Whether it's the page that Ctrl-Z would be meant for.
    fn on_the_page(&self) -> bool {
        self.focus.is_editor()
            && self.open.is_some()
            && self.cork_back.is_none()
            && !matches!(self.overlay, Overlay::Cork { .. })
    }

    /// Change what's written about a scene or a note, as one thing to undo.
    /// `change` says whether it did anything. When this is false nothing was
    /// written, and the message says why.
    fn change_details(
        &mut self,
        i: usize,
        what: String,
        change: impl FnOnce(&mut project::Node) -> bool,
    ) -> bool {
        let before = self.project.nodes[i].front.clone();
        if !change(&mut self.project.nodes[i]) {
            self.msg = format!("{} · nothing changed", self.project.nodes[i].title);
            return false;
        }
        let after = self.project.nodes[i].front.clone();
        self.mark_changed(i);
        if !self.project.nodes[i].dirty {
            // A file that's only shown: it was put back, and the message
            // says why.
            return false;
        }
        let path = self.project.nodes[i].path.clone();
        self.record(TreeStep::Details {
            what,
            path,
            before,
            after,
        });
        // Changed while writing, Ctrl-Z on the page takes it back until
        // something is typed.
        self.replace_undoable = self.on_the_page();
        true
    }

    /// Give a scene the frontmatter `to` again, as long as it still has the
    /// one that `to` was changed into.
    fn put_details(
        &mut self,
        path: &Path,
        from: &Option<String>,
        to: &Option<String>,
    ) -> Result<bool> {
        let Some(i) = self.project.nodes.iter().position(|n| n.path == path) else {
            anyhow::bail!("it isn't there any more");
        };
        if &self.project.nodes[i].front != from {
            anyhow::bail!("it was changed somewhere else since");
        }
        self.apply_frontmatter_and_reindex(i, to.clone());
        self.mark_changed(i);
        let saved = self.commit_saves();
        if self.project.nodes[i].dirty && &self.project.nodes[i].front == to {
            self.apply_frontmatter_and_reindex(i, from.clone());
            self.mark_changed(i);
            let _ = self.keep_safe(&[i]);
            return Ok(false);
        }
        anyhow::ensure!(saved, "it couldn't be saved");
        // Somebody else's version came first, and the save has said so.
        let theirs = &self.project.nodes[i].front != to || path.symlink_metadata().is_err();
        anyhow::ensure!(!theirs, "{}", self.msg);
        Ok(true)
    }

    /// Ctrl-Z (`back`) or Ctrl-Y outside the editor: take back the last thing
    /// done in the tree, or do again the last thing taken back.
    fn tree_step(&mut self, back: bool) {
        let before = self.day_totals();
        self.take_step(back);
        self.keep_today(before, self.day_totals());
    }

    fn take_step(&mut self, back: bool) {
        let Some(step) = (if back {
            self.tree_undo.pop()
        } else {
            self.tree_redo.pop()
        }) else {
            self.msg = if back {
                "nothing to undo".into()
            } else {
                "nothing to redo".into()
            };
            return;
        };
        self.flush();
        if !self.save_before_project_change() {
            // Nothing was touched; keep the step for when saving works.
            if back {
                self.tree_undo.push(step)
            } else {
                self.tree_redo.push(step)
            }
            return;
        }
        let root = self.project.root.clone();
        let mut warnings = Vec::new();
        let (result, step, show, what) = match step {
            TreeStep::Moved {
                what,
                batches,
                links,
            } => {
                let order: Vec<Vec<(PathBuf, PathBuf)>> = if back {
                    batches.iter().rev().map(|b| turned(b)).collect()
                } else {
                    batches.clone()
                };
                let mut result = Ok(());
                let mut show = None;
                for (n, batch) in order.iter().enumerate() {
                    match project::apply_moves(&root, batch, links) {
                        Ok(warning) => warnings.extend(warning),
                        Err(e) => {
                            // All of the step or nothing of it.
                            for batch in order[..n].iter().rev() {
                                let back = turned(batch);
                                if let Ok(warning) = project::apply_moves(&root, &back, links) {
                                    warnings.extend(warning);
                                    self.follow_many(&back);
                                }
                            }
                            result = Err(e);
                            break;
                        }
                    }
                    self.close_if_trashed(batch);
                    self.follow_many(batch);
                    show = batch.first().map(|(_, t)| t.clone());
                }
                (
                    result,
                    TreeStep::Moved {
                        what: what.clone(),
                        batches,
                        links,
                    },
                    show,
                    what,
                )
            }
            TreeStep::Renamed { mut done, new } => {
                // To the letter: the steps before this one know the files by
                // the names they had.
                let result = project::rename_back(&done, &|w| self.is_ordinary(w)).map(|now| {
                    self.follow_paths(&now.from, &now.to);
                    warnings.extend(now.warnings.iter().cloned());
                    done = now;
                });
                let show = Some(done.to.clone());
                let what = format!("rename to {new}");
                (result, TreeStep::Renamed { done, new }, show, what)
            }
            TreeStep::Sections {
                what,
                before,
                after,
            } => {
                let order = if back { &before } else { &after };
                let result = project::save_section_order(&root, order);
                (
                    result,
                    TreeStep::Sections {
                        what: what.clone(),
                        before,
                        after,
                    },
                    None,
                    what,
                )
            }
            TreeStep::Created {
                what,
                path,
                trashed,
            } => {
                let (result, trashed, show) = if back {
                    match project::trash_with_note(&root, &path) {
                        Ok((t, warning)) => {
                            warnings.extend(warning);
                            let batch = [(path.clone(), t.clone())];
                            self.close_if_trashed(&batch);
                            self.follow_many(&batch);
                            (Ok(()), Some(t), None)
                        }
                        Err(e) => (Err(e), trashed, None),
                    }
                } else {
                    match &trashed {
                        Some(t) => {
                            let batch = vec![(t.clone(), path.clone())];
                            let result =
                                project::apply_moves(&root, &batch, false).map(|warning| {
                                    warnings.extend(warning);
                                    self.follow_many(&batch);
                                });
                            (result, None, Some(path.clone()))
                        }
                        None => (Ok(()), None, Some(path.clone())),
                    }
                };
                let label = format!("create {what}");
                (
                    result,
                    TreeStep::Created {
                        what,
                        path,
                        trashed,
                    },
                    show,
                    label,
                )
            }
            TreeStep::Replaced {
                what,
                id,
                scenes,
                metrics,
            } => {
                self.swap_replaced(&scenes, id, back, &metrics);
                let result = if self.commit_saves() {
                    Ok(())
                } else {
                    Err(anyhow::anyhow!("a scene couldn't be saved"))
                };
                // Also those that were changed elsewhere, as the save found.
                let there = |(path, before, after): &&(PathBuf, String, String)| {
                    let to = if back { before } else { after };
                    let nodes = &self.project.nodes;
                    nodes
                        .iter()
                        .any(|n| &n.path == path && same_words(&n.body, to))
                };
                let skipped = scenes.len() - scenes.iter().filter(there).count();
                let label = if skipped > 0 {
                    format!(
                        "{what} ({skipped} scene{} changed since, left as {})",
                        if skipped == 1 { "" } else { "s" },
                        if skipped == 1 { "it is" } else { "they are" }
                    )
                } else {
                    what.clone()
                };
                self.replace_undoable = !back;
                self.replace_redoable = back;
                (
                    result,
                    TreeStep::Replaced {
                        what,
                        id,
                        scenes,
                        metrics,
                    },
                    None,
                    label,
                )
            }
            TreeStep::Details {
                what,
                path,
                before,
                after,
            } => {
                let result = if back {
                    self.put_details(&path, &after, &before)
                } else {
                    self.put_details(&path, &before, &after)
                };
                let show = Some(path.clone());
                let step = TreeStep::Details {
                    what: what.clone(),
                    path,
                    before,
                    after,
                };
                if matches!(result, Ok(false)) {
                    if back {
                        self.tree_undo.push(step);
                    } else {
                        self.tree_redo.push(step);
                    }
                    self.msg = format!(
                        "couldn't {} {what}. Try again when the scene can be saved.",
                        if back { "undo" } else { "redo" }
                    );
                    return;
                }
                let page = self.on_the_page();
                self.replace_undoable = page && !back;
                self.replace_redoable = page && back;
                (result.map(|_| ()), step, show, what)
            }
            TreeStep::Settled {
                what,
                moves,
                texts,
                links,
            } => {
                let result = self
                    .replay_settled(&moves, &texts, links, back)
                    .map(|warning| warnings.extend(warning));
                if result.is_ok() {
                    self.replace_undoable = !back;
                    self.replace_redoable = back;
                } else {
                    self.replace_undoable = false;
                    self.replace_redoable = false;
                }
                let show = if back {
                    moves.first().map(|(from, _)| from.clone())
                } else {
                    texts.first().map(|(p, _, _)| p.clone())
                };
                (
                    result,
                    TreeStep::Settled {
                        what: what.clone(),
                        moves,
                        texts,
                        links,
                    },
                    show,
                    what,
                )
            }
        };
        match result {
            Ok(()) => {
                if back {
                    self.tree_redo.push(step)
                } else {
                    self.tree_undo.push(step)
                }
                if let Err(e) = self.reload_tree() {
                    self.msg = format!("couldn't re-read the tree: {e}");
                    return;
                }
                if let Some(i) =
                    show.and_then(|p| self.project.nodes.iter().position(|n| n.path == p))
                {
                    self.reveal(i);
                }
                let m = self.mod_label();
                self.msg = if back {
                    format!("undid: {what} · {m}Y redoes it")
                } else {
                    format!("redid: {what}")
                };
            }
            Err(e) => {
                // It can't be taken back now (something else changed on disk);
                // drop it rather than leave a step that will never work.
                self.msg = format!(
                    "couldn't {} {what}: {e}",
                    if back { "undo" } else { "redo" }
                );
            }
        }
        for warning in warnings {
            self.msg.push_str(&format!(" {warning}"));
        }
    }

    /// If a move sends the open scene (or what holds it) to the trash, close it.
    fn close_if_trashed(&mut self, batch: &[(PathBuf, PathBuf)]) {
        let bin = project::trash_dir(&self.project.root);
        for (from, to) in batch {
            if to.starts_with(&bin) {
                self.close_document_views_under(from);
            }
        }
    }

    // ---- moving scenes and chapters -------------------------------------

    /// Alt-↑ / Alt-↓: move the selected scene or folder one place.
    pub fn move_selected(&mut self, up: bool) {
        self.select_open_scene();
        if let Some(idx) = self.visible.get(self.sel).copied()
            && self.project.roots.contains(&idx)
        {
            self.move_section(idx, up);
            return;
        }
        let Some(idx) = self.selected_file() else {
            return;
        };
        if self.project.in_trash(idx) {
            self.msg = "things in the trash stay where they are".into();
            return;
        }
        let name = self.project.nodes[idx].title.clone();
        let noun = self.noun_of(idx);
        if !self.save_before_project_change() {
            return;
        }
        let root = self.project.root.clone();
        let path = self.project.nodes[idx].path.clone();
        let moved = match project::move_item(&root, &path, up) {
            Ok(m) => m,
            Err(e) => {
                self.msg = format!("couldn't move {name}: {}", project::short_reason(&e));
                return;
            }
        };
        let batches = moved.batches();
        if batches.is_empty() {
            return; // It was there already.
        }
        for batch in &batches {
            self.follow_many(batch);
        }
        self.record(TreeStep::Moved {
            what: format!("move {name}"),
            batches,
            links: true,
        });
        if let Err(e) = self.reload_tree() {
            self.msg = format!("moved, but couldn't re-read the tree: {e}");
            return;
        }
        if let Some(i) = self
            .project
            .nodes
            .iter()
            .position(|n| n.path == moved.target)
        {
            self.reveal(i);
        }
        let links = match moved.links {
            0 => String::new(),
            1 => " · links in 1 file updated".into(),
            n => format!(" · links in {n} files updated"),
        };
        self.msg = format!(
            "moved {noun} {name} {}{links}",
            if up { "up" } else { "down" }
        );
        for warning in moved.warnings {
            self.msg.push_str(&format!(" {warning}"));
        }
    }

    /// Move a whole section one place up or down among the others. The order
    /// is the book's, kept in novel.toml; the trash stays at the bottom.
    #[expect(
        clippy::unwrap_used,
        reason = "the canonical order includes all non-Trash sections"
    )]
    fn move_section(&mut self, idx: usize, up: bool) {
        use grimoire_core::project::Area;
        let area = self.project.nodes[idx].area;
        let name = self.project.nodes[idx].title.clone();
        if area == Area::Trash {
            self.msg = "the trash stays at the bottom".into();
            return;
        }
        let shown: Vec<Area> = self
            .project
            .roots
            .iter()
            .map(|&r| self.project.nodes[r].area)
            .collect();
        let at = shown.iter().position(|&a| a == area).unwrap_or(0);
        let other =
            if up { at.checked_sub(1) } else { Some(at + 1) }.and_then(|i| shown.get(i).copied());
        let Some(other) = other.filter(|&o| o != Area::Trash) else {
            self.msg = format!("{name} is already {}", if up { "first" } else { "last" });
            return;
        };
        let before = Area::ordered(&self.project.meta);
        let mut after = before.clone();
        let (i, j) = (
            after.iter().position(|&a| a == area).unwrap(),
            after.iter().position(|&a| a == other).unwrap(),
        );
        after.swap(i, j);
        if let Err(e) = self.set_section_order(&after, Some(area)) {
            self.msg = format!("couldn't move {name}: {e}");
            return;
        }
        self.record(TreeStep::Sections {
            what: format!("move {name}"),
            before,
            after,
        });
        self.msg = format!("moved section {name} {}", if up { "up" } else { "down" });
    }

    fn set_section_order(
        &mut self,
        order: &[grimoire_core::project::Area],
        show: Option<grimoire_core::project::Area>,
    ) -> Result<()> {
        // Save first, like every other change to the tree.
        anyhow::ensure!(self.save_before_project_change(), "{}", self.msg);
        project::save_section_order(&self.project.root, order)?;
        self.reload_tree()?;
        if let Some(i) = show.and_then(|a| {
            self.project
                .roots
                .iter()
                .copied()
                .find(|&r| self.project.nodes[r].area == a)
        }) {
            self.reveal(i);
        }
        Ok(())
    }

    /// A drag in the tree ended on another row: move there one step at a
    /// time, so crossing chapters works exactly as it does from the keyboard.
    pub fn drop_tree_drag(&mut self) {
        let Some((from, to)) = self.tree_drag.take() else {
            return;
        };
        if from == to || from >= self.visible.len() {
            return;
        }
        let idx = self.visible[from];
        let up = to < from;
        let mut path = self.project.nodes[idx].path.clone();
        // However many single moves a drag takes, it's one thing to undo.
        let before = self.tree_undo.len();
        self.drag_moves(up, to, &mut path);
        if self.tree_undo.len() > before + 1 {
            let steps: Vec<TreeStep> = self.tree_undo.drain(before..).collect();
            let merged = match (steps.first(), steps.last()) {
                (
                    Some(TreeStep::Sections { what, before, .. }),
                    Some(TreeStep::Sections { after, .. }),
                ) => TreeStep::Sections {
                    what: what.clone(),
                    before: before.clone(),
                    after: after.clone(),
                },
                _ => {
                    let batches = steps
                        .into_iter()
                        .flat_map(|s| match s {
                            TreeStep::Moved { batches, .. } => batches,
                            _ => Vec::new(),
                        })
                        .collect();
                    let name = self
                        .project
                        .nodes
                        .iter()
                        .find(|n| n.path == path)
                        .map(|n| n.title.clone())
                        .unwrap_or_default();
                    TreeStep::Moved {
                        what: format!("move {name}"),
                        batches,
                        links: true,
                    }
                }
            };
            self.tree_undo.push(merged);
        }
    }

    fn drag_moves(&mut self, up: bool, to: usize, path: &mut PathBuf) {
        for _ in 0..40 {
            let Some(i) = self.project.nodes.iter().position(|n| n.path == *path) else {
                return;
            };
            let Some(pos) = self.visible.iter().position(|&v| v == i) else {
                return;
            };
            if (up && pos <= to) || (!up && pos >= to) {
                return;
            }
            self.sel = pos;
            self.focus = Focus::Tree;
            self.move_selected(up);
            // Follow the dragged thing under its new name. A section keeps its
            // name, so for one it's enough that its row moved.
            match self
                .visible
                .get(self.sel)
                .map(|&v| self.project.nodes[v].path.clone())
            {
                Some(p) if p != *path => *path = p,
                Some(_) if self.sel != pos => {}
                _ => return,
            }
        }
    }

    // ---- key handling -----------------------------------------------------

    pub fn on_tree_key(&mut self, key: Key) {
        match key {
            Key::Char('t') => self.open_theme_picker(),
            Key::Char('n') => self.start_create(New::Scene),
            Key::Char('c') => self.start_create(New::Chapter),
            Key::Char('p') => self.start_create(New::Part),
            Key::Char('N') => self.start_create(New::Folder),
            Key::Char('r') => self.start_rename(),
            Key::Char('d') => self.start_delete(),
            Key::Char('u') => self.restore_selected(),
            Key::Char('i') => self.open_details(),
            Key::Delete => self.start_delete(),
            Key::Char('H') => self.open_history(),
            Key::Char('b') => self.open_cork(),
            Key::Char('K') => self.move_selected(true),
            Key::Char('J') => self.move_selected(false),
            Key::Char('/') => self.open_find_book(String::new()),
            Key::Char('v') => self.open_beside(),
            Key::Char('f') => self.start_from_sheet(),
            Key::Up => self.sel = self.sel.saturating_sub(1),
            Key::Down => {
                if self.sel + 1 < self.visible.len() {
                    self.sel += 1;
                }
            }
            Key::Left => {
                let idx = self.visible[self.sel];
                let n = &self.project.nodes[idx];
                if n.kind != Kind::Scene && n.expanded {
                    self.project.nodes[idx].expanded = false;
                    self.refresh_visible();
                } else if let Some(p) = self.parents[idx]
                    && let Some(pos) = self.visible.iter().position(|&v| v == p)
                {
                    self.sel = pos;
                }
            }
            // Space is a second Enter here — folding is the most repeated
            // action in the tree and the thumb is already there.
            Key::Enter | Key::Char(' ') => {
                let idx = self.visible[self.sel];
                match self.project.nodes[idx].kind {
                    Kind::Container | Kind::Category => {
                        let open = self.project.nodes[idx].expanded;
                        self.project.nodes[idx].expanded = !open;
                        self.refresh_visible();
                    }
                    Kind::Scene => self.open_scene(idx),
                }
            }
            Key::Right => {
                let idx = self.visible[self.sel];
                match self.project.nodes[idx].kind {
                    Kind::Container | Kind::Category => {
                        self.project.nodes[idx].expanded = true;
                        self.refresh_visible();
                    }
                    Kind::Scene => self.open_scene(idx),
                }
            }
            _ => {}
        }
    }

    pub fn on_editor_key(&mut self, key: Key) {
        // An empty page has nowhere to put a word: say so, don't swallow it.
        if self.open.is_none() {
            if matches!(key, Key::Char(_) | Key::Enter) {
                self.msg = "no scene is open · pick one in the outline and press Enter".into();
            }
            return;
        }
        if key == Key::Char('@') && self.maybe_open_citation_picker() {
            return;
        }
        if self.page_keeps(Some(key)) {
            return;
        }
        // With undo, a selection behaves the way it does everywhere else:
        // typing replaces it and Backspace or Delete removes it. Anything else
        // just lets go of it.
        let replacing = matches!(
            key,
            Key::Char(_) | Key::Enter | Key::Backspace | Key::Delete
        ) && self.editor.delete_selection();
        if !replacing {
            self.editor.clear_selection();
        }
        if self.page_move(key) {
            return;
        }
        let rows = self.editor.layout(self.edit_width);
        match key {
            Key::Char(c) => self.editor.insert(c),
            Key::Enter => self.editor.newline(),
            Key::Backspace | Key::Delete if replacing => {}
            Key::Backspace => self.editor.backspace(),
            Key::Delete => self.editor.delete(),
            Key::Left => self.editor.left(),
            Key::Right => self.editor.right(),
            Key::Up => self.editor.up(&rows),
            Key::Down => self.editor.down(&rows),
            Key::Home => self.editor.home(&rows),
            Key::End => self.editor.end(&rows),
            Key::PageUp => {
                for _ in 0..self.edit_height.max(1) {
                    self.editor.up(&rows);
                }
            }
            Key::PageDown => {
                for _ in 0..self.edit_height.max(1) {
                    self.editor.down(&rows);
                }
            }
            _ => {}
        }
        if matches!(
            key,
            Key::Char(_) | Key::Enter | Key::Backspace | Key::Delete
        ) {
            self.flush();
        }
    }

    fn focusable(&self, f: Focus) -> bool {
        // The desk sets focus_mode only for the duration of the draw.
        if self.expanded_write() {
            return f == Focus::Editor;
        }
        match f {
            // Focus mode hides the tree; Tab mustn't land somewhere unseen.
            Focus::Tree => !self.focus_mode && self.deck.state.current().outline,
            Focus::Editor => self.view_open(Pane::Primary).is_some(),
            Focus::Secondary => {
                !self.focus_mode
                    && !self.second_apart()
                    && self.views.secondary_visible
                    && self.views.secondary_room
                    && self.view_open(Pane::Secondary).is_some()
            }
            Focus::Pins => !self.focus_mode && self.pins.rect.width > 0 && self.pin_count() > 0,
            Focus::Codex => !self.focus_mode && self.codex.is_some() && self.side_room,
            Focus::Beside => !self.focus_mode && self.beside.is_some() && self.side_room,
            Focus::Clearing => self.scene_visible,
        }
    }

    /// Tab through every pane that is actually on screen.
    pub fn cycle_focus(&mut self, forward: bool) {
        if self.desk_view == outline::DeskView::Second {
            self.switch_desk_view(outline::DeskView::Write);
            return;
        }
        const ORDER: [Focus; 7] = [
            Focus::Tree,
            Focus::Editor,
            Focus::Secondary,
            Focus::Pins,
            Focus::Codex,
            Focus::Beside,
            Focus::Clearing,
        ];
        let cur = ORDER.iter().position(|&f| f == self.focus).unwrap_or(0);
        for step in 1..=ORDER.len() {
            let i = if forward {
                (cur + step) % ORDER.len()
            } else {
                (cur + ORDER.len() - step) % ORDER.len()
            };
            if self.focusable(ORDER[i]) {
                if self.focus.is_editor() {
                    self.flush();
                }
                if let Some(pane) = ORDER[i].pane() {
                    self.activate_editor(pane);
                } else {
                    self.focus = ORDER[i];
                    if self.focus == Focus::Pins {
                        self.prepare_pin_focus();
                    }
                }
                return;
            }
        }
    }

    pub fn on_clearing_key(&mut self, key: Key) {
        if self.pane_mode == Mode::Music {
            self.on_music_view_key(key);
            return;
        }
        match key {
            Key::Right | Key::Char('l') => self.pane_mode = self.pane_mode.next(),
            Key::Left | Key::Char('h') => self.pane_mode = self.pane_mode.prev(),
            Key::Enter | Key::Char(' ') => self.pomo.toggle(),
            Key::Char('r') => {
                self.pomo.reset();
                self.msg = "timer reset".into();
            }
            _ => {}
        }
    }

    /// The Music view: ←/→ go round the views as everywhere in the clearing; ↑/↓ and Enter
    /// choose a row; the player's own keys (space, `[` `]`, `+` `-`, …) work as in F7.
    pub fn on_music_view_key(&mut self, key: Key) {
        let count = crate::music_view::rows(self).len();
        match key {
            Key::Right | Key::Char('l') => self.pane_mode = self.pane_mode.next(),
            Key::Left | Key::Char('h') => self.pane_mode = self.pane_mode.prev(),
            Key::Down | Key::Char('j') => self.music_row = (self.music_row + 1).min(count - 1),
            Key::Up | Key::Char('k') => self.music_row = self.music_row.saturating_sub(1),
            Key::Enter => self.choose_music_row(),
            _ => {
                self.transport_key(key);
            }
        }
    }

    /// Do what the Music view's selected row says.
    pub fn choose_music_row(&mut self) {
        use crate::music_view::MusicRow;
        let rows = crate::music_view::rows(self);
        let Some(&(row, _)) = rows.get(self.music_row.min(rows.len() - 1)) else {
            return;
        };
        match row {
            MusicRow::Player => self.open_player(),
            MusicRow::Source => self.run_action(Action::MusicSource),
            MusicRow::SignIn => {
                // The server form lives under Settings › Music, so Esc goes back there.
                self.open_settings_page(shell::Route::MusicPage);
                self.open_route(shell::Route::MusicServerForm);
            }
            MusicRow::SignOut => self.music_sign_out(),
        }
    }

    /// Forget the Jellyfin or Plex server and its token.
    pub fn music_sign_out(&mut self) {
        let mut cfg = music::Config::load();
        cfg.server.clear();
        cfg.api_key.clear();
        cfg.user_id.clear();
        if let Err(e) = cfg.save() {
            self.msg = format!("couldn't sign out: {e}");
            return;
        }
        let label = cfg.source.label();
        self.music = Music::spawn(cfg);
        self.music_row = 0;
        self.msg = format!("signed out of {label}");
    }

    /// The player's own keys, the same on the music pane and in the F7
    /// player: `[` `]` track, `←` `→` seek, space, `s` shuffle, `r` repeat,
    /// `+` `-` volume, `l` like. True if `key` was one of them. What each did
    /// comes back from the player as a note ("repeat: one").
    pub fn transport_key(&mut self, key: Key) -> bool {
        use music::Cmd;
        let cmd = match key {
            Key::Char(' ') => Cmd::PlayPause,
            Key::Right => Cmd::Seek(10),
            Key::Left => Cmd::Seek(-10),
            Key::Char(']') | Key::Char('n') => Cmd::Next,
            Key::Char('[') | Key::Char('p') => Cmd::Prev,
            Key::Char('s') => Cmd::Shuffle,
            Key::Char('r') => Cmd::Repeat,
            Key::Char('+') | Key::Char('=') => Cmd::Volume(10),
            Key::Char('-') => Cmd::Volume(-10),
            Key::Char('l') => Cmd::Like,
            _ => return false,
        };
        self.music.send(cmd);
        true
    }

    pub fn widget_hits(&self) -> &[(Rect, crate::gauges::Widget)] {
        &self.widget_hits
    }

    fn progress_click(&mut self, x: u16, y: u16) -> bool {
        let on = self.overlay == Overlay::None && hit(self.progress_hit, x, y);
        if on {
            self.run_action(Action::Progress);
        }
        on
    }

    /// A click on the bars the desk draws, or on the menu or box over it, by
    /// where it is on the screen.
    #[cfg(any(target_os = "linux", test))]
    pub(crate) fn desk_click(&mut self, x: u16, y: u16) {
        if self.widget_click(x, y) || self.bar_click(x, y) || self.progress_click(x, y) {
            return;
        }
        if self.overlay != Overlay::None {
            self.on_click(x, y);
        }
    }

    /// A left click focuses the pane under the pointer and acts on it.
    pub fn on_click(&mut self, x: u16, y: u16) {
        // The menu bar first: its titles, an open menu's rows, or a click away
        // that closes the menu.
        if !self.bars_apart && (self.widget_click(x, y) || self.bar_click(x, y)) {
            return;
        }
        if self.settings_click(x, y) {
            return;
        }
        #[cfg(target_os = "linux")]
        if self.drop_inbox_click(x, y) {
            return;
        }
        if !self.bars_apart && self.progress_click(x, y) {
            return;
        }
        if self.overlay == Overlay::None && self.strip_click(x, y) {
            return;
        }
        if self.desk_view == outline::DeskView::Outline && self.overlay == Overlay::None {
            self.commonplace.click(x, y);
            return;
        }
        if self.desk_view.is_box() && self.overlay == Overlay::None {
            self.box_view_pointer(|app| app.on_click(x, y));
            return;
        }
        if !self.desk_view.writes() && self.overlay == Overlay::None {
            return;
        }
        if self.overlay == Overlay::None {
            let beside = hit(self.commonplace.side_area, x, y);
            self.commonplace.select_side(beside);
            if beside {
                self.commonplace.click(x, y);
                return;
            }
        }
        if self.overlay == Overlay::Source && self.source_pointer(x, y, false) {
            return;
        }
        if self.pin_click(x, y) {
            return;
        }
        // The About box's link opens the studio's site; the Donate box's,
        // the Ko-fi page.
        if matches!(self.overlay, Overlay::About | Overlay::Donate) {
            let game = self.about_game_link.get();
            if matches!(self.overlay, Overlay::About) && hit(game, x, y) {
                self.open_game();
                return;
            }
            let r = self.about_link.get();
            if hit(r, x, y) {
                if matches!(self.overlay, Overlay::About) {
                    self.open_studio_site();
                } else {
                    self.open_kofi();
                }
            }
            return;
        }
        // The spelling popup takes clicks on itself; any other click closes
        // it and goes on as usual.
        if matches!(self.overlay, Overlay::Spelling { .. }) && self.click_spelling(x, y) {
            return;
        }
        if self.overlay != Overlay::None && self.box_click(x, y) {
            return;
        }
        // Any other box on top: a click mustn't reach the panes under it.
        if !matches!(self.overlay, Overlay::None | Overlay::Spelling { .. }) {
            return;
        }
        if self.path_click(x, y) {
            return;
        }
        if let Some(pane) = self.editor_at(x, y) {
            self.activate_editor(pane);
        }
        let clicked = self
            .create_hits
            .iter()
            .find(|(r, _)| hit(*r, x, y))
            .map(|&(_, w)| w);
        let view = self
            .view_hits
            .iter()
            .find(|(r, _)| hit(*r, x, y))
            .map(|&(_, m)| m);
        if let Some(mode) = view {
            if self.focus.is_editor() {
                self.flush();
            }
            self.focus = Focus::Clearing;
            self.pane_mode = mode;
        } else if let Some(want) = clicked {
            if self.focus.is_editor() {
                self.flush();
            }
            self.focus = Focus::Tree;
            self.start_create(want);
        } else if hit(self.rect_tree, x, y) {
            if self.focus.is_editor() {
                self.flush();
            }
            self.focus = Focus::Tree;
            let row = self.tree_scroll + (y - self.rect_tree.y) as usize;
            if row < self.visible.len() {
                self.tree_drag = Some((row, row));
                self.sel = row;
                let idx = self.visible[row];
                match self.project.nodes[idx].kind {
                    Kind::Container | Kind::Category => {
                        let open = self.project.nodes[idx].expanded;
                        self.project.nodes[idx].expanded = !open;
                        self.refresh_visible();
                    }
                    Kind::Scene => self.open_scene(idx),
                }
            }
        } else if hit(self.rect_codex, x, y) && self.codex.is_some() {
            self.flush();
            self.focus = Focus::Codex;
            if let Some(pane) = &mut self.codex {
                let (list, mut visible) = pane.appearances_layout(self.rect_codex);
                if let Some(row) = y.checked_sub(list.y.saturating_add(1))
                    && let Some(index) = visible.nth(usize::from(row))
                {
                    pane.sel = index;
                    self.on_codex_key(Key::Enter);
                }
            }
        } else if hit(self.rect_beside, x, y) && self.beside.is_some() {
            self.flush();
            self.focus = Focus::Beside;
        } else if hit(self.rect_prose, x, y) && self.open.is_some() {
            // Anywhere in the pane counts; the margins either side of the
            // column land at the nearest end of the line.
            self.focus = self.editor_focus();
            #[cfg(target_os = "linux")]
            if self.on_page() && !self.page_is_new() {
                return;
            }
            let r = self.rect_editor;
            let cx = x.clamp(r.x, r.x + r.width.saturating_sub(1));
            let cy = y.clamp(r.y, r.y + r.height.saturating_sub(1));
            if !self.page_pointer(x, y, false) && !self.heading_pointer(x, y, false) {
                let rows = self.editor.layout(self.edit_width);
                let vis = self.editor.scroll + (cy - r.y) as usize;
                self.editor.click(&rows, vis, (cx - r.x) as usize);
            }
            // Two clicks in the same place pick the word, three the paragraph.
            let now = Instant::now();
            let clicks = match self.last_click {
                Some((at, px, py, n))
                    if (px, py) == (x, y)
                        && now.duration_since(at) < Duration::from_millis(450) =>
                {
                    n + 1
                }
                _ => 1,
            };
            self.last_click = Some((now, x, y, clicks));
            match clicks {
                1 => {}
                2 => {
                    self.editor.select_word();
                    return;
                }
                _ => {
                    self.editor.select_paragraph();
                    return;
                }
            }
            // A misspelt word under the click offers its fixes right there.
            self.offer_spelling_at_caret();
        } else if hit(self.rect_scene, x, y) {
            if self.focus.is_editor() {
                self.flush();
            }
            self.focus = Focus::Clearing;
            if self.pane_mode != Mode::Music {
                self.pomo.toggle();
            } else if let Some(&(_, row)) = self.music_row_hits.iter().find(|(r, _)| hit(*r, x, y))
            {
                self.music_row = row;
                self.choose_music_row();
            } else {
                self.music.send(music::Cmd::PlayPause);
            }
        }
    }

    /// A right click in the prose: the same as a left click there, which
    /// offers spelling fixes when it lands on a misspelt word.
    pub fn on_right_click(&mut self, x: u16, y: u16) {
        if matches!(self.overlay, Overlay::Widget { .. }) {
            if !hit(self.widget_panel.get().0, x, y) {
                self.overlay = Overlay::None;
            }
            return;
        }
        if matches!(self.overlay, Overlay::Spelling { .. }) {
            self.overlay = Overlay::None;
        }
        // In the outline: highlight what's under the pointer and open what
        // can be done with it (rename, delete, details, a new scene…).
        if self.overlay == Overlay::None && hit(self.rect_tree, x, y) {
            let row = self.tree_scroll + (y - self.rect_tree.y) as usize;
            if row < self.visible.len() {
                self.sel = row;
                self.focus = Focus::Tree;
                self.open_bar(Some(crate::palette::Title::Book), true);
            }
            return;
        }
        if self.editor_at(x, y).is_some() {
            self.on_click(x, y);
        }
    }

    /// Extend the editor selection while the left button is held — or, in the
    /// tree, track where a dragged row would land.
    pub fn on_drag(&mut self, x: u16, y: u16) {
        if self.overlay == Overlay::Source {
            self.source_pointer(x, y, true);
            return;
        }
        if self.desk_accepts_input() && self.overlay == Overlay::None {
            return;
        }
        if matches!(
            self.overlay,
            Overlay::Widget { .. }
                | Overlay::Pins
                | Overlay::PinCategory { .. }
                | Overlay::Journal
                | Overlay::Scratchpad
                | Overlay::Handoff
                | Overlay::Spark { .. }
                | Overlay::Checks { .. }
                | Overlay::Lexicon
                | Overlay::ProseDashboard
                | Overlay::Continuity
                | Overlay::Milestones
                | Overlay::ReviewNotes
                | Overlay::Footnotes { .. }
                | Overlay::FootnoteReader(_)
                | Overlay::Help { .. }
                | Overlay::Productivity { .. }
                | Overlay::ProductivityInput { .. }
        ) {
            return;
        }
        if let Some((from, _)) = self.tree_drag {
            let r = self.rect_tree;
            let cy = y.clamp(r.y, r.y + r.height.saturating_sub(1));
            let row =
                (self.tree_scroll + (cy - r.y) as usize).min(self.visible.len().saturating_sub(1));
            self.tree_drag = Some((from, row));
            return;
        }
        if !self.focus.is_editor() || self.open.is_none() {
            return;
        }
        let r = self.rect_editor;
        if r.width == 0 || r.height == 0 {
            return;
        }
        if self.page_pointer(x, y, true) || self.heading_pointer(x, y, true) {
            return;
        }
        // Clamp to the pane so dragging past an edge keeps extending.
        let cx = x.clamp(r.x, r.x + r.width.saturating_sub(1));
        let cy = y.clamp(r.y, r.y + r.height.saturating_sub(1));
        let rows = self.editor.layout(self.edit_width);
        let vis = self.editor.scroll + (cy - r.y) as usize;
        self.editor.drag(&rows, vis, (cx - r.x) as usize);
        // Dragging from a misspelt word is selecting, not asking for fixes.
        if self.editor.has_selection()
            && matches!(self.overlay, Overlay::Spelling { inline: true, .. })
        {
            self.overlay = Overlay::None;
        }
    }

    /// Copy the editor selection, sharing it with the system clipboard when available.
    pub fn copy_selection(&mut self) {
        match self.editor.selected_text() {
            Some(text) if !text.is_empty() => {
                let n = text.chars().count();
                self.clip = text.clone();
                // Tests never touch the computer's clipboard.
                if !self.background || copy_to_clipboard(&text) {
                    self.msg = format!("Copied {n} character{}", if n == 1 { "" } else { "s" });
                } else {
                    self.msg =
                        "copied for Ctrl-V here · could not share it with the system clipboard"
                            .into();
                }
            }
            _ => self.msg = "nothing selected".into(),
        }
    }

    /// Wheel scrolls whichever pane is under the pointer, without stealing focus.
    pub fn on_scroll(&mut self, x: u16, y: u16, down: bool) {
        const STEP: usize = 3;
        if self.bar_scroll(down) || self.settings_wheel(down) {
            return;
        }
        if self.overlay == Overlay::None
            && (!self.desk_view.writes() || hit(self.commonplace.side_area, x, y))
        {
            if self.desk_view.is_box() {
                self.box_view_pointer(|app| app.on_scroll(x, y, down));
                return;
            }
            if self.desk_view == outline::DeskView::Outline
                && self.commonplace.inspector_wheel(x, y, down)
            {
                return;
            }
            if self.desk_view == outline::DeskView::Write {
                self.commonplace.select_side(true);
            }
            self.scroll_desk(down);
            return;
        }
        if self.pin_wheel(x, y, down) {
            return;
        }
        if self.help_wheel(down, STEP) {
            return;
        }
        // WrOS's own screens: the wheel moves the list (or scrolls the page)
        // as ↑↓ do there.
        if matches!(
            self.overlay,
            Overlay::Checks { .. }
                | Overlay::Lexicon
                | Overlay::ProseDashboard
                | Overlay::Continuity
                | Overlay::Milestones
                | Overlay::ReviewNotes
                | Overlay::Spark { .. }
                | Overlay::Productivity { .. }
                | Overlay::Journal
                | Overlay::Handoff
        ) {
            self.on_overlay_key(if down { Key::Down } else { Key::Up });
            return;
        }
        // The merge panel scrolls the version under the pointer.
        if let Overlay::Merge { side, scroll, .. } = &mut self.overlay {
            let panes = self.merge_panes.get();
            if let Some(i) = (0..2).find(|&i| hit(panes[i].0, x, y)) {
                *side = i;
                scroll[i] = if down {
                    (scroll[i] + STEP).min(panes[i].1)
                } else {
                    scroll[i].saturating_sub(STEP)
                };
            }
            return;
        }
        // A list on top (the menu, the corkboard, Ctrl-K…) moves with the
        // wheel; nothing under it scrolls.
        if self.overlay != Overlay::None {
            if !matches!(self.overlay, Overlay::Spelling { .. } | Overlay::Reading) {
                self.on_overlay_key(if down { Key::Down } else { Key::Up });
            }
            return;
        }
        if self.page_wheel(x, y, down) {
            return;
        }
        if let Some(pane) = self.editor_at(x, y) {
            self.scroll_editor_view(pane, down, STEP);
            return;
        }
        if hit(self.rect_tree, x, y) {
            if down {
                self.tree_scroll =
                    (self.tree_scroll + STEP).min(self.visible.len().saturating_sub(1));
            } else {
                self.tree_scroll = self.tree_scroll.saturating_sub(STEP);
            }
        } else if hit(self.rect_prose, x, y) {
            let rows = self.editor.layout(self.edit_width);
            if down {
                self.editor.scroll = (self.editor.scroll + STEP).min(rows.len().saturating_sub(1));
            } else {
                self.editor.scroll = self.editor.scroll.saturating_sub(STEP);
            }
        } else if hit(self.rect_beside, x, y)
            && let Some(b) = &mut self.beside
        {
            b.scroll = if down {
                b.scroll + STEP
            } else {
                b.scroll.saturating_sub(STEP)
            };
        }
    }

    // ---- themes ------------------------------------------------------

    /// Preset names plus the custom slot, in picker order.
    pub fn theme_names(&self) -> Vec<String> {
        let mut v: Vec<String> = theme::presets().into_iter().map(|t| t.name).collect();
        v.push("Custom…".into());
        v
    }

    /// What Grimoire's own Settings group held: themes, music, spellcheck and
    /// how the page and the manuscript look. Settings lists these rows on its
    /// pages, labelled with their state ("Turn spellcheck off").
    pub fn setting_rows(&self) -> Vec<(String, Action)> {
        let row = |label: &str, key: &str| format!("{label:<26}{key}");
        let on_off =
            |on: bool, what: &str| format!("Turn {what} {}", if on { "off" } else { "on" });
        vec![
            ("WrOS settings…".into(), Action::Settings),
            ("System settings…".into(), Action::SystemSettings),
            ("Workspaces…".into(), Action::Workspaces),
            ("Toggle outline".into(), Action::ToggleOutline),
            (row("Themes…", "(F9)"), Action::Themes),
            ("Music source…".into(), Action::MusicSource),
            (on_off(self.spell_on, "spellcheck"), Action::Spellcheck),
            (
                format!("Spelling: {}", self.spell_lang.name()),
                Action::SpellingLanguage,
            ),
            (on_off(self.icons_on, "tree icons"), Action::Icons),
            (
                match self.line_width {
                    0 => "Line width: the whole pane".to_string(),
                    w => format!("Line width: {w} columns"),
                },
                Action::LineWidth,
            ),
            (
                on_off(self.typewriter, "typewriter scrolling"),
                Action::Typewriter,
            ),
            (
                format!(
                    "Formatting while typing · {}",
                    if self.formatting { "shown" } else { "signs" }
                ),
                Action::Formatting,
            ),
            (
                format!(
                    "Headings while typing · {}",
                    match self.headings {
                        grimoire_core::settings::Headings::Bold => "bold",
                        grimoire_core::settings::Headings::Big => "big letters",
                        grimoire_core::settings::Headings::Book => "the book's font",
                    }
                ),
                Action::Headings,
            ),
            (
                format!(
                    "Outline while writing · {}",
                    if self.outline_beside {
                        "beside the page"
                    } else {
                        "only when you go to it"
                    }
                ),
                Action::TreeBeside,
            ),
            (
                format!(
                    "Pomodoro chime · {}",
                    if self.pomodoro_chime { "on" } else { "off" }
                ),
                Action::PomodoroChime,
            ),
            ("Reading voice…".into(), Action::Voices),
            ("Manuscript look…".into(), Action::ManuscriptLook),
            ("Paperback look…".into(), Action::PaperbackLook),
            ("Ebook details…".into(), Action::EbookDetails),
            ("Author details…".into(), Action::AuthorDetails),
            (
                format!(
                    "Search catalogues online from @ and Add a source · {}",
                    if self.catalogue_on { "on" } else { "off" }
                ),
                Action::CatalogueSearch,
            ),
            ("Words spellcheck was taught…".into(), Action::TaughtWords),
        ]
    }

    /// The book's backup from what is already known (nothing is read here).
    pub fn backup_mark(&self) -> Option<BackupMark> {
        self.deck.backup_mark
    }

    pub(crate) fn read_backup_mark(&self) -> Option<BackupMark> {
        let backups = &self.deck.shell.backup;
        if backups.auto.failing() {
            return Some(BackupMark::Failed);
        }
        if backups.job.is_some() {
            return Some(BackupMark::Running);
        }
        if !backups.status.configured {
            return None;
        }
        // This book's folder exactly, as Backups judges it; the tag's folder
        // name could be any book's ("Novel" for "My Novel", "Book" untagged).
        let root = self
            .project
            .root
            .canonicalize()
            .unwrap_or_else(|_| self.project.root.clone());
        let ours = |path: &str| std::path::Path::new(path) == root;
        if backups
            .status
            .queued_backups
            .iter()
            .any(|q| ours(&q.project))
        {
            return Some(BackupMark::Waiting);
        }
        backups
            .status
            .snapshots
            .iter()
            .any(|s| ours(&s._path) && chrono::DateTime::parse_from_rfc3339(&s.time).is_ok())
            .then_some(BackupMark::Done)
    }

    /// The screens Ctrl-K (and a Super tap) may leave for Find anything:
    /// none of them holds typing that leaving would lose.
    pub fn find_anything_opens_here(&self) -> bool {
        matches!(
            self.overlay,
            Overlay::None
                | Overlay::Pins
                | Overlay::Journal
                | Overlay::Scratchpad
                | Overlay::Handoff
                | Overlay::Spark { .. }
                | Overlay::Checks { .. }
                | Overlay::Lexicon
                | Overlay::ProseDashboard
                | Overlay::Continuity
                | Overlay::Milestones
                | Overlay::ReviewNotes
                | Overlay::Footnotes { .. }
                | Overlay::FootnoteReader(_)
                | Overlay::Help { .. }
                | Overlay::Productivity { .. }
        )
    }

    /// A tap of Super: Find anything, just under the lit menu bar. A second
    /// tap closes it.
    pub fn open_find_under_bar(&mut self) {
        if matches!(
            self.overlay,
            Overlay::Palette {
                under_bar: true,
                ..
            }
        ) {
            self.overlay = Overlay::None;
            return;
        }
        self.open_palette();
        if let Overlay::Palette { under_bar, .. } = &mut self.overlay {
            *under_bar = true;
        }
    }

    /// Esc, F10 or the menu-bar shortcut: the bar, lit on the title used last.
    /// `open` drops that title's menu down at once (Alt and its letter).
    pub fn open_menu(&mut self) {
        self.open_bar(None, false);
    }

    /// Esc with nothing on top: the menu, from any pane. What's in the way
    /// goes first — a selection in the editor, or an open note, whichever pane
    /// has focus — so a second Esc opens it. Closing the menu leaves you in
    /// the pane you were in.
    pub fn escape(&mut self) {
        if self.focus == Focus::Pins {
            // Esc in the pins sidebar hides it.
            self.on_pin_key(Key::Esc);
        } else if self.focus.is_editor() && self.editor.has_selection() {
            self.editor.clear_selection();
        } else if !self.focus_mode && self.side_room && self.codex.is_some() {
            self.close_codex();
        } else if !self.focus_mode && self.side_room && self.beside.is_some() {
            self.close_beside();
        } else {
            self.open_bar(None, false);
        }
    }

    // ---- focus mode, and a scene beside --------------------------------

    /// Ctrl-D: show just the prose and any urgent warnings, or return to the desk.
    pub fn toggle_focus_mode(&mut self) {
        if self.pair.available && self.pair.mode != pair::Mode::Solo {
            let expanding = self.pair.mode == pair::Mode::Pair;
            self.pair_command(pair::Command::Focus);
            if expanding && self.expanded_write() {
                self.manual_scroll = false;
                self.last_caret = None;
                self.observe_deck(grimoire_core::tutorial::Event::FocusEntered);
            }
            return;
        }
        if self.focus_mode {
            self.focus_mode = false;
            self.msg = "focus mode off".into();
            self.save_deck();
            return;
        }
        self.activate_editor(Pane::Primary);
        if self.open.is_none() {
            self.msg = "open a scene first · focus mode is for writing one".into();
            return;
        }
        self.focus_mode = true;
        self.manual_scroll = false;
        self.last_caret = None;
        self.focus = self.editor_focus();
        self.observe_deck(grimoire_core::tutorial::Event::FocusEntered);
        // Short, so the hint beside it (which names the way out) fits.
        self.msg = "focus mode".into();
        self.save_deck();
    }

    fn expanded_write(&self) -> bool {
        self.pair.mode == pair::Mode::Focus
            && self.desk_view == outline::DeskView::Write
            && self.open.is_some()
    }

    /// Nothing left to write in (the scene was closed or deleted): focus
    /// mode steps aside rather than leave a blank screen with no tree.
    pub fn check_focus_mode(&mut self) {
        if self.focus_mode && self.open.is_none() {
            self.focus_mode = false;
            self.focus = Focus::Tree;
        }
    }

    /// Show the scene selected in the tree beside the one being written,
    /// read-only. `v` again on the same scene puts it away.
    pub fn open_beside(&mut self) {
        if let Some(&i) = self.visible.get(self.sel) {
            self.show_beside(i);
        }
    }

    /// The palette, narrowed to scenes: the chosen one opens beside.
    pub fn open_beside_picker(&mut self) {
        self.flush();
        let here = self.open.map(|i| self.project.nodes[i].path.clone());
        let entries: Vec<palette::Entry> = palette::entries(self)
            .into_iter()
            .filter_map(|mut e| match e.action {
                Action::Open(p) if Some(&p) != here.as_ref() => {
                    e.action = Action::Beside(p);
                    Some(e)
                }
                _ => None,
            })
            .collect();
        self.overlay = Overlay::Palette {
            query: String::new(),
            sel: 0,
            entries,
            under_bar: false,
        };
    }

    fn show_beside(&mut self, i: usize) {
        if self.views.secondary_visible && !self.second_apart() {
            self.hide_secondary();
            let outline = if self.deck.state.current().outline {
                self.deck.state.current().outline_width
            } else {
                0
            };
            self.side_room = !self.focus_mode && self.screen.0.saturating_sub(outline) >= 70;
        }
        let node = &self.project.nodes[i];
        if node.kind != Kind::Scene {
            self.msg = "pick a scene to show beside this one".into();
            return;
        }
        if self.open == Some(i) {
            self.msg = "that's the scene you're writing · pick another to show beside it".into();
            return;
        }
        if self.beside.as_ref().is_some_and(|b| b.path == node.path) {
            self.close_beside();
            return;
        }
        if !self.side_room {
            self.msg = "widen the window to show a scene beside this one".into();
            return;
        }
        let path = node.path.clone();
        self.msg = format!("{} beside", node.title);
        self.close_codex();
        self.beside = Some(BesidePane { path, scroll: 0 });
    }

    pub fn close_beside(&mut self) {
        self.beside = None;
        if self.focus == Focus::Beside {
            self.focus = if self.open.is_some() {
                Focus::Editor
            } else {
                Focus::Tree
            };
        }
    }

    /// The scene shown beside, if it's still in the book.
    pub fn beside_node(&self) -> Option<usize> {
        let b = self.beside.as_ref()?;
        self.project.nodes.iter().position(|n| n.path == b.path)
    }

    pub fn on_beside_key(&mut self, key: Key) {
        let Some(pane) = &mut self.beside else {
            self.focus = self.editor_focus();
            return;
        };
        let page = (self.rect_beside.height as usize).saturating_sub(2).max(1);
        match key {
            Key::Down | Key::Char('j') => pane.scroll += 1,
            Key::Up | Key::Char('k') => pane.scroll = pane.scroll.saturating_sub(1),
            Key::PageDown | Key::Char(' ') => pane.scroll += page,
            Key::PageUp => pane.scroll = pane.scroll.saturating_sub(page),
            Key::Home => pane.scroll = 0,
            Key::End => pane.scroll = usize::MAX / 2,
            // Swap: write in the one beside.
            Key::Enter | Key::Char('o') => {
                if let Some(i) = self.beside_node() {
                    self.close_beside();
                    self.reveal(i);
                    self.open_scene(i);
                    self.focus = self.editor_focus();
                }
            }
            Key::Char('q') => self.close_beside(),
            _ => {}
        }
    }

    /// Cycle the prose measure through a few common widths, and remember it.
    pub fn cycle_line_width(&mut self) {
        const WIDTHS: [usize; 5] = [60, 72, 80, 100, 0];
        let next = WIDTHS
            .iter()
            .position(|&w| w == self.line_width)
            .map_or(grimoire_core::settings::LINE_WIDTH, |i| {
                WIDTHS[(i + 1) % WIDTHS.len()]
            });
        self.line_width = next;
        Self::save_setting(|s| s.line_width = next);
        self.msg = if next == 0 {
            "lines fill the pane".into()
        } else {
            format!("lines up to {next} columns")
        };
    }

    pub fn toggle_typewriter(&mut self) {
        self.typewriter = !self.typewriter;
        let on = self.typewriter;
        Self::save_setting(|s| s.typewriter = on);
        self.msg = if on {
            "typewriter scrolling on (in focus mode)".into()
        } else {
            "typewriter scrolling off".into()
        };
    }

    /// Scroll the editor to follow the cursor — but only when it has moved,
    /// so the wheel can still look elsewhere. Focus mode with typewriter
    /// scrolling keeps the line mid-screen; otherwise a few rows stay free
    /// below it.
    pub fn follow_caret(&mut self, rows: &[grimoire_core::editor::VisRow]) {
        let h = self.edit_height;
        let focused_write = self.focus_mode || self.expanded_write();
        let key = (
            self.editor.cy,
            self.editor.cx,
            self.editor.lines.len(),
            self.edit_width,
            h,
            focused_write,
        );
        let moved = self.last_caret != Some(key);
        let cursor_moved = self
            .last_caret
            .is_none_or(|p| (p.0, p.1, p.2) != (key.0, key.1, key.2));
        if cursor_moved {
            self.manual_scroll = false;
        }
        // An edit forgets where the cursor was.
        let changed = self.last_caret.is_none_or(|p| p.2 != key.2);
        self.last_caret = Some(key);
        if self.manual_scroll || !moved {
            // Clamp document bounds, NOT the stationary caret. Otherwise a
            // wheel scroll is undone on the very next frame.
            self.editor.scroll = self.editor.scroll.min(rows.len().saturating_sub(1));
        } else if focused_write && self.typewriter {
            self.editor.centre_on_cursor(rows, h);
        } else {
            let (top, room) = (self.editor.scroll, 3.min(h / 4));
            self.editor.keep_room_below(rows, h, room);
            // The cursor went above what was in view, or what was below it is
            // gone: the page would show its row and nothing else. And what
            // fits on the page is shown from its first row.
            let now = self.editor.scroll;
            let at_top = self.editor.cursor_vis(rows).0 == now;
            let fits = rows.len() + room <= h;
            if now < top || changed && (at_top || fits) {
                self.editor.fill_from_above(rows, h, room);
            }
        }
    }

    fn close_codex(&mut self) {
        self.codex = None;
        if self.focus == Focus::Codex {
            self.focus = if self.open.is_some() {
                Focus::Editor
            } else {
                Focus::Tree
            };
        }
    }

    pub fn open_player(&mut self) {
        self.overlay = Overlay::Player {
            tab: Tab::Queue,
            sel: 0,
            follow: true,
            query: String::new(),
            find: String::new(),
            typing: false,
        };
        self.music.note = None;
        self.music.send(music::Cmd::FetchQueue);
        self.player_fetched = Some(std::time::Instant::now());
    }

    /// While the player is open, keep the queue fresh and the selection on
    /// the playing track (until you move it yourself).
    pub fn tick_player(&mut self) {
        let Overlay::Player {
            tab, sel, follow, ..
        } = &mut self.overlay
        else {
            return;
        };
        if *tab == Tab::Queue
            && *follow
            && let Some(i) = self.music.queue.iter().position(|it| it.current)
        {
            *sel = i;
        }
        if self
            .player_fetched
            .is_none_or(|t| t.elapsed() > std::time::Duration::from_secs(4))
        {
            self.music.send(music::Cmd::FetchQueue);
            self.player_fetched = Some(std::time::Instant::now());
        }
    }

    /// project.md: the map of the book, regenerated.
    fn write_project_map(&mut self) {
        self.flush();
        match manuscript::write_project_file(&self.project) {
            Ok(p) => {
                self.msg = format!(
                    "project map written to {}",
                    p.file_name().unwrap_or_default().to_string_lossy()
                )
            }
            Err(e) => self.msg = format!("could not write project.md: {e}"),
        }
    }

    /// The whole manuscript as one Markdown file, in manuscript format.
    fn compile_markdown(&mut self) {
        self.flush();
        match manuscript::compile(&self.project) {
            Ok(c) => {
                let skipped = if c.skipped > 0 {
                    format!(", {} skipped", c.skipped)
                } else {
                    String::new()
                };
                self.msg = format!(
                    "compiled {} ch / {} scenes / {} words{skipped} -> {}",
                    c.chapters,
                    c.scenes,
                    c.words,
                    c.path.file_name().unwrap_or_default().to_string_lossy()
                );
                let warnings = export::citation_warnings(&self.project);
                if let Some(first) = warnings.first() {
                    self.msg = format!(
                        "Compiled Markdown · {} citation issues · {first}",
                        warnings.len()
                    );
                }
                if let Some(old) = &c.kept {
                    self.msg = format!("{} · {}", self.msg, grimoire_core::made::kept_line(old));
                }
            }
            Err(e) => self.msg = format!("compile failed: {e}"),
        }
    }

    /// Save `source` and switch to it. Choosing from the picker is asking for music, so it
    /// starts (`wake`); stepping through sources in Settings starts one only if music was
    /// already going.
    fn select_music_source(&mut self, source: music::Source, wake: bool) {
        let mut cfg = music::Config::load();
        cfg.source = source;
        if let Err(e) = cfg.save() {
            self.msg = format!("couldn't save the music source: {e}");
            return;
        }
        self.music = if wake || self.music.is_awake() {
            Music::spawn(cfg)
        } else {
            Music::dormant(cfg)
        };
        self.refresh_music_file_counts();
        self.msg = format!("music: {}", source.label());
    }

    /// Settings › Music: YouTube plays as it arrives, or after downloading. A player that is
    /// running starts again with the new way, so its queue starts over.
    pub(crate) fn toggle_youtube_play(&mut self) {
        let mut cfg = music::Config::load();
        cfg.youtube_play = match cfg.youtube_play {
            music::YoutubePlay::Stream => music::YoutubePlay::Download,
            music::YoutubePlay::Download => music::YoutubePlay::Stream,
        };
        if let Err(e) = cfg.save() {
            self.msg = format!("couldn't save how YouTube plays: {e}");
            return;
        }
        let play = cfg.youtube_play;
        self.music = if self.music.is_awake() {
            Music::spawn(cfg)
        } else {
            Music::dormant(cfg)
        };
        self.msg = match play {
            music::YoutubePlay::Stream => "YouTube plays as it arrives".into(),
            music::YoutubePlay::Download => "YouTube plays after downloading".into(),
        };
    }

    pub fn open_theme_picker(&mut self) {
        let names = self.theme_names();
        let sel = names
            .iter()
            .position(|n| *n == self.theme.name)
            .unwrap_or(names.len() - 1);
        self.overlay = Overlay::Themes {
            sel,
            restore: self.theme.clone(),
        };
    }

    /// Show the theme at `i` immediately, so moving the cursor previews it.
    fn preview(&mut self, i: usize) {
        let presets = theme::presets();
        if i < presets.len() {
            self.theme = presets[i].clone();
        } else if self.theme.name != "Custom" {
            // Entering the custom slot starts from whatever you were just on:
            // its colours, and its Pomodoro world and Visualizer to go on with.
            let from = std::mem::replace(&mut self.theme.name, "Custom".into());
            self.theme.pick_world(from.clone());
            self.theme.pick_look(from);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Enter,
    Backspace,
    Delete,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    Esc,
    Tab,
    BackTab,
    F(u8),
    Other,
}

/// Put the likeliest fix first: fewest edits (a swap counts as one), then the
/// same letters rearranged, then the same length, then the same first letter.
/// "Teh" offers "The" before "Ted" or "Eh".
/// How far a word may be accepted from here on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ignore {
    Now,
    Book,
    Everywhere,
}

/// A scene that was read from its file ends with a line of its own.
fn same_words(a: &str, b: &str) -> bool {
    a.trim_matches('\n') == b.trim_matches('\n')
}

/// The same renames, back again.
fn turned(renames: &[(PathBuf, PathBuf)]) -> Vec<(PathBuf, PathBuf)> {
    let back = |(from, to): &(PathBuf, PathBuf)| (to.clone(), from.clone());
    renames.iter().map(back).collect()
}

/// The best few suggestions for a misspelt word, each in the word's own
/// capitalisation.
fn suggestions_for(speller: &spell::Speller, word: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for s in rank_suggestions(word, speller.suggest(word, 8), 8) {
        let s = spell::match_case(word, &s);
        if s != word && !out.contains(&s) {
            out.push(s);
        }
    }
    out.truncate(5);
    out
}

fn rank_suggestions(word: &str, mut found: Vec<String>, max: usize) -> Vec<String> {
    let w = word.to_lowercase();
    let len = w.chars().count() as isize;
    let first = w.chars().next();
    let letters = |s: &str| {
        let mut v: Vec<char> = s.chars().collect();
        v.sort_unstable();
        v
    };
    let mine = letters(&w);
    found.sort_by_key(|s| {
        let l = s.to_lowercase();
        (
            search::distance(&w, &l),
            // Same letters in a different order is the classic typo.
            letters(&l) != mine,
            (l.chars().count() as isize - len).unsigned_abs(),
            l.chars().next() != first,
        )
    });
    found.truncate(max);
    found
}

/// Today's starting word count, so the status line can show a session delta.
/// Stored in `.grimoire/progress.toml`, which belongs in .gitignore.
fn today_string() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

/// How words are counted, recorded beside the baseline. 2: `%% notes %%` and
/// TKs aren't words. A baseline written under an older rule is moved by what
/// the new rule takes out of the book as it stands, so upgrading mid-day
/// doesn't make "today" jump.
const COUNT_RULE: u32 = 2;

fn load_baseline(project: &Project, today: &str) -> Result<DayTotals> {
    let dir = project.root.join(".grimoire");
    let path = dir.join("progress.toml");

    if let Ok(s) = fs::read_to_string(&path) {
        let mut date = String::new();
        let mut total = None;
        let mut without_footnotes = None;
        let mut rule = 1;
        for line in s.lines() {
            if let Some(v) = line.strip_prefix("date = ") {
                date = v.trim().trim_matches('"').to_string();
            } else if let Some(v) = line.strip_prefix("baseline = ") {
                total = v.trim().parse().ok();
            } else if let Some(v) = line.strip_prefix("baseline_without_footnotes = ") {
                without_footnotes = v.trim().parse().ok();
            } else if let Some(v) = line.strip_prefix("rule = ") {
                rule = v.trim().parse().unwrap_or(1);
            }
        }
        if date == today {
            let mut baseline = DayTotals {
                total: total.unwrap_or_else(|| project.total_words()),
                without_footnotes: without_footnotes
                    .filter(|_| total.is_some() && rule == COUNT_RULE),
            };
            if rule < COUNT_RULE {
                // Rule 1 counted every whitespace-separated word.
                let before: usize = project
                    .nodes
                    .iter()
                    .filter(|n| n.kind == Kind::Scene && n.in_manuscript)
                    .map(|n| n.body.split_whitespace().count())
                    .sum();
                baseline.total = (baseline.total + project.total_words()).saturating_sub(before);
                write_baseline(&dir, &path, today, baseline);
            }
            return Ok(baseline);
        }
    }

    let baseline = DayTotals::project(project, true);
    write_baseline(&dir, &path, today, baseline);
    Ok(baseline)
}

fn write_baseline(dir: &Path, path: &Path, today: &str, baseline: DayTotals) {
    // A project that's away isn't made again where it was.
    if !dir.is_dir() && !dir.parent().is_some_and(project::is_here) {
        return;
    }
    let _ = fs::create_dir_all(dir);
    let mut text = format!(
        "date = \"{today}\"\nbaseline = {}\nrule = {COUNT_RULE}\n",
        baseline.total
    );
    if let Some(without) = baseline.without_footnotes {
        text.push_str(&format!("baseline_without_footnotes = {without}\n"));
    }
    let _ = grimoire_core::atomic::write_text(path, &text);
}

/// Hand text to whatever clipboard tool this machine has.
fn thousands_plain(n: usize) -> String {
    grimoire_core::manuscript::commas(n)
}

fn read_clipboard() -> Option<String> {
    use std::process::{Command, Stdio};

    const TOOLS: &[(&str, &[&str])] = &[
        ("pbpaste", &[]),                              // macOS
        ("wl-paste", &["--no-newline"]),               // Wayland
        ("xclip", &["-selection", "clipboard", "-o"]), // X11
        ("xsel", &["--clipboard", "--output"]),        // X11 alternative
        (
            "powershell",
            &[
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "[Console]::OutputEncoding = [Text.Encoding]::UTF8; Get-Clipboard -Raw",
            ],
        ),
    ];
    for (cmd, args) in TOOLS {
        let Ok(out) = Command::new(cmd)
            .args(*args)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
        else {
            continue;
        };
        if out.status.success() {
            let text = String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n");
            // PowerShell ends what it prints with a line break of its own.
            let text = if *cmd == "powershell" {
                text.strip_suffix('\n').unwrap_or(&text).to_string()
            } else {
                text
            };
            return Some(text);
        }
    }
    None
}

fn copy_to_clipboard(text: &str) -> bool {
    use std::io::Write;
    use std::process::{Command, Stdio};

    const TOOLS: &[(&str, &[&str])] = &[
        ("pbcopy", &[]),                         // macOS
        ("wl-copy", &[]),                        // Wayland
        ("xclip", &["-selection", "clipboard"]), // X11
        ("xsel", &["--clipboard", "--input"]),   // X11 alternative
        // Windows. clip.exe mangles anything outside the console code page —
        // every em dash and curly quote in a manuscript — so PowerShell reads
        // stdin as UTF-8 and sets the clipboard itself.
        (
            "powershell",
            &[
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "[Console]::InputEncoding = [Text.Encoding]::UTF8; Set-Clipboard -Value ([Console]::In.ReadToEnd())",
            ],
        ),
    ];

    for (cmd, args) in TOOLS {
        let Ok(mut child) = Command::new(cmd)
            .args(*args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        else {
            continue;
        };
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(text.as_bytes());
        }
        return child.wait().map(|s| s.success()).unwrap_or(false);
    }
    // With no desktop clipboard tool, App::clip is the clipboard.
    true
}

#[cfg(test)]
#[cfg(unix)]
#[path = "app/clipboard_tests.rs"]
mod clipboard_fallback_tests;

#[cfg(all(test, windows))]
mod clipboard_tests {
    /// Uses the real clipboard, so it only runs when asked for:
    /// `cargo test -- --ignored clipboard`. The Windows CI job asks.
    #[test]
    #[ignore]
    fn clipboard_keeps_a_manuscript_line_intact() {
        let line = "\u{201c}Not yet,\u{201d} she said \u{2014} and meant it. Caf\u{e9}.";
        assert!(super::copy_to_clipboard(line));
        let out = std::process::Command::new("powershell")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "[Console]::OutputEncoding = [Text.Encoding]::UTF8; Get-Clipboard -Raw",
            ])
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim_end(), line);
    }
}

#[cfg(test)]
impl App {
    pub(crate) fn library_is_empty(&mut self) -> bool {
        self.commonplace.has_nothing()
    }
    pub(crate) fn step_details(&mut self, back: bool) {
        self.tree_step(back);
    }
}

#[cfg(test)]
mod today_tests {
    use super::*;

    /// A book whose one scene holds 11 words of prose and a 2-word note:
    /// 15 words the old way, counting the note and its fences.
    fn book(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("grimoire-today-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        let scene = d.join("manuscript/01-Chapter-One/01-Scene.md");
        fs::create_dir_all(scene.parent().unwrap()).unwrap();
        fs::write(&scene, "a b c d e f g h i j %% x y %% k\n").unwrap();
        d
    }

    fn open(root: &Path) -> App {
        App::with(
            Project::load(root).unwrap(),
            Setup {
                music: music::Config::default(),
                theme: theme::default_theme(),
                settings: Settings::default(),
                background: false,
            },
        )
        .unwrap()
    }

    #[test]
    fn a_new_counting_rule_mid_day_leaves_today_where_it_was() {
        let d = book("rule");
        let p = Project::load(&d).unwrap();
        let today = today_string();
        assert_eq!(p.total_words(), 11);
        // This morning, counted the old way, the book stood at 12: today +3.
        fs::create_dir_all(d.join(".grimoire")).unwrap();
        fs::write(
            d.join(".grimoire/progress.toml"),
            format!("date = \"{today}\"\nbaseline = 12\n"),
        )
        .unwrap();
        let baseline = load_baseline(&p, &today).unwrap();
        assert_eq!(p.total_words() as i64 - baseline.total as i64, 3);
        assert_eq!(baseline.without_footnotes, None);
        // Written back under the new rule, so it isn't moved twice.
        assert_eq!(load_baseline(&p, &today).unwrap(), baseline);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn today_matches_the_progress_log_after_reopening_a_book_left_open_at_midnight() {
        let root = book("midnight");
        let mut app = open(&root);
        app.baseline_date = "2026-11-08".into();
        let dir = root.join(".grimoire");
        write_baseline(
            &dir,
            &dir.join("progress.toml"),
            &app.baseline_date,
            app.baseline,
        );

        let today = "2026-11-09";
        app.tick_today_at(today.into());
        app.overlay = Overlay::None;
        app.focus = app.editor_focus();
        app.editor.scene_end();
        app.paste("\n\n[^note]: Two words.\n");
        assert!(app.commit_saves());
        app.note_day(true);
        assert_eq!(app.daily_progress().written, 3); // Native count includes the definition marker.
        let path = dir.join("days.txt");
        assert_eq!(fs::read_to_string(&path).unwrap(), "2026-11-09 14 3 11 0\n");

        app.productivity.config.include_footnotes = false;
        assert_eq!(app.daily_progress().written, 0);
        app.note_day(true);
        assert_eq!(fs::read_to_string(&path).unwrap(), "2026-11-09 14 3 11 0\n");

        app.paste("\nTwo body words[^note].\n");
        assert!(app.commit_saves());
        app.note_day(true);
        assert_eq!(app.daily_progress().written, 3);
        assert_eq!(fs::read_to_string(&path).unwrap(), "2026-11-09 17 6 14 3\n");
        app.productivity.config.include_footnotes = true;
        assert_eq!(app.daily_progress().written, 6);

        let reopened = Project::load(&root).unwrap();
        let baseline = load_baseline(&reopened, today).unwrap();
        assert_eq!(
            baseline,
            DayTotals {
                total: 11,
                without_footnotes: Some(11)
            }
        );
        let log = days::read(&root);
        assert_eq!(log.len(), 1);
        assert_eq!(log[0].written(false), 3);
        assert_eq!(
            reopened.total_words() as i64 - baseline.total as i64,
            log[0].written
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn split_progress_files_load_with_the_rollback_readers() {
        let root = book("rollback");
        let mut app = open(&root);
        let today = app.baseline_date.clone();
        app.overlay = Overlay::None;
        app.focus = app.editor_focus();
        app.editor.scene_end();
        app.paste("\n\nBody words[^note].\n\n[^note]: Two words.\n");
        assert!(app.commit_saves());
        app.note_day(true);

        // Same-day progress.toml reader from origin/neon/base-r18 (5726a4bf).
        let total = app.project.total_words();
        let mut date = String::new();
        let mut baseline = total;
        let mut rule = 1;
        let progress = fs::read_to_string(root.join(".grimoire/progress.toml")).unwrap();
        for line in progress.lines() {
            if let Some(v) = line.strip_prefix("date = ") {
                date = v.trim().trim_matches('"').to_string();
            } else if let Some(v) = line.strip_prefix("baseline = ") {
                baseline = v.trim().parse().unwrap_or(total);
            } else if let Some(v) = line.strip_prefix("rule = ") {
                rule = v.trim().parse().unwrap_or(1);
            }
        }
        assert_eq!(date, today);
        assert_eq!(rule, 2);
        assert_eq!(baseline, 11);
        assert_eq!(total - baseline, 5);
        assert!(progress.contains("baseline_without_footnotes = 11"));

        // days.txt reader from the same generation, represented as tuples.
        let text = fs::read_to_string(root.join(".grimoire/days.txt")).unwrap();
        let mut old_days: Vec<(chrono::NaiveDate, usize, i64)> = text
            .lines()
            .filter_map(|line| {
                let mut f = line.split_whitespace();
                Some((
                    chrono::NaiveDate::parse_from_str(f.next()?, "%Y-%m-%d").ok()?,
                    f.next()?.parse().ok()?,
                    f.next()?.parse().ok()?,
                ))
            })
            .collect();
        old_days.sort_by_key(|d| d.0);
        old_days.dedup_by_key(|d| d.0);
        let date = chrono::NaiveDate::parse_from_str(&today, "%Y-%m-%d").unwrap();
        assert_eq!(old_days, [(date, 16, 5)]);
        assert_eq!(days::read(&root)[0].written(false), 2);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_same_day_legacy_baseline_stays_unsplit() {
        let root = book("legacy");
        fs::write(
            root.join("manuscript/01-Chapter-One/01-Scene.md"),
            "a b c d e f g h[^note]\n\n[^note]: Two words.\n",
        )
        .unwrap();
        let dir = root.join(".grimoire");
        fs::create_dir_all(&dir).unwrap();
        let today = today_string();
        let old = format!("date = \"{today}\"\nbaseline = 8\nrule = {COUNT_RULE}\n");
        let path = dir.join("progress.toml");
        fs::write(&path, &old).unwrap();
        let mut app = open(&root);
        assert_eq!(app.daily_progress().written, 3);
        app.productivity.config.include_footnotes = false;
        assert_eq!(app.daily_progress().written, 3);
        app.note_day(true);
        assert_eq!(fs::read_to_string(path).unwrap(), old);
        assert_eq!(
            fs::read_to_string(dir.join("days.txt")).unwrap(),
            format!("{today} 11 3\n")
        );
        assert_eq!(days::read(&root)[0].written(false), 3);
        let _ = fs::remove_dir_all(&root);
    }
    #[test]
    fn failed_settlement_undo_preserves_taken_text() {
        let setup = |tag: &str| -> (PathBuf, PathBuf, PathBuf) {
            let root = book(tag);
            let scene = root.join("manuscript/01-Chapter-One/01-Scene.md");
            let copy = root
                .join("manuscript/01-Chapter-One/01-Scene (Ada's conflicted copy 2026-06-01).md");
            fs::write(
                &scene,
                "Original scene words.
",
            )
            .unwrap();
            fs::write(
                &copy,
                "Chosen copy words.
",
            )
            .unwrap();
            (root, scene, copy)
        };

        // 1. Missing Trash entry: failed undo must keep the taken copy on disk and in memory.
        let (root, scene, copy) = setup("settle-missing-trash");
        let mut app = open(&root);
        app.settle_as_it_is(copy.clone(), project::Settle::TakeCopy);
        assert_eq!(
            fs::read_to_string(&scene).unwrap(),
            "Chosen copy words.
"
        );
        let trash = project::trash_dir(&root);
        fs::remove_dir_all(&trash).unwrap();
        app.undo();
        assert!(app.msg.contains("couldn't undo"), "{}", app.msg);
        assert_eq!(
            fs::read_to_string(&scene).unwrap(),
            "Chosen copy words.
",
            "failed undo must not overwrite chosen prose on disk"
        );
        let idx = app
            .project
            .nodes
            .iter()
            .position(|n| n.path == scene)
            .unwrap();
        assert_eq!(
            app.project.nodes[idx].file_text(),
            "Chosen copy words.
",
            "failed undo must keep chosen prose in memory"
        );
        let _ = fs::remove_dir_all(&root);

        // 2. Occupied return path: failed undo must leave the chosen prose and occupant intact.
        let (root, scene, copy) = setup("settle-occupied-return");
        let mut app = open(&root);
        app.settle_as_it_is(copy.clone(), project::Settle::TakeCopy);
        fs::write(
            &copy,
            "New occupant.
",
        )
        .unwrap();
        app.undo();
        assert!(app.msg.contains("couldn't undo"), "{}", app.msg);
        assert_eq!(
            fs::read_to_string(&scene).unwrap(),
            "Chosen copy words.
"
        );
        assert_eq!(
            fs::read_to_string(&copy).unwrap(),
            "New occupant.
"
        );
        let _ = fs::remove_dir_all(&root);

        // 3. Redo after a scene edit: failed redo must preserve the edit and keep the copy beside it.
        let (root, scene, copy) = setup("settle-redo-edited");
        let mut app = open(&root);
        app.settle_as_it_is(copy.clone(), project::Settle::TakeCopy);
        app.undo();
        assert_eq!(
            fs::read_to_string(&scene).unwrap(),
            "Original scene words.
"
        );
        assert!(copy.exists());
        fs::write(
            &scene,
            "Edited after undo.
",
        )
        .unwrap();
        app.redo();
        assert!(app.msg.contains("couldn't redo"), "{}", app.msg);
        assert_eq!(
            fs::read_to_string(&scene).unwrap(),
            "Edited after undo.
"
        );
        assert!(
            copy.exists(),
            "failed redo must not move the copy back to Trash"
        );
        let _ = fs::remove_dir_all(&root);
    }
    #[test]
    fn restore_undo_round_trips_front_matter() {
        let root = book("restore-front-matter");
        let scene = root.join("manuscript/01-Chapter-One/01-Scene.md");
        let other = root.join("manuscript/01-Chapter-One/02-Other.md");
        let initial_front = "---
synopsis: Original synopsis
---
";
        let initial_inner = "synopsis: Original synopsis
";
        let initial_body = "Original body.
";
        fs::write(&scene, format!("{initial_front}{initial_body}")).unwrap();
        fs::write(
            &other,
            "Other scene.
",
        )
        .unwrap();

        let mut app = open(&root);
        let idx = app
            .project
            .nodes
            .iter()
            .position(|n| n.path == scene)
            .unwrap();
        let other_idx = app
            .project
            .nodes
            .iter()
            .position(|n| n.path == other)
            .unwrap();
        app.open_scene(idx);

        // 1. Restore a headerless version with a different body, save, undo, save, redo, save.
        app.restore_version(&scene, "Older body.\n");
        assert!(app.commit_saves());
        let saved = fs::read_to_string(&scene).unwrap();
        assert_eq!(
            grimoire_core::project::split_frontmatter(&saved),
            (None, "Older body.\n".into())
        );

        app.undo();
        assert!(app.commit_saves());
        let saved = fs::read_to_string(&scene).unwrap();
        assert_eq!(
            grimoire_core::project::split_frontmatter(&saved),
            (Some(initial_inner.into()), initial_body.into())
        );

        app.redo();
        assert!(app.commit_saves());
        let saved = fs::read_to_string(&scene).unwrap();
        assert_eq!(
            grimoire_core::project::split_frontmatter(&saved),
            (None, "Older body.\n".into())
        );

        // Undo back to initial state before testing metadata-only restore + scene switch + ordinary edit.
        app.undo();
        assert!(app.commit_saves());

        // 2. Metadata-only restore (identical body, different front matter).
        let alt_front = "---
synopsis: Restored synopsis
---
";
        let alt_inner = "synopsis: Restored synopsis
";
        app.restore_version(&scene, &format!("{alt_front}{initial_body}"));
        assert!(app.commit_saves());
        let saved = fs::read_to_string(&scene).unwrap();
        assert_eq!(
            grimoire_core::project::split_frontmatter(&saved),
            (Some(alt_inner.into()), initial_body.into())
        );

        // Switch away and back so history round-trips through undo_stash.
        app.open_scene(other_idx);
        app.open_scene(idx);

        // Intervening ordinary edit must not lose the restore metadata step beneath it.
        app.focus = app.editor_focus();
        app.editor.scene_end();
        app.paste(" Extra.");
        assert!(app.commit_saves());

        // First undo reverts only the ordinary edit; restored front matter remains.
        app.undo();
        assert!(app.commit_saves());
        let saved = fs::read_to_string(&scene).unwrap();
        assert_eq!(
            grimoire_core::project::split_frontmatter(&saved),
            (Some(alt_inner.into()), initial_body.into())
        );

        // Second undo reverts the metadata-only restore and marks the scene dirty so save persists it.
        app.undo();
        assert!(
            app.project.nodes[idx].dirty,
            "metadata-only undo must mark scene dirty"
        );
        assert!(app.commit_saves());
        let saved = fs::read_to_string(&scene).unwrap();
        assert_eq!(
            grimoire_core::project::split_frontmatter(&saved),
            (Some(initial_inner.into()), initial_body.into())
        );

        // Redo restores the metadata-only change again.
        app.redo();
        assert!(
            app.project.nodes[idx].dirty,
            "metadata-only redo must mark scene dirty"
        );
        assert!(app.commit_saves());
        let saved = fs::read_to_string(&scene).unwrap();
        assert_eq!(
            grimoire_core::project::split_frontmatter(&saved),
            (Some(alt_inner.into()), initial_body.into())
        );

        let _ = fs::remove_dir_all(&root);
    }
    #[test]
    fn current_replace_respects_selection_boundaries() {
        let root = book("replace-selection-boundaries");
        let scene = root.join("manuscript/01-Chapter-One/01-Scene.md");
        fs::write(
            &scene, "planned
",
        )
        .unwrap();

        let mut app = open(&root);
        let idx = app
            .project
            .nodes
            .iter()
            .position(|n| n.path == scene)
            .unwrap();
        app.open_scene(idx);
        app.find_opts.whole_words = true;

        // Select "ann" inside "planned", open Find, Tab, type "X", hit Enter.
        app.editor.select((0, 2), (0, 5));
        app.open_find();
        app.on_overlay_key(Key::Tab);
        app.on_overlay_key(Key::Char('X'));
        app.on_overlay_key(Key::Enter);
        assert_eq!(
            app.editor.text(),
            "planned
",
            "whole-words replace must not replace partial-word selection"
        );
        assert!(app.commit_saves());
        assert_eq!(
            fs::read_to_string(&scene).unwrap(),
            "planned
"
        );

        // With whole words off, the exact same partial selection is replaced.
        app.find_opts.whole_words = false;
        app.editor.select((0, 2), (0, 5));
        app.on_overlay_key(Key::Enter);
        assert_eq!(
            app.editor.text(),
            "plXed
"
        );
        assert!(app.commit_saves());
        assert_eq!(
            fs::read_to_string(&scene).unwrap(),
            "plXed
"
        );

        let _ = fs::remove_dir_all(&root);
    }
    #[test]
    fn failed_hit_open_never_selects_other_prose() {
        let root = book("failed-hit-open");
        let a = root.join("manuscript/01-Chapter-One/01-Scene.md");
        let b = root.join("manuscript/01-Chapter-One/02-Second.md");
        fs::write(
            &a,
            "Alpha prose stays untouched.
",
        )
        .unwrap();
        fs::write(
            &b,
            "lantern glows at the start.
",
        )
        .unwrap();

        // 1. Delete B, allow one missing disk check, then press Enter on the hit in B.
        let mut app = open(&root);
        let a_idx = app.project.nodes.iter().position(|n| n.path == a).unwrap();
        let b_idx = app.project.nodes.iter().position(|n| n.path == b).unwrap();
        app.open_scene(a_idx);
        app.editor.clear_selection();
        app.open_find_book("lantern".into());
        fs::remove_file(&b).unwrap();
        let _ = app.project.check_disk(b_idx, true);
        app.on_overlay_key(Key::Enter);

        assert_eq!(
            app.open
                .and_then(|o| app.project.nodes.get(o))
                .map(|n| n.path.as_path()),
            Some(a.as_path()),
            "A remains the open scene when B is gone"
        );
        assert_eq!(
            app.editor.selection(),
            None,
            "failed hit open must never select offsets in A"
        );
        assert!(
            !app.msg.contains("match 1 of"),
            "failed hit open must not show success notice: {}",
            app.msg
        );
        let _ = fs::remove_dir_all(&root);

        // 2. Changed B at the same path: hit is stale and must not select new bytes.
        let root = book("changed-hit-open");
        let a = root.join("manuscript/01-Chapter-One/01-Scene.md");
        let b = root.join("manuscript/01-Chapter-One/02-Second.md");
        fs::write(
            &a,
            "Alpha prose.
",
        )
        .unwrap();
        fs::write(
            &b,
            "lantern glows.
",
        )
        .unwrap();
        let mut app = open(&root);
        let a_idx = app.project.nodes.iter().position(|n| n.path == a).unwrap();
        app.open_scene(a_idx);
        app.open_find_book("lantern".into());
        fs::write(
            &b,
            "completely rewritten line.
",
        )
        .unwrap();
        app.on_overlay_key(Key::Enter);
        assert_eq!(
            app.editor.selection(),
            None,
            "stale hit must not select offsets in changed B"
        );
        assert!(
            app.msg.contains("changed since the search"),
            "expected stale-match notice, got: {}",
            app.msg
        );
        let _ = fs::remove_dir_all(&root);

        // 3. Valid secondary-pane hit activates secondary pane and selects the match.
        let root = book("secondary-hit-open");
        let a = root.join("manuscript/01-Chapter-One/01-Scene.md");
        let b = root.join("manuscript/01-Chapter-One/02-Second.md");
        fs::write(
            &a,
            "Alpha prose.
",
        )
        .unwrap();
        fs::write(
            &b,
            "lantern glows.
",
        )
        .unwrap();
        let mut app = open(&root);
        let a_idx = app.project.nodes.iter().position(|n| n.path == a).unwrap();
        let b_idx = app.project.nodes.iter().position(|n| n.path == b).unwrap();
        app.open_scene(a_idx);
        app.open_secondary_node(b_idx);
        app.activate_editor(Pane::Primary);
        app.open_find_book("lantern".into());
        app.on_overlay_key(Key::Enter);
        assert_eq!(app.views.active, Pane::Secondary);
        assert_eq!(app.editor.selected_text().as_deref(), Some("lantern"));
        assert!(app.msg.contains("match 1 of 1"), "{}", app.msg);
        let _ = fs::remove_dir_all(&root);
    }
    #[test]
    fn replace_requires_current_hit_set() {
        // 1. Adopting a second match while confirmation is open refreshes and blocks mutation until reconfirmed.
        let root = book("replace-stale-confirm");
        let a = root.join("manuscript/01-Chapter-One/01-Scene.md");
        let b = root.join("manuscript/01-Chapter-One/02-Second.md");
        fs::write(
            &a,
            "lantern on the pier.
",
        )
        .unwrap();
        fs::write(
            &b,
            "quiet harbour.
",
        )
        .unwrap();

        let mut app = open(&root);
        app.open_find_book("lantern".into());
        app.on_overlay_key(Key::Tab);
        for c in "beacon".chars() {
            app.on_overlay_key(Key::Char(c));
        }
        app.replace_all_key();
        assert!(matches!(
            app.overlay,
            Overlay::FindBook {
                confirm: true,
                ref hits,
                ..
            } if hits.len() == 1
        ));

        // External edit adds a second match in B; sync_tick adopts it.
        fs::write(
            &b,
            "lantern in the mist.
",
        )
        .unwrap();
        // The first tick notes the change on disk and the second adopts it.
        app.last_disk_check = None;
        app.sync_tick();
        app.last_disk_check = None;
        app.sync_tick();
        assert_eq!(
            app.project
                .nodes
                .iter()
                .filter(|n| n.body.contains("lantern"))
                .count(),
            2
        );

        // Confirming 'y' must NOT replace either file; it refreshes the list and clears confirm.
        app.on_overlay_key(Key::Char('y'));
        assert_eq!(
            fs::read_to_string(&a).unwrap(),
            "lantern on the pier.
"
        );
        assert_eq!(
            fs::read_to_string(&b).unwrap(),
            "lantern in the mist.
"
        );
        assert!(matches!(
            app.overlay,
            Overlay::FindBook {
                confirm: false,
                ref hits,
                ..
            } if hits.len() == 2
        ));

        // Now reconfirming applies to the current two-match set.
        app.replace_all_key();
        app.on_overlay_key(Key::Char('y'));
        assert_eq!(
            fs::read_to_string(&a).unwrap(),
            "beacon on the pier.
"
        );
        assert_eq!(
            fs::read_to_string(&b).unwrap(),
            "beacon in the mist.
"
        );
        let _ = fs::remove_dir_all(&root);

        // 2. Swapping a single hit's text before replace_hit leaves unrelated words untouched.
        let root = book("replace-single-hit-swap");
        let a = root.join("manuscript/01-Chapter-One/01-Scene.md");
        fs::write(
            &a,
            "lantern glows.
",
        )
        .unwrap();
        let mut app = open(&root);
        let hits = search::book(&app.project, &app.parents, "lantern", app.find_opts);
        assert_eq!(hits.len(), 1);
        let hit = hits[0].clone();
        // Mutate the live scene so the cached offset now points at unrelated words.
        let idx = app.project.nodes.iter().position(|n| n.path == a).unwrap();
        app.project.nodes[idx].body = "harbour glows.
"
        .into();
        // The open scene's editor is copied over its body on flush, so change both.
        if app.open == Some(idx) {
            app.editor.set_text(
                "harbour glows.
",
            );
        }
        app.mark_changed(idx);
        app.replace_hit(&hit, "lantern", "beacon");
        assert_eq!(
            app.project.nodes[idx].body,
            "harbour glows.
"
        );
        assert!(app.msg.contains("changed since the search"), "{}", app.msg);
        let _ = fs::remove_dir_all(&root);
    }
    #[test]
    fn project_replace_arms_backup_between_ticks() {
        let root = book("replace-arms-backup");
        let scene = root.join("manuscript/01-Chapter-One/01-Scene.md");
        fs::write(
            &scene,
            "lantern on the quay.
",
        )
        .unwrap();

        let mut app = open(&root);
        let t0 = Instant::now();
        app.deck.shell.backup.auto.observe(t0, false);
        assert!(!app.deck.shell.backup.auto.due(t0 + backup::AUTO_PAUSE * 6));

        // No-op replace (query not present) must not arm a backup.
        app.open_find_book("nonexistent".into());
        app.on_overlay_key(Key::Tab);
        app.on_overlay_key(Key::Char('X'));
        app.replace_all_key();
        let after_noop = Instant::now();
        app.deck.shell.backup.auto.observe(after_noop, false);
        assert!(
            !app.deck
                .shell
                .backup
                .auto
                .due(after_noop + backup::AUTO_PAUSE * 6),
            "no-op replace must not arm automatic backup"
        );

        // Real project-wide replace marks dirty and commits in one action, with no intermediate tick.
        app.open_find_book("lantern".into());
        app.on_overlay_key(Key::Tab);
        for c in "beacon".chars() {
            app.on_overlay_key(Key::Char(c));
        }
        app.replace_all_key();
        app.on_overlay_key(Key::Char('y'));
        assert_eq!(
            fs::read_to_string(&scene).unwrap(),
            "beacon on the quay.
"
        );
        assert_eq!(app.project.dirty_count(), 0);

        // Next clean observation finishes the dirty edge; due after AUTO_PAUSE, not before.
        let clean_at = Instant::now();
        app.deck.shell.backup.auto.observe(clean_at, false);
        assert!(
            !app.deck
                .shell
                .backup
                .auto
                .due(clean_at + backup::AUTO_PAUSE - Duration::from_secs(1)),
            "backup must not be due before AUTO_PAUSE"
        );
        assert!(
            app.deck
                .shell
                .backup
                .auto
                .due(clean_at + backup::AUTO_PAUSE),
            "project replace must arm automatic backup after AUTO_PAUSE"
        );

        let _ = fs::remove_dir_all(&root);
    }
    #[test]
    fn destructive_edit_needs_history() {
        let root = book("destructive-edit-needs-history");
        let a = root.join("manuscript/01-Chapter-One/01-Scene.md");
        let b = root.join("manuscript/01-Chapter-One/02-Second.md");
        let front_a = "---
synopsis: Scene A
---
";
        let front_b = "---
synopsis: Scene B
---
";
        let inner_a = "synopsis: Scene A
";
        let inner_b = "synopsis: Scene B
";
        fs::write(
            &a,
            format!(
                "{front_a}lantern one.
"
            ),
        )
        .unwrap();
        fs::write(
            &b,
            format!(
                "{front_b}lantern two.
"
            ),
        )
        .unwrap();

        let mut app = open(&root);
        let a_idx = app.project.nodes.iter().position(|n| n.path == a).unwrap();
        let b_idx = app.project.nodes.iter().position(|n| n.path == b).unwrap();
        app.open_scene(a_idx);

        // Block history specifically for the second target (02-Second.md) with a regular file.
        let hist_dir_b = root.join(".grimoire/history/manuscript/01-Chapter-One/02-Second");
        fs::create_dir_all(hist_dir_b.parent().unwrap()).unwrap();
        fs::write(&hist_dir_b, "blocker").unwrap();

        // 1. Whole-project replace must fail preflight and retain both scenes' bodies, headers, and undo state.
        let undo_before = app.tree_undo.len();
        app.open_find_book("lantern".into());
        app.on_overlay_key(Key::Tab);
        for c in "beacon".chars() {
            app.on_overlay_key(Key::Char(c));
        }
        app.replace_all_key();
        app.on_overlay_key(Key::Char('y'));
        assert!(
            app.msg.contains("replace cancelled"),
            "expected cancelled message, got: {}",
            app.msg
        );
        assert_eq!(
            app.project.nodes[a_idx].body,
            "lantern one.
"
        );
        assert_eq!(
            app.project.nodes[b_idx].body,
            "lantern two.
"
        );
        assert_eq!(app.project.nodes[a_idx].front.as_deref(), Some(inner_a));
        assert_eq!(app.project.nodes[b_idx].front.as_deref(), Some(inner_b));
        assert_eq!(app.tree_undo.len(), undo_before);

        // 2. Restore on the blocked scene must also cancel and retain its body and header.
        app.open_scene(b_idx);
        app.restore_version(
            &b,
            "restored body.
",
        );
        assert!(
            app.msg.contains("restore cancelled"),
            "expected cancelled restore message, got: {}",
            app.msg
        );
        assert_eq!(
            app.project.nodes[b_idx].body,
            "lantern two.
"
        );
        assert_eq!(app.project.nodes[b_idx].front.as_deref(), Some(inner_b));
        assert_eq!(
            app.editor.text(),
            "lantern two.
"
        );

        // 3. Remove the obstruction: both restore and whole-project replace now succeed.
        fs::remove_file(&hist_dir_b).unwrap();
        app.restore_version(
            &b,
            &format!(
                "{front_b}lantern two restored.
"
            ),
        );
        assert!(app.msg.contains("restored"), "{}", app.msg);
        assert_eq!(
            app.project.nodes[b_idx].body,
            "lantern two restored.
"
        );

        app.open_find_book("lantern".into());
        app.on_overlay_key(Key::Tab);
        for c in "beacon".chars() {
            app.on_overlay_key(Key::Char(c));
        }
        app.replace_all_key();
        app.on_overlay_key(Key::Char('y'));
        assert!(app.msg.contains("replaced 2 in 2 scenes"), "{}", app.msg);
        assert_eq!(
            app.project.nodes[a_idx].body,
            "beacon one.
"
        );
        assert_eq!(
            app.project.nodes[b_idx].body,
            "beacon two restored.
"
        );

        let _ = fs::remove_dir_all(&root);
    }
    #[test]
    fn cr264_4974097229_export_reflects_compile_false_after_undo_and_redo() {
        use grimoire_core::export::{ExportOptions, Scope, export};

        let root = book("cr264-4974097229");
        let mut app = open(&root);
        let idx = app
            .project
            .nodes
            .iter()
            .position(|n| n.kind == grimoire_core::project::Kind::Scene)
            .expect("scene");
        let scene = app.project.nodes[idx].path.clone();
        let marker = "UNIQUE_COMPILE_MARKER";
        let included = format!("---\ncompile: true\n---\n{marker}\n");
        let excluded = format!("---\ncompile: false\n---\n{marker}\n");
        let export_md = |project: &grimoire_core::project::Project| -> String {
            // With the only scene left out, export refuses outright: that
            // counts as "the marker is not in the book".
            let generated = match export(
                project,
                &ExportOptions {
                    docx: false,
                    pdf: false,
                    epub: false,
                    markdown: true,
                    paperback: false,
                    paperback_pdf: false,
                    trim: None,
                    parts: None,
                    scope: Scope::Whole,
                },
            ) {
                Ok(generated) => generated,
                Err(e) if e.to_string().contains("nothing written to export yet") => {
                    return String::new();
                }
                Err(e) => panic!("export markdown: {e:#}"),
            };
            generated
                .files
                .iter()
                .map(|path| fs::read_to_string(path).unwrap_or_default())
                .collect::<Vec<_>>()
                .join("\n")
        };

        app.open_scene(idx);
        app.restore_version(&scene, &included);
        assert!(export_md(&app.project).contains(marker));

        app.focus = Focus::Editor;
        app.restore_version(&scene, &excluded);
        assert!(!export_md(&app.project).contains(marker));

        // Undo immediately without reopening: scene must be exported again.
        app.undo();
        assert!(export_md(&app.project).contains(marker));

        // Redo immediately without reopening: scene must be excluded again.
        app.redo();
        assert!(!export_md(&app.project).contains(marker));
    }
}

#[cfg(test)]
mod frontmatter_undo_tests {
    use super::*;

    #[test]
    fn apply_frontmatter_refreshes_compile_title_pov_and_status() {
        let mut node = grimoire_core::project::Node {
            kind: grimoire_core::project::Kind::Scene,
            area: grimoire_core::project::Area::Manuscript,
            title: "Original".into(),
            path: std::path::PathBuf::from("01-opening-scene.md"),
            depth: 1,
            expanded: false,
            children: Vec::new(),
            in_manuscript: true,
            compile: true,
            front_matter: false,
            front: None,
            body: "Hello.\n".into(),
            dirty: false,
            pov: None,
            status: None,
            seen: None,
            stat: None,
            read_only: false,
            parked: false,
            clash: false,
            copy_of: None,
            disk: grimoire_core::project::DiskState::default(),
        };

        App::apply_frontmatter(
            &mut node,
            Some("title: Draft One\ncompile: false\npov: Mara\nstatus: rough\n".into()),
        );
        assert!(!node.compile);
        assert_eq!(node.title, "Draft One");
        assert_eq!(node.pov.as_deref(), Some("Mara"));
        assert_eq!(node.status.as_deref(), Some("rough"));

        App::apply_frontmatter(&mut node, None);
        assert!(node.compile);
        assert_eq!(node.title, "Opening Scene");
        assert_eq!(node.pov, None);
        assert_eq!(node.status, None);
    }
}

#[cfg(test)]
mod spelling_tests {
    #[test]
    fn a_swapped_letter_beats_a_dropped_one() {
        let ranked = super::rank_suggestions(
            "Teh",
            vec!["Tet".into(), "Ted".into(), "Eh".into(), "The".into()],
            3,
        );
        assert_eq!(ranked[0], "The");
        assert_eq!(ranked.len(), 3);
    }
}

#[cfg(test)]
mod spelling_reload_tests {
    use super::*;

    fn during_load(delete: bool) {
        let root = grimoire_core::paths::home().join("Draft");
        fs::create_dir_all(&root).unwrap();
        project::scaffold(&root).unwrap();
        let mut app = App::with(
            Project::load(&root).unwrap(),
            Setup {
                music: music::Config::default(),
                theme: theme::default_theme(),
                settings: Settings::default(),
                background: false,
            },
        )
        .unwrap();
        app.background = true;
        app.user_dict = Some(spell::user_dictionary(&grimoire_core::paths::config_dir()));
        let teach = |app: &mut App| {
            app.ignore_word("Qwyrk", Ignore::Everywhere);
            app.ignore_word("Zorblat", Ignore::Book);
        };
        if delete {
            teach(&mut app);
        }
        app.load_speller();
        if delete {
            app.open_taught();
            app.on_overlay_key(Key::Delete);
            app.on_overlay_key(Key::Delete);
            assert!(matches!(&app.overlay, Overlay::Taught { words, .. } if words.is_empty()));
        } else {
            teach(&mut app);
        }
        // Deliver the worker's reply only now, regardless of when it finished.
        let reply = app.speller_rx.take().unwrap().recv().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(reply).unwrap();
        app.speller_rx = Some(rx);
        app.tick_speller();
        for word in ["Qwyrk", "Zorblat"] {
            assert_eq!(
                app.speller.as_ref().unwrap().is_correct(word),
                !delete,
                "{word}"
            );
        }
    }

    #[test]
    fn r13_teach_during_load() {
        if crate::ui_tests::shelf_home_exact("app::spelling_reload_tests::r13_teach_during_load") {
            during_load(false);
        }
    }

    #[test]
    fn r13_delete_during_load() {
        if crate::ui_tests::shelf_home_exact("app::spelling_reload_tests::r13_delete_during_load") {
            during_load(true);
        }
    }
}
