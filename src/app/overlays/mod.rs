//! The boxes that come up over the desk. Each module holds one overlay (or a
//! tight group of them): the keys it answers to and how it is drawn, side by
//! side. A child of `app`, so the key handlers work on the App's own state.

use super::*;
use crate::music::State as MusicState;
use crate::ui::{
    blend, centred, hint_line, hint_spans, key_style, pane_block, thousands, truncate, wrap_words,
};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph};

mod about;
pub(crate) mod bar;
mod cards;
mod command;
mod conflicts;
mod details;
mod find;
mod footnote_reader;
mod footnotes;
pub(crate) mod forget;
mod help;
pub(crate) mod import;
mod insert_picture;
mod kept;
mod kit;
mod line;
mod looks;
mod marks;
mod menu;
mod naming;
mod new_book;
pub(crate) mod new_format;
mod pages;
mod paper;
mod player;
mod progress;
mod readers;
mod reading;
mod recover;
mod session_list;
mod shelf;
mod source_view;
mod sources;
mod spelling;
mod versions;
mod welcome;
mod widgets;

pub use bar::BarHit;
#[cfg(test)]
pub(crate) use bar::BarRow;
pub(crate) use bar::bar_band;
pub use details::Field as DetailField;
pub use footnote_reader::Reader as FootnoteReader;
pub use footnotes::FootnoteRow;
#[cfg(test)]
pub(crate) use help::lay_out as help_lay_out;
#[cfg(test)]
pub(crate) use menu::about_row;
pub(in crate::app) use readers::HowMuch;
pub(in crate::app) use source_view::Source;
pub use sources::SourceDialog;
pub(super) use sources::catalogue_row;
#[cfg(all(test, target_os = "linux"))]
pub(crate) use sources::quote::AFTER_QUOTE_SOURCE_SAVE;

impl Overlay {
    /// Whether this box has somewhere for typed words to go. A
    /// paste only ever goes into one of those: pasted over a list, every
    /// letter would run as a key ("Tuesday" on the corkboard sends a scene
    /// to the Trash and answers yes).
    pub(super) fn takes_text(&self) -> bool {
        match self {
            Overlay::NewBook { .. }
            | Overlay::ExportWrosLibrary { .. }
            | Overlay::CopyPath { .. }
            | Overlay::Create { .. }
            | Overlay::Rename { .. }
            | Overlay::Marks { .. }
            | Overlay::Sprint { .. }
            | Overlay::Palette { .. }
            | Overlay::Find { .. }
            | Overlay::InsertPicture { .. }
            | Overlay::Author { .. }
            | Overlay::Ebook { .. }
            | Overlay::DeleteBook { .. }
            | Overlay::Forget(forget::Forget::Ask { .. })
            | Overlay::PinCategory { .. }
            | Overlay::ProductivityInput { .. }
            | Overlay::Deck(crate::app::wros::Page::KeyboardTest { .. }) => true,
            Overlay::Details { fields, sel, .. } => fields.get(*sel).is_some_and(details::typed_in),
            Overlay::Goals { sel, .. } => *sel != progress::START_FROM,
            Overlay::Look { sel, .. } => *sel == pages::KEYWORD,
            Overlay::Paperback { sel, .. } => pages::typed_on_paper(*sel),
            Overlay::PaperDetails { field, .. } => paper::typed_in(*field),
            Overlay::Custom { field, .. } => *field < crate::theme::ROLES.len(),
            Overlay::FindBook { confirm, .. } => !confirm,
            Overlay::Help { reading, .. } => !reading,
            Overlay::Cork { typing, .. } => typing.is_some(),
            Overlay::Player { typing, .. } => *typing,
            _ => false,
        }
    }
}

impl App {
    /// Whether the box that's up lies over the whole desk. What the corkboard
    /// asks (a name, a yes) does too, as the board did.
    pub(crate) fn box_over_the_desk(&self) -> bool {
        self.overlay.over_the_desk() || (self.cork_back.is_some() && self.overlay != Overlay::None)
    }

    pub fn overlay_takes_text(&self) -> bool {
        self.overlay.takes_text()
    }

    /// Paste into the box that's up. Its rows are one line each, so a line
    /// break in the middle becomes a space, and so does a tab: words that
    /// were apart stay apart.
    pub(crate) fn paste_overlay(&mut self, text: &str) {
        // Whichever row is picked, what's pasted is the project's name.
        if let Overlay::NewBook { sel, .. } = &mut self.overlay {
            *sel = 0;
        }
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        for c in text.trim_end_matches('\n').chars() {
            let c = if matches!(c, '\n' | '\t') { ' ' } else { c };
            if !self.overlay_takes_text() {
                break;
            }
            if !c.is_control() {
                self.on_overlay_key(Key::Char(c));
            }
        }
    }

    /// A key while an overlay is up goes to that overlay alone.
    pub fn on_overlay_key(&mut self, key: Key) {
        let was = std::mem::discriminant(&self.overlay);
        let shell_panel = self.deck.shell.external;
        self.route_overlay_key(key);
        // A different box starts with its caret at the end of its words.
        if std::mem::discriminant(&self.overlay) != was {
            self.caret = None;
            self.box_hits.get_mut().clear();
        }
        if shell_panel {
            self.return_to_settings();
        }
        if !matches!(self.overlay, Overlay::Create { .. } | Overlay::Help { .. }) {
            self.from_sheet = None;
        }
        // A card named, renamed or deleted from the corkboard: back to it.
        // (Help opened over one of those questions is still that question.)
        if self.cork_back.is_some()
            && !matches!(
                self.overlay,
                Overlay::Create { .. }
                    | Overlay::Rename { .. }
                    | Overlay::Confirm { .. }
                    | Overlay::Details { .. }
                    | Overlay::Help { .. }
            )
        {
            self.back_to_cork();
        }
    }

    fn route_overlay_key(&mut self, key: Key) {
        match self.overlay {
            Overlay::None => {}
            Overlay::Widget { kind, sel } => self.on_widget_key(kind, sel, key),
            Overlay::ProjectSources(_) => self.on_project_sources_key(key),
            Overlay::PaperDetails { .. } => self.on_paper_details_key(key),
            Overlay::Source => self.on_source_plain_key(key),
            Overlay::Deck(_) => self.on_deck_key(key),
            Overlay::Spark { .. } => self.on_spark_key(key),
            Overlay::Checks { .. } => self.on_checks_key(key),
            Overlay::Lexicon => self.on_lexicon_key(key),
            Overlay::ProseDashboard => self.on_prose_dashboard_key(key),
            Overlay::Continuity => self.on_continuity_key(key),
            Overlay::Milestones => self.on_milestones_key(key),
            Overlay::ReviewNotes => self.on_review_notes_key(key),
            Overlay::Productivity { .. } | Overlay::ProductivityInput { .. } => {
                self.on_productivity_key(key)
            }
            Overlay::Journal => self.on_journal_key(key),
            Overlay::Scratchpad | Overlay::Handoff => self.on_workflow_key(key),
            Overlay::Pins | Overlay::PinCategory { .. } => self.on_pin_key(key),
            Overlay::Marks { .. } => self.on_marks_key(key),
            Overlay::Footnotes { .. } => self.on_footnotes_key(key),
            Overlay::FootnoteReader(_) => self.on_footnote_reader_key(key),
            Overlay::Sprint { .. } => self.on_sprint_key(key),
            Overlay::Palette { .. } => self.on_palette_key(key),
            Overlay::Find { .. } => self.on_find_key(key),
            Overlay::FindBook { .. } => self.on_find_book_key(key),
            Overlay::Cork { .. } => self.on_cork_key(key),
            Overlay::SessionsOff => self.on_sessions_off_key(key),
            Overlay::Sessions { .. } => self.on_sessions_key(key),
            Overlay::SessionDiff { .. } => self.on_session_diff_key(key),
            Overlay::Export { .. } => self.on_export_key(key),
            Overlay::Look { .. } => self.on_look_key(key),
            Overlay::Paperback { .. } => self.on_paperback_key(key),
            Overlay::Ebook { .. } => self.on_ebook_key(key),
            Overlay::Author { .. } => self.on_author_key(key),
            Overlay::InsertPicture { .. } => self.on_insert_picture_key(key),
            Overlay::Spelling { .. } => self.on_spelling_key(key),
            Overlay::Names { .. } => self.on_names_key(key),
            Overlay::Recover { .. } => self.on_recover_key(key),
            Overlay::History { .. } => self.on_history_key(key),
            Overlay::Bar { .. } => self.on_bar_key(key),
            Overlay::NewBook { .. } => self.on_new_book_key(key),
            Overlay::Books { .. } => self.on_books_key(key),
            Overlay::Import(_) => self.on_import_key(key),
            Overlay::DeleteBook { .. } => self.on_delete_book_key(key),
            Overlay::Reading => self.on_reading_key(key),
            Overlay::Goals { .. } => self.on_goals_key(key),
            Overlay::Details { .. } => self.on_details_key(key),
            Overlay::Voices { .. } => self.on_voices_key(key),
            Overlay::Taught { .. } => self.on_taught_key(key),
            Overlay::Kept { .. } => self.on_kept_key(key),
            Overlay::NewFormat(_) => self.on_new_format_key(key),
            Overlay::Forget(_) => self.on_forget_key(key),
            Overlay::ExportCommonplace { .. } => self.on_export_commonplace_key(key),
            Overlay::ExportWrosLibrary { .. } => self.on_export_wros_library_key(key),
            Overlay::CopyPath { .. } => self.on_copy_path_key(key),
            Overlay::Progress => match key {
                Key::Char('g') => self.run_action(Action::Goals),
                Key::Esc | Key::Enter | Key::Char('q' | ' ') => self.overlay = Overlay::None,
                _ => {}
            },
            Overlay::Sources { .. } => self.on_sources_key(key),
            Overlay::Themes { .. } => self.on_themes_key(key),
            Overlay::Custom { .. } => self.on_custom_key(key),
            Overlay::Player { .. } => self.on_player_key(key),
            Overlay::Create { .. } => self.on_create_key(key),
            Overlay::Rename { .. } => self.on_rename_key(key),
            Overlay::Confirm { .. } => self.on_confirm_key(key),
            Overlay::Conflicts { .. } => self.on_conflicts_key(key),
            Overlay::Settle { .. } => self.on_settle_key(key),
            Overlay::Merge { .. } => self.on_merge_key(key),
            Overlay::Help { .. } => self.on_help_key(key),
            Overlay::About => self.on_about_key(key),
            Overlay::Welcome { .. } => self.on_welcome_key(key),
            Overlay::Donate => self.on_donate_key(key),
        }
    }
}

/// How a list answers the keys that move through it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Nav {
    /// j and k move too — not in a list you type a filter into.
    letters: bool,
    /// Past either end, go round to the other.
    wrap: bool,
    /// PgUp/PgDn move by ten and Home/End go to the ends — unless the
    /// overlay pages through something else with them.
    pages: bool,
}

/// An ordinary list.
pub(crate) const LIST: Nav = Nav {
    letters: true,
    wrap: false,
    pages: true,
};
/// A short menu that goes round.
pub(crate) const RING: Nav = Nav {
    letters: true,
    wrap: true,
    pages: false,
};
/// A list under a box you type into: letters are for typing.
pub(crate) const TYPED: Nav = Nav {
    letters: false,
    wrap: false,
    pages: true,
};
/// A list beside something PgUp/PgDn scroll.
pub(crate) const LINES: Nav = Nav {
    letters: true,
    wrap: false,
    pages: false,
};

/// Move `sel` through a list of `len` rows for ↑↓ — and j/k, PgUp/PgDn and
/// Home/End as `nav` allows. True if `key` was one of them, so the overlay
/// can stop there.
pub(crate) fn list_nav(key: Key, sel: &mut usize, len: usize, nav: Nav) -> bool {
    let step: isize = match key {
        Key::Down => 1,
        Key::Up => -1,
        Key::Char('j') if nav.letters => 1,
        Key::Char('k') if nav.letters => -1,
        Key::PageDown if nav.pages => 10,
        Key::PageUp if nav.pages => -10,
        Key::Home if nav.pages => {
            *sel = 0;
            return true;
        }
        Key::End if nav.pages => {
            *sel = len.saturating_sub(1);
            return true;
        }
        _ => return false,
    };
    if len == 0 {
        *sel = 0;
    } else if nav.wrap {
        *sel = (*sel as isize + step).rem_euclid(len as isize) as usize;
    } else {
        *sel = (*sel as isize + step).clamp(0, len as isize - 1) as usize;
    }
    true
}

impl Overlay {
    /// Does it belong to the whole desk? Then it opens over all of it, and not
    /// inside the view with the keyboard, which may be narrow.
    fn over_the_desk(&self) -> bool {
        // A quote is taken from the page behind it, so that box stays with the page.
        matches!(self, Self::ProjectSources(dialog) if !dialog.is_quote())
            || matches!(
                self,
                Self::Bar { open: true, .. }
                    | Self::Widget { .. }
                    | Self::Palette { .. }
                    | Self::Player { .. }
                    | Self::Cork { .. }
                    | Self::Progress
                    | Self::Goals { .. }
                    | Self::Details { .. }
                    | Self::SessionsOff
                    | Self::Sessions { .. }
                    | Self::SessionDiff { .. }
                    | Self::Export { .. }
                    | Self::NewBook { .. }
                    | Self::Welcome { .. }
                    | Self::Look { .. }
                    | Self::Paperback { .. }
                    | Self::Ebook { .. }
                    | Self::Author { .. }
                    | Self::InsertPicture { .. }
                    | Self::PaperDetails { .. }
            )
    }

    /// The row that's picked in the box that's up, for a click on another.
    pub(super) fn row_mut(&mut self) -> Option<&mut usize> {
        match self {
            // The scenes of one session lie over the list of sessions.
            Self::Sessions {
                changes: Some((_, _, sel)),
                ..
            } => Some(sel),
            Self::Welcome { sel }
            | Self::Cork { sel, .. }
            | Self::Goals { sel, .. }
            | Self::Details { sel, .. }
            | Self::Export { sel, .. }
            | Self::NewBook { sel, .. }
            | Self::Look { sel, .. }
            | Self::Paperback { sel, .. }
            | Self::Ebook { sel, .. }
            | Self::Author { sel, .. }
            | Self::InsertPicture { sel, .. }
            | Self::PaperDetails { field: sel, .. }
            | Self::Sessions { sel, .. } => Some(sel),
            _ => None,
        }
    }

    /// One that a click anywhere else closes.
    #[cfg(target_os = "linux")]
    pub(crate) fn is_menu(&self) -> bool {
        matches!(self, Self::Bar { .. } | Self::Widget { .. })
    }
}

/// Draw whichever overlay is up, over the desk.
pub fn draw(f: &mut Frame, app: &App, area: Rect, info: Rect, t: &Theme) {
    // A view that is a box draws itself this way too, and leaves the clicks of
    // the box over it alone.
    if app.overlay != Overlay::None && !app.draws_a_view() {
        app.box_hits.borrow_mut().clear();
    }
    match &app.overlay {
        Overlay::None => {}
        Overlay::Widget { kind, sel } => widgets::draw(f, app, area, info, *kind, *sel, t),
        Overlay::Deck(_) => super::wros::draw(f, app, area, t),
        Overlay::Spark { .. } => super::spark::draw(f, app, area, t),
        Overlay::Checks { .. } => super::checks::draw(f, app, area, t),
        Overlay::Lexicon => super::lexicon::draw(f, app, area, t),
        Overlay::ProseDashboard => super::prose_dashboard::draw(f, app, area, t),
        Overlay::Continuity => super::continuity::draw(f, app, area, t),
        Overlay::Milestones => super::milestones::draw(f, app, area, t),
        Overlay::ReviewNotes => super::review_notes::draw(f, app, area, t),
        Overlay::Productivity { .. } | Overlay::ProductivityInput { .. } => {
            super::productivity::draw(f, app, area, t)
        }
        Overlay::Journal => super::journal::draw(f, app, area, t),
        Overlay::Scratchpad | Overlay::Handoff => super::workflow::draw(f, app, area, t),
        Overlay::Pins | Overlay::PinCategory { .. } => super::pins::draw_board(f, app, area, t),
        Overlay::Marks { query, sel, rows } => marks::draw_marks(f, area, query, *sel, rows, t),
        Overlay::Footnotes { .. } => footnotes::draw_footnotes(f, app, area, t),
        Overlay::FootnoteReader(_) => footnote_reader::draw(f, app, area, t),
        Overlay::Source => source_view::draw(f, app, area, t),
        Overlay::Sprint {
            words,
            minutes,
            on_minutes,
            ..
        } => marks::draw_sprint(f, area, words, minutes, *on_minutes, t),
        Overlay::Palette { .. } => command::draw_palette(f, app, area, t),
        Overlay::Find { .. } => find::draw_find(f, app, area, t),
        Overlay::FindBook { .. } => find::draw_find_book(f, app, area, t),
        Overlay::SessionsOff => session_list::draw_sessions_off(f, app, area, t),
        Overlay::Sessions { .. } => session_list::draw_sessions(f, app, area, t),
        Overlay::SessionDiff { .. } => session_list::draw_session_diff(f, app, area, t),
        Overlay::Export { .. } => readers::draw_export(f, app, area, t),
        Overlay::Look { .. } => pages::draw_look(f, app, area, t),
        Overlay::Paperback { .. } => pages::draw_paperback(f, app, area, t),
        Overlay::Ebook { .. } => pages::draw_ebook(f, app, area, t),
        Overlay::Author { .. } => pages::draw_author(f, app, area, t),
        Overlay::InsertPicture { .. } => insert_picture::draw(f, app, area, t),
        Overlay::Spelling { .. } => spelling::draw_spelling(f, app, area, t),
        Overlay::Cork { .. } => cards::draw_cork(f, app, area, t),
        Overlay::Names { .. } => spelling::draw_names(f, app, area, t),
        Overlay::Recover { .. } => recover::draw_recover(f, app, area, t),
        Overlay::History { .. } => versions::draw_history(f, app, area, t),
        Overlay::Bar { .. } => bar::draw_dropdowns(f, app, area, t),
        Overlay::NewBook { .. } => new_book::draw_new_book(f, app, area, t),
        Overlay::ProjectSources(dialog) => sources::draw(f, dialog, area, t),
        Overlay::PaperDetails { .. } => paper::draw_paper_details(f, app, area, t),
        Overlay::Books { .. } => shelf::draw_books(f, app, area, t),
        Overlay::Import(_) => import::draw(f, app, area, t),
        Overlay::DeleteBook { .. } => shelf::draw_delete_book(f, app, area, t),
        Overlay::Progress => progress::draw_progress(f, app, area, t),
        Overlay::Reading => reading::draw_reading(f, app, area, t),
        Overlay::Goals { .. } => progress::draw_goals(f, app, area, t),
        Overlay::Details { .. } => details::draw_details(f, app, area, t),
        Overlay::Voices { .. } => reading::draw_voices(f, app, area, t),
        Overlay::Taught { .. } => spelling::draw_taught(f, app, area, t),
        Overlay::Kept { .. } => kept::draw_kept(f, app, area, t),
        Overlay::NewFormat(_) => new_format::draw_new_format(f, app, area, t),
        Overlay::Forget(_) => forget::draw_forget(f, app, area, t),
        Overlay::ExportCommonplace { .. } => draw_export_commonplace(f, app, area, t),
        Overlay::ExportWrosLibrary { .. } => {
            crate::app::outline::draw_export_wros_library(f, app, area, t)
        }
        Overlay::CopyPath { .. } => shelf::draw_copy_path(f, app, area, t),
        Overlay::Player { .. } => player::draw_player(f, app, area, t),
        Overlay::Create { .. } => naming::draw_create(f, app, area, t),
        Overlay::Rename { .. } => naming::draw_rename(f, app, area, t),
        Overlay::Confirm { .. } => naming::draw_confirm(f, app, area, t),
        Overlay::Conflicts { .. } => conflicts::draw_conflicts(f, app, area, t),
        Overlay::Settle { .. } => conflicts::draw_settle(f, app, area, t),
        Overlay::Merge { .. } => conflicts::draw_merge(f, app, area, t),
        Overlay::Sources { .. } => looks::draw_sources(f, app, area, t),
        Overlay::Themes { .. } => looks::draw_themes(f, app, area, t),
        Overlay::Custom { .. } => looks::draw_custom(f, app, area, t),
        Overlay::Help { .. } => help::draw_help(f, app, area, t),
        Overlay::About => about::draw_about(f, app, area, t),
        Overlay::Welcome { sel } => welcome::draw_welcome(f, app, *sel, area, t),
        Overlay::Donate => about::draw_donate(f, app, area, t),
    }
}

const EXPORT_COMMONPLACE_CHOICES: [(&str, &str); 2] = [
    ("Markdown files", "readable folder of notes and pages"),
    ("WrOS library bundle", "portable copy of Commonplace"),
];

impl App {
    pub(crate) fn open_export_commonplace(&mut self) {
        self.overlay = Overlay::ExportCommonplace { sel: 0 };
    }

    fn on_export_commonplace_key(&mut self, key: Key) {
        let Overlay::ExportCommonplace { sel } = &mut self.overlay else {
            return;
        };
        if list_nav(key, sel, EXPORT_COMMONPLACE_CHOICES.len(), RING) {
            return;
        }
        match key {
            Key::Enter | Key::Char(' ') => {
                let chosen = *sel;
                self.overlay = Overlay::None;
                match chosen {
                    0 => self.open_brain_markdown_export(),
                    _ => self.open_export_wros_library(),
                }
            }
            Key::Esc => self.overlay = Overlay::None,
            _ => {}
        }
    }
}

fn draw_export_commonplace(f: &mut Frame, app: &App, area: Rect, t: &Theme) {
    let Overlay::ExportCommonplace { sel } = &app.overlay else {
        return;
    };
    let box_area = centred(area, 62, EXPORT_COMMONPLACE_CHOICES.len() as u16 + 5);
    f.render_widget(Clear, box_area);
    let block = pane_block("EXPORT COMMONPLACE", true, t);
    let inner = block.inner(box_area);
    f.render_widget(block, box_area);

    let mut lines: Vec<Line> = EXPORT_COMMONPLACE_CHOICES
        .iter()
        .enumerate()
        .map(|(i, (label, note))| {
            let on = i == *sel;
            Line::from(vec![
                Span::styled(
                    if on { " ● " } else { " • " },
                    Style::default().fg(if on { t.accent } else { t.dim }),
                ),
                Span::styled(
                    format!("{label:<21}"),
                    Style::default().fg(if on { t.accent } else { t.text }),
                ),
                Span::styled(*note, Style::default().fg(t.dim)),
            ])
            .style(if on {
                Style::default().bg(t.sel)
            } else {
                Style::default()
            })
        })
        .collect();
    lines.push(Line::from(""));
    lines.push(hint_line(" ↑↓ move   ↵ choose   esc close", t));
    f.render_widget(Paragraph::new(lines), inner);
}

/// "Today 9:14 pm", "Yesterday 6:02 pm", "Tue 16 Sep 9:14 pm".
fn when_label(dt: chrono::DateTime<chrono::Local>) -> String {
    let today = chrono::Local::now().date_naive();
    let clock = dt.format("%-I:%M %P").to_string();
    let day = dt.date_naive();
    if day == today {
        format!("Today {clock}")
    } else if Some(day) == today.pred_opt() {
        format!("Yesterday {clock}")
    } else {
        format!("{} {clock}", dt.format("%a %-d %b"))
    }
}

/// Lay a word diff out as wrapped lines. Returns the lines and the index of
/// the first line with a change, so the view can open where it matters.
pub(super) fn diff_lines(
    pieces: &[grimoire_core::history::Piece],
    width: usize,
    t: &Theme,
) -> (Vec<Line<'static>>, usize) {
    use grimoire_core::history::Piece;

    struct Wrap {
        width: usize,
        lines: Vec<Line<'static>>,
        cur: Vec<Span<'static>>,
        used: usize,
        changed: bool,
        first_change: Option<usize>,
    }
    impl Wrap {
        fn end_line(&mut self) {
            if self.changed && self.first_change.is_none() {
                self.first_change = Some(self.lines.len());
            }
            self.lines.push(Line::from(std::mem::take(&mut self.cur)));
            self.used = 0;
            self.changed = false;
        }
        fn push(&mut self, token: &str, style: Style, changed: bool) {
            let w = token.chars().count();
            let space = token.chars().all(char::is_whitespace);
            if self.used + w > self.width && self.used > 0 {
                self.end_line();
                if space {
                    return;
                }
            }
            self.cur.push(Span::styled(token.to_string(), style));
            self.used += w;
            self.changed |= changed;
        }
    }

    let mut wrap = Wrap {
        width: width.max(10),
        lines: Vec::new(),
        cur: Vec::new(),
        used: 0,
        changed: false,
        first_change: None,
    };
    let plain = Style::default().fg(t.text);
    let gone = Style::default()
        .fg(t.warn)
        .add_modifier(Modifier::CROSSED_OUT);
    let new = Style::default()
        .fg(t.accent)
        .add_modifier(Modifier::UNDERLINED);

    for p in pieces {
        let (text, style, changed) = match p {
            Piece::Same(s) => (s.as_str(), plain, false),
            Piece::Removed(s) => (s.as_str(), gone, true),
            Piece::Added(s) => (s.as_str(), new, true),
        };
        let mut token = String::new();
        for ch in text.chars() {
            if ch == '\n' {
                if !token.is_empty() {
                    wrap.push(&token, style, changed);
                    token.clear();
                }
                wrap.changed |= changed;
                wrap.end_line();
                continue;
            }
            let boundary = token
                .chars()
                .last()
                .is_some_and(|c| c.is_whitespace() != ch.is_whitespace());
            if boundary {
                wrap.push(&token, style, changed);
                token.clear();
            }
            token.push(ch);
        }
        if !token.is_empty() {
            wrap.push(&token, style, changed);
        }
    }
    if !wrap.cur.is_empty() {
        wrap.end_line();
    }
    let first = wrap.first_change.unwrap_or(0);
    (wrap.lines, first)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn moved(key: Key, from: usize, len: usize, nav: Nav) -> Option<usize> {
        let mut sel = from;
        list_nav(key, &mut sel, len, nav).then_some(sel)
    }

    #[test]
    fn a_list_stops_at_its_ends_and_a_ring_goes_round() {
        assert_eq!(moved(Key::Down, 4, 5, LIST), Some(4));
        assert_eq!(moved(Key::Up, 0, 5, LIST), Some(0));
        assert_eq!(moved(Key::Down, 4, 5, RING), Some(0));
        assert_eq!(moved(Key::Up, 0, 5, RING), Some(4));
    }

    #[test]
    fn letters_move_only_where_nothing_is_typed() {
        assert_eq!(moved(Key::Char('j'), 1, 5, LIST), Some(2));
        assert_eq!(moved(Key::Char('k'), 1, 5, LIST), Some(0));
        assert_eq!(moved(Key::Char('j'), 1, 5, TYPED), None);
        assert_eq!(moved(Key::Down, 1, 5, TYPED), Some(2));
    }

    #[test]
    fn pages_and_ends_unless_the_overlay_pages_something_else() {
        assert_eq!(moved(Key::PageDown, 3, 40, LIST), Some(13));
        assert_eq!(moved(Key::PageDown, 35, 40, LIST), Some(39));
        assert_eq!(moved(Key::PageUp, 3, 40, LIST), Some(0));
        assert_eq!(moved(Key::End, 3, 40, LIST), Some(39));
        assert_eq!(moved(Key::Home, 30, 40, LIST), Some(0));
        assert_eq!(moved(Key::PageDown, 3, 40, LINES), None);
        assert_eq!(moved(Key::End, 3, 40, LINES), None);
    }

    #[test]
    fn an_empty_list_or_a_selection_past_the_end_lands_in_range() {
        assert_eq!(moved(Key::Down, 0, 0, LIST), Some(0));
        assert_eq!(moved(Key::Down, 0, 0, RING), Some(0));
        assert_eq!(moved(Key::Up, 9, 3, TYPED), Some(2));
    }
}
