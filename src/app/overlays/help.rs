//! The help browser: the topics on the left, the one you're reading on the
//! right. Typing searches every topic; a narrow window shows the list, then
//! the article on its own.

use super::*;
use crate::app::outline::DeskView;
use crate::help::{self, Mark, Run};

/// Below this many columns inside the box, the list and the article take
/// turns instead of sitting side by side.
const SIDE_BY_SIDE: u16 = 70;
/// The topic list's width, border included.
const LIST_W: u16 = 30;

impl App {
    /// Open the help on `topic` (an id from [`help::TOPICS`]), or on the
    /// topic for wherever you are. Whatever box was up comes back when the
    /// help closes.
    pub fn open_help(&mut self, topic: Option<&str>) {
        if self.help_view_shows(topic) {
            return;
        }
        let id = topic.unwrap_or_else(|| self.help_context());
        let back = match std::mem::replace(&mut self.overlay, Overlay::None) {
            Overlay::None | Overlay::Palette { .. } => None,
            Overlay::Help { back, .. } => back,
            other => Some(Box::new(other)),
        };
        self.help_fit.set(HelpFit::default());
        self.overlay = Overlay::Help {
            query: String::new(),
            sel: help::index(id),
            reading: topic.is_some(),
            scroll: 0,
            back,
        };
    }

    /// The topic that explains where you are.
    pub fn help_context(&self) -> &'static str {
        match &self.overlay {
            Overlay::Deck(_) | Overlay::Widget { .. } => "wros",
            Overlay::Spark { .. } => "story-spark",
            Overlay::Checks { .. } => "writing-checks",
            Overlay::Lexicon => "lexicon",
            Overlay::ProseDashboard => "prose-dashboard",
            Overlay::Continuity | Overlay::Milestones => "continuity",
            Overlay::ReviewNotes => "review-notes",
            Overlay::Productivity { .. } | Overlay::ProductivityInput { .. } => "productivity",
            Overlay::Journal => "journal",
            Overlay::Scratchpad => "scratchpad",
            Overlay::Handoff => "handoff",
            // In the menu, the topic for the highlighted row.
            #[cfg(target_os = "linux")]
            Overlay::Bar { .. }
                if self.pdf_book_open()
                    && self
                        .bar_highlight()
                        .is_some_and(|row| row.action == Action::QuoteIntoDraft) =>
            {
                "read-a-pdf"
            }
            Overlay::Bar { .. } => self
                .bar_description()
                .map_or("getting-started", |(_, topic)| topic),
            #[cfg(target_os = "linux")]
            Overlay::Import(_) if self.reviewing_drops() => "read-a-pdf",
            Overlay::Import(_) if self.importing_epub() => "read-an-epub",
            Overlay::Import(_) if self.importing_media() => "read-a-pdf",
            #[cfg(target_os = "linux")]
            Overlay::ProjectSources(dialog) if dialog.is_pdf_quote() => "read-a-pdf",
            Overlay::ProjectSources(dialog) if dialog.is_quote() => "read-an-epub",
            #[cfg(target_os = "linux")]
            Overlay::None
                if self.desk_view == crate::app::outline::DeskView::Read
                    && self.pdf_read_help() =>
            {
                "read-a-pdf"
            }
            #[cfg(target_os = "linux")]
            Overlay::None
                if self.desk_view == crate::app::outline::DeskView::Read
                    && self.epub_read_help() =>
            {
                "read-an-epub"
            }
            // An open Commonplace Markdown export prompt opens Outline notes help.
            Overlay::None if self.commonplace.markdown_export_modal_open() => "outline-notes",
            // An open EPUB note edit form on Outline opens EPUB help.
            #[cfg(target_os = "linux")]
            Overlay::None
                if self.outline_actions_available() && self.commonplace.epub_edit_open() =>
            {
                "read-an-epub"
            }
            // A connections, schema or query panel has its own topic.
            Overlay::None if self.outline_panel_open() => "outline-connections",
            // The Outline and Study share the Outline notes topic.
            Overlay::None
                if self.outline_actions_available()
                    || self.desk_view == crate::app::outline::DeskView::Study =>
            {
                "outline-notes"
            }
            Overlay::ExportCommonplace { .. } | Overlay::ExportWrosLibrary { .. } => {
                "outline-notes"
            }
            Overlay::NewBook { .. }
            | Overlay::Books { .. }
            | Overlay::Import(_)
            | Overlay::Kept { .. }
            | Overlay::NewFormat(_)
            | Overlay::CopyPath { .. }
            | Overlay::DeleteBook { .. } => "books",
            Overlay::Themes { .. } | Overlay::Custom { .. } => "themes",
            Overlay::Sources { .. } | Overlay::Player { .. } => "music",
            Overlay::Export { .. }
            | Overlay::Look { .. }
            | Overlay::Author { .. }
            | Overlay::ProjectSources(_)
            | Overlay::PaperDetails { .. } => "compile",
            Overlay::Paperback { .. } | Overlay::Ebook { .. } => "paperback",
            Overlay::Conflicts { .. } | Overlay::Settle { .. } | Overlay::Merge { .. } => "sync",
            Overlay::Cork { .. } => "corkboard",
            Overlay::History { .. } | Overlay::Recover { .. } | Overlay::Forget(_) => "history",
            Overlay::Pins | Overlay::PinCategory { .. } => "pins",
            Overlay::Marks { .. } => "notes",
            Overlay::Footnotes { .. } | Overlay::FootnoteReader(_) => "notes",
            Overlay::Source | Overlay::InsertPicture { .. } => "writing",
            Overlay::Sprint { .. } | Overlay::Progress | Overlay::Goals { .. } => "sprints",
            Overlay::Reading | Overlay::Voices { .. } => "revision",
            Overlay::Details { .. } => "outline",
            Overlay::Spelling { .. } | Overlay::Taught { .. } => "spelling",
            Overlay::Names { .. } => "notebook",
            Overlay::SessionsOff | Overlay::Sessions { .. } | Overlay::SessionDiff { .. } => {
                "sessions"
            }
            Overlay::Find { .. } | Overlay::FindBook { .. } => "find",
            Overlay::Create { .. } | Overlay::Rename { .. } | Overlay::Confirm { .. } => "outline",
            Overlay::Welcome { .. }
            | Overlay::Help { .. }
            | Overlay::Palette { .. }
            | Overlay::About
            | Overlay::Donate => "getting-started",
            Overlay::None if self.desk_view.is_box() => match self.desk_view {
                DeskView::Music => "music",
                DeskView::Pins => "pins",
                DeskView::Tutorial => "wros",
                _ => "getting-started",
            },
            Overlay::None => match self.focus {
                Focus::Tree => "outline",
                Focus::Editor if self.focus_mode => "focus",
                Focus::Editor => "writing",
                Focus::Secondary => "wros",
                Focus::Pins => "pins",
                Focus::Codex => "notebook",
                Focus::Beside => "beside",
                Focus::Clearing => match self.pane_mode {
                    crate::scene::Mode::Pomodoro => "pomodoro",
                    crate::scene::Mode::Visualizer => "visualizer",
                    crate::scene::Mode::Music => "music",
                },
            },
        }
    }

    /// Whether `?` means help in the box that's up: not where it would be
    /// typed into something.
    pub fn question_opens_help(&self) -> bool {
        match &self.overlay {
            Overlay::ProjectSources(_) | Overlay::PaperDetails { .. } => false,
            Overlay::Continuity => !self.continuity.typing(),
            Overlay::Milestones => !self.milestones.typing(),
            Overlay::ReviewNotes => !self.review_notes.typing(),
            Overlay::ProseDashboard => {
                self.prose_dashboard.page != super::super::prose_dashboard::Page::VoiceName
            }
            Overlay::None => !self.focus.is_editor(),
            Overlay::Deck(super::super::wros::Page::KeyboardTest { .. }) => false,
            Overlay::Deck(super::super::wros::Page::Settings)
                if matches!(
                    self.deck.shell.nav.current(),
                    super::super::shell::Route::MusicServerForm
                        | super::super::shell::Route::ChangePassword
                        | super::super::shell::Route::WifiConnect
                        | super::super::shell::Route::BackupForm
                        | super::super::shell::Route::UpdateBundleForm
                        | super::super::shell::Route::ManualClock
                        | super::super::shell::Route::KeyboardWizard
                        | super::super::shell::Route::Timezones
                ) =>
            {
                false
            }
            Overlay::Palette { .. }
            | Overlay::PinCategory { .. }
            | Overlay::Marks { .. }
            | Overlay::Find { .. }
            | Overlay::FindBook { .. }
            | Overlay::Create { .. }
            | Overlay::Rename { .. }
            | Overlay::Sprint { .. }
            | Overlay::Author { .. }
            | Overlay::InsertPicture { .. }
            | Overlay::Ebook { .. }
            | Overlay::ExportWrosLibrary { .. }
            | Overlay::NewBook { .. }
            | Overlay::Goals { .. }
            | Overlay::Details { .. }
            | Overlay::Forget(super::forget::Forget::Ask { .. })
            | Overlay::Help { .. } => false,
            Overlay::Spelling { inline, .. } => !*inline,
            Overlay::Look { sel, .. } => *sel != super::pages::KEYWORD,
            Overlay::Paperback { sel, .. } => !super::pages::typed_on_paper(*sel),
            Overlay::Cork { typing, .. } => typing.is_none(),
            Overlay::Player { typing, .. } => !*typing,
            _ => true,
        }
    }

    /// The wheel over the help reads on through the article. True if the
    /// help is up.
    pub fn help_wheel(&mut self, down: bool, step: usize) -> bool {
        let max = self.help_fit.get().max;
        let Overlay::Help { scroll, .. } = &mut self.overlay else {
            return false;
        };
        *scroll = if down {
            (*scroll + step).min(max)
        } else {
            scroll.saturating_sub(step)
        };
        true
    }

    /// The box that's up, or the one the help will lead back to. For what
    /// happens in a box while the writer reads.
    pub(super) fn box_behind_help(&mut self) -> &mut Overlay {
        match &mut self.overlay {
            Overlay::Help {
                back: Some(back), ..
            } => back,
            up => up,
        }
    }

    fn close_help(&mut self) {
        let back = match std::mem::replace(&mut self.overlay, Overlay::None) {
            Overlay::Help { back, .. } => back,
            _ => None,
        };
        if let Some(b) = back {
            self.overlay = *b;
        }
    }

    pub(super) fn on_help_key(&mut self, key: Key) {
        let fit = self.help_fit.get();
        let Overlay::Help {
            query,
            sel,
            reading,
            scroll,
            ..
        } = &mut self.overlay
        else {
            return;
        };
        // The article scrolls from the list too, where it's beside it.
        if (*reading || fit.wide) && scrolled(key, scroll, fit, *reading) {
            return;
        }
        if *reading {
            match key {
                Key::Left | Key::Tab | Key::BackTab | Key::Char('h') => *reading = false,
                // Beside the topics, Esc is the list's Esc; on its own, the
                // article steps back to them first.
                Key::Esc if !fit.wide => *reading = false,
                Key::Esc if !query.is_empty() => query.clear(),
                Key::Esc | Key::F(1) => self.close_help(),
                // Anything else typed starts a search.
                Key::Char(c) if !c.is_control() => {
                    *reading = false;
                    query.push(c);
                    refind(query, sel, scroll);
                }
                Key::Backspace if !query.is_empty() => {
                    *reading = false;
                    query.pop();
                    refind(query, sel, scroll);
                }
                _ => {}
            }
            return;
        }
        // The list: `sel` is a topic index; ↑↓ move it through what's found.
        let found = help::search(query);
        let mut at = found.iter().position(|&i| i == *sel).unwrap_or(0);
        let nav = if fit.wide { ARROWS } else { TYPED };
        if list_nav(key, &mut at, found.len(), nav) {
            if let Some(&i) = found.get(at)
                && i != *sel
            {
                *sel = i;
                *scroll = 0;
            }
            return;
        }
        match key {
            Key::Enter | Key::Right | Key::Tab if !found.is_empty() => {
                if !found.contains(sel) {
                    *sel = found[0];
                    *scroll = 0;
                }
                *reading = true;
            }
            Key::Char(c) if !c.is_control() => {
                query.push(c);
                refind(query, sel, scroll);
            }
            Key::Backspace => {
                query.pop();
                refind(query, sel, scroll);
            }
            Key::Esc if !query.is_empty() => {
                query.clear();
                refind(query, sel, scroll);
            }
            Key::Esc | Key::F(1) => self.close_help(),
            _ => {}
        }
    }
}

/// Only the arrows move through the topics: letters are for the search,
/// and the page keys scroll the article beside them.
const ARROWS: Nav = Nav {
    letters: false,
    wrap: false,
    pages: false,
};

/// The search changed: keep the topic if it's still found, or go to the
/// best match.
fn refind(query: &str, sel: &mut usize, scroll: &mut usize) {
    let found = help::search(query);
    if !found.contains(sel)
        && let Some(&first) = found.first()
    {
        *sel = first;
        *scroll = 0;
    }
}

/// Scroll the article for `key`; true if it was a scrolling key. j, k and
/// Space only scroll inside the article — in the list they're typed.
fn scrolled(key: Key, scroll: &mut usize, fit: HelpFit, reading: bool) -> bool {
    let page = fit.page.max(1);
    let to = match key {
        Key::Down | Key::Char('j') if reading => *scroll + 1,
        Key::Up | Key::Char('k') if reading => scroll.saturating_sub(1),
        Key::Char(' ') if reading => *scroll + page,
        Key::PageDown => *scroll + page,
        Key::PageUp => scroll.saturating_sub(page),
        Key::Home => 0,
        Key::End => fit.max,
        _ => return false,
    };
    *scroll = to.min(fit.max);
    true
}

pub(super) fn draw_help(f: &mut Frame, app: &App, area: Rect, t: &Theme) {
    let Overlay::Help {
        query,
        sel,
        reading,
        scroll,
        ..
    } = &app.overlay
    else {
        return;
    };
    let w = area.width.saturating_sub(4).min(118);
    let h = area.height.saturating_sub(2);
    let box_area = app.box_place(area, w, h);
    f.render_widget(Clear, box_area);
    let block = pane_block("HELP", true, t);
    let inner = block.inner(box_area);
    f.render_widget(block, box_area);
    if inner.height < 3 || inner.width < 10 {
        return;
    }
    let [body, foot] = Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).areas(inner);
    let found = help::search(query);
    let wide = inner.width >= SIDE_BY_SIDE;
    app.help_fit.set(HelpFit {
        wide,
        ..app.help_fit.get()
    });

    let (list_area, article_area) = if wide {
        let [l, a] =
            Layout::horizontal([Constraint::Length(LIST_W), Constraint::Min(10)]).areas(body);
        (Some(l), Some(a))
    } else if *reading {
        (None, Some(body))
    } else {
        (Some(body), None)
    };

    if let Some(l) = list_area {
        draw_topics(f, l, query, *sel, &found, !*reading, wide, t);
    }
    if let Some(a) = article_area {
        let topic = if found.contains(sel) || query.is_empty() {
            Some(*sel)
        } else {
            found.first().copied()
        };
        match topic {
            Some(i) => draw_article(f, app, a, i, *scroll, wide, t),
            None => f.render_widget(
                Paragraph::new(Line::from(Span::styled(
                    "  nothing in the help mentions that",
                    Style::default().fg(t.dim),
                ))),
                a,
            ),
        }
    }

    // The footer: the keys for where you are, and whether there's more of
    // the article below.
    let hint = match (*reading, query.is_empty(), wide) {
        (true, _, true) => " ↑↓ PgDn scroll  ← topics  type to search  esc close",
        (true, _, false) => " ↑↓ PgDn scroll  ← topics  esc back",
        (false, true, true) => " ↑↓ topic  ↵ read  PgDn scroll  type to search  esc close",
        (false, true, false) => " ↑↓ topic  ↵ read  type to search  esc close",
        (false, false, _) => " ↑↓ topic  ↵ read  esc clear the search",
    };
    let mut spans = hint_spans(hint, t);
    let fit = app.help_fit.get();
    if article_area.is_some() && *scroll < fit.max {
        let used: usize = spans.iter().map(|s| s.width()).sum();
        let more = "↓ more ";
        let gap = (foot.width as usize).saturating_sub(used + more.chars().count());
        if gap > 0 {
            spans.push(Span::raw(" ".repeat(gap)));
            spans.push(Span::styled(more, Style::default().fg(t.accent)));
        }
    }
    f.render_widget(Paragraph::new(Line::from(spans)), foot);
}

#[allow(clippy::too_many_arguments)]
fn draw_topics(
    f: &mut Frame,
    area: Rect,
    query: &str,
    sel: usize,
    found: &[usize],
    focused: bool,
    wide: bool,
    t: &Theme,
) {
    let mut block = Block::default();
    if wide {
        block = block
            .borders(Borders::RIGHT)
            .border_style(Style::default().fg(t.border));
    }
    let inner = block.inner(area);
    f.render_widget(block, area);
    let width = inner.width as usize;
    let mut lines = vec![
        Line::from(vec![
            Span::styled(" search ", Style::default().fg(t.dim)),
            Span::styled(
                truncate(query, width.saturating_sub(10)),
                Style::default().fg(t.text),
            ),
            Span::styled(
                if focused { "▏" } else { "" },
                Style::default().fg(t.accent),
            ),
        ]),
        Line::from(""),
    ];
    let room = (inner.height as usize).saturating_sub(lines.len());
    let at = found.iter().position(|&i| i == sel).unwrap_or(0);
    let start = (at + 1).saturating_sub(room);
    for &i in found.iter().skip(start).take(room) {
        let on = i == sel;
        let style = if on {
            Style::default()
                .fg(t.accent)
                .bg(t.sel)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(t.text)
        };
        let marker = if on { " ▸ " } else { "   " };
        // The chosen row is lit the whole width of the list.
        let name = truncate(help::TOPICS[i].name, width.saturating_sub(3));
        let pad = width.saturating_sub(3 + name.chars().count());
        lines.push(Line::from(vec![
            Span::styled(marker, style),
            Span::styled(format!("{name}{}", " ".repeat(pad)), style),
        ]));
    }
    if found.is_empty() {
        lines.push(Line::from(Span::styled(
            "   no topic matches",
            Style::default().fg(t.dim),
        )));
    }
    f.render_widget(Paragraph::new(lines), inner);
}

#[allow(clippy::too_many_arguments)]
fn draw_article(
    f: &mut Frame,
    app: &App,
    area: Rect,
    topic: usize,
    scroll: usize,
    wide: bool,
    t: &Theme,
) {
    // A margin either side, so the words don't touch the rules.
    let pad = if wide { 2 } else { 1 };
    let inner = Rect {
        x: area.x + pad,
        y: area.y,
        width: area.width.saturating_sub(pad * 2),
        height: area.height,
    };
    let mut lines = Vec::new();
    if !wide {
        lines.push(Line::from(Span::styled(
            "← topics",
            Style::default().fg(t.dim),
        )));
    }
    lines.extend(lay_out(help::TOPICS[topic].body, inner.width as usize, t));
    let height = inner.height as usize;
    let max = lines.len().saturating_sub(height);
    app.help_fit.set(HelpFit {
        max,
        page: height.saturating_sub(2),
        wide,
    });
    let scroll = scroll.min(max);
    let shown: Vec<Line> = lines.into_iter().skip(scroll).take(height).collect();
    f.render_widget(Paragraph::new(shown), inner);
}

/// An article as lines `width` columns wide.
pub(crate) fn lay_out(body: &str, width: usize, t: &Theme) -> Vec<Line<'static>> {
    let width = width.max(12);
    // A table's head ("Key | Does") says nothing the rows don't.
    let blocks: Vec<help::Block> = help::parse(body)
        .into_iter()
        .filter(|b| !matches!(b, help::Block::Row { head: true, .. }))
        .collect();
    // A table's first column is as wide as its widest key, up to a third.
    let key_w = blocks
        .iter()
        .filter_map(|b| match b {
            help::Block::Row { key, .. } => Some(runs_width(key)),
            _ => None,
        })
        .max()
        .unwrap_or(0)
        .min(width / 3)
        + 2;
    let text = Style::default().fg(t.text);
    let mut out: Vec<Line<'static>> = Vec::new();
    for (n, b) in blocks.iter().enumerate() {
        // A blank line between blocks, but not between a table's rows or a
        // list's bullets.
        let same = n > 0
            && matches!(
                (&blocks[n - 1], b),
                (help::Block::Row { .. }, help::Block::Row { .. })
                    | (help::Block::Bullet(_), help::Block::Bullet(_))
            );
        if n > 0 && !same {
            out.push(Line::from(""));
        }
        match b {
            help::Block::Heading(level, runs) => {
                let mut style = Style::default().fg(t.accent).add_modifier(Modifier::BOLD);
                if *level == 1 {
                    style = style.add_modifier(Modifier::UNDERLINED);
                }
                out.extend(wrap_runs(runs, width, "", style, t));
            }
            help::Block::Paragraph(runs) => out.extend(wrap_runs(runs, width, "", text, t)),
            help::Block::Bullet(runs) => out.extend(wrap_runs(runs, width, "• ", text, t)),
            help::Block::Row {
                key, text: does, ..
            } => {
                let keys = wrap_runs(key, key_w - 2, "", text, t);
                let words = wrap_runs(does, width.saturating_sub(key_w), "", text, t);
                for i in 0..keys.len().max(words.len()) {
                    let mut spans: Vec<Span<'static>> = Vec::new();
                    let used = keys.get(i).map_or(0, |k| {
                        spans.extend(k.spans.iter().cloned());
                        k.width()
                    });
                    spans.push(Span::raw(" ".repeat(key_w.saturating_sub(used))));
                    if let Some(w) = words.get(i) {
                        spans.extend(w.spans.iter().cloned());
                    }
                    out.push(Line::from(spans));
                }
            }
        }
    }
    out
}

fn runs_width(runs: &[Run]) -> usize {
    runs.iter().map(|r| r.text.chars().count()).sum()
}

/// Word-wrap styled runs into lines at most `width` columns wide. The first
/// line starts with `lead` ("• ") and the rest hang under the words after
/// it. Lines only break at spaces, so a key keeps the comma after it.
fn wrap_runs(runs: &[Run], width: usize, lead: &str, base: Style, t: &Theme) -> Vec<Line<'static>> {
    let width = width.max(4);
    let style_of = |m: Mark| match m {
        Mark::Plain => base,
        Mark::Bold => base.fg(t.text).add_modifier(Modifier::BOLD),
        Mark::Italic => base.add_modifier(Modifier::ITALIC),
        Mark::Code => key_style(t),
    };
    // Words: pieces with no space between them, each piece in one style. A
    // space starts a new word and belongs to it (dropped at a line's start).
    let mut words: Vec<Vec<(String, Style)>> = Vec::new();
    for r in runs {
        let style = style_of(r.mark);
        let mut piece = String::new();
        for ch in r.text.chars() {
            if ch == ' ' && r.mark != Mark::Code {
                if !piece.is_empty() {
                    glue(&mut words, std::mem::take(&mut piece), style);
                }
                words.push(Vec::new());
            }
            piece.push(ch);
        }
        if !piece.is_empty() {
            glue(&mut words, piece, style);
        }
    }
    let hang = lead.chars().count();
    let mut lines: Vec<Line<'static>> = Vec::new();
    let mut spans: Vec<Span<'static>> = vec![Span::styled(lead.to_string(), base)];
    let mut used = hang;
    let mut fresh = true;
    for word in words {
        let mut word = word;
        if fresh && let Some((first, _)) = word.first_mut() {
            *first = first.trim_start().to_string();
        }
        let len: usize = word.iter().map(|(p, _)| p.chars().count()).sum();
        if !fresh && used + len > width {
            lines.push(Line::from(std::mem::take(&mut spans)));
            spans.push(Span::raw(" ".repeat(hang)));
            used = hang;
            if let Some((first, _)) = word.first_mut() {
                *first = first.trim_start().to_string();
            }
        }
        for (piece, style) in word {
            // Only a word wider than the whole line is ever cut.
            let mut piece = piece;
            while used + piece.chars().count() > width {
                let room = width.saturating_sub(used);
                let head: String = piece.chars().take(room).collect();
                piece = piece.chars().skip(room).collect();
                if !head.is_empty() {
                    spans.push(Span::styled(head, style));
                }
                lines.push(Line::from(std::mem::take(&mut spans)));
                spans.push(Span::raw(" ".repeat(hang)));
                used = hang;
            }
            used += piece.chars().count();
            if !piece.is_empty() {
                spans.push(Span::styled(piece, style));
            }
        }
        fresh = used == hang;
    }
    lines.push(Line::from(spans));
    lines
}

/// Add a piece to the last word, starting one if there's none yet.
fn glue(words: &mut Vec<Vec<(String, Style)>>, piece: String, style: Style) {
    match words.last_mut() {
        Some(w) => w.push((piece, style)),
        None => words.push(vec![(piece, style)]),
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use grimoire_brain::bounded_store::PagedBrain;
    use grimoire_brain::epub_reference::{
        EpubLocator, EpubPlace, EpubSourceDisplay, EpubSourceReference, EpubSourceTarget,
        compose_note_body,
    };
    use grimoire_brain::library::{Edition, bibliography_for_work};
    use grimoire_brain::model::{Builtin, NodeId, OpId, Place};
    use grimoire_brain::pdf_reference::{PdfSourceDisplay, PdfSourceReference, PdfSourceTarget};
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    fn crc32(bytes: &[u8]) -> u32 {
        let mut crc = 0xffff_ffffu32;
        for &b in bytes {
            crc ^= u32::from(b);
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xedb8_8320 & mask);
            }
        }
        !crc
    }

    fn stored_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut central = Vec::new();
        for &(name, data) in entries {
            let offset = out.len() as u32;
            let crc = crc32(data);
            let len = data.len() as u32;
            let name_bytes = name.as_bytes();
            let name_len = name_bytes.len() as u16;

            out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(&name_len.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name_bytes);
            out.extend_from_slice(data);

            central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&crc.to_le_bytes());
            central.extend_from_slice(&len.to_le_bytes());
            central.extend_from_slice(&len.to_le_bytes());
            central.extend_from_slice(&name_len.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&offset.to_le_bytes());
            central.extend_from_slice(name_bytes);
        }
        let cd_offset = out.len() as u32;
        let cd_size = central.len() as u32;
        let count = entries.len() as u16;
        out.extend_from_slice(&central);
        out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    fn minimal_epub_bytes() -> Vec<u8> {
        let container = br#"<?xml version="1.0" encoding="utf-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>"#;
        let opf = br#"<?xml version="1.0" encoding="utf-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="uid">urn:uuid:test-epub</dc:identifier>
    <dc:title>Test Book</dc:title>
    <dc:language>en</dc:language>
  </metadata>
  <manifest>
    <item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine>
    <itemref idref="ch1"/>
  </spine>
</package>"#;
        let ch1 = br#"<?xml version="1.0" encoding="utf-8"?>
<html xmlns="http://www.w3.org/1999/xhtml">
  <head><title>Chapter 1</title></head>
  <body><p>Hello brave new world of writing.</p></body>
</html>"#;
        stored_zip(&[
            ("mimetype", b"application/epub+zip"),
            ("META-INF/container.xml", container),
            ("OEBPS/content.opf", opf),
            ("OEBPS/ch1.xhtml", ch1),
        ])
    }

    #[test]
    fn rc36_rb249_001() {
        let dir = tempfile::TempDir::new().unwrap();
        let proj_dir = dir.path().join("project");
        std::fs::create_dir_all(&proj_dir).unwrap();
        grimoire_core::project::scaffold(&proj_dir).unwrap();
        let scene = proj_dir.join("manuscript/01-chapter/01-scene.md");
        std::fs::create_dir_all(scene.parent().unwrap()).unwrap();
        std::fs::write(&scene, "Opening paragraph.\n").unwrap();
        let project = grimoire_core::project::Project::load(&proj_dir).unwrap();
        let mut app = App::with(
            project,
            crate::app::Setup {
                music: crate::music::Config::default(),
                theme: crate::theme::default_theme(),
                settings: crate::app::Settings::default(),
                background: false,
            },
        )
        .unwrap();
        app.focus = Focus::Editor;
        let lib_dir = dir.path().join("Commonplace");
        let cache_dir = dir.path().join("cache");
        app.commonplace
            .set_paths(lib_dir.clone(), cache_dir.clone());
        app.set_pdf_data_dir(dir.path().join("pdf-data"));

        let mut store = PagedBrain::open_library(&lib_dir, &cache_dir).unwrap();
        let edition = store
            .create_work(
                Place::default(),
                Edition::new(bibliography_for_work(Builtin::Book, "Test Book", &[]), 0),
            )
            .unwrap();
        let epub_path = dir.path().join("book.epub");
        std::fs::write(&epub_path, minimal_epub_bytes()).unwrap();
        let epub_file = store.attach_media(edition, &epub_path).unwrap();

        let pdf_path = dir.path().join("sample.pdf");
        std::fs::write(&pdf_path, b"%PDF-1.4\n%%EOF\n").unwrap();
        let pdf_file = store.attach_media(edition, &pdf_path).unwrap();
        drop(store);

        // Open Commonplace store before calling open_epub_source.
        app.switch_desk_view(crate::app::outline::DeskView::Read);

        let epub_ref = EpubSourceReference {
            version: 1,
            target: EpubSourceTarget {
                edition,
                media_sha256: epub_file.sha256,
            },
            display: EpubSourceDisplay {
                title: "Test Book".into(),
                credits: String::new(),
                section: None,
                quote: None,
            },
            locator: EpubLocator {
                locator_version: 1,
                start: EpubPlace {
                    href: "OEBPS/ch1.xhtml".into(),
                    version: 1,
                    block: 0,
                    grapheme: 0,
                    element: Vec::new(),
                    cfi: None,
                    before: String::new(),
                    excerpt: "Hello".into(),
                    after: String::new(),
                },
                span: None,
            },
            capture: String::new(),
        };
        let note_body = compose_note_body("Note", &epub_ref).unwrap();
        assert!(app.open_epub_source(
            NodeId::Note(OpId {
                clock: 999,
                device: 999,
            }),
            &note_body,
            false,
        ));
        assert!(
            app.epub_read_help(),
            "expected EPUB open, got msg: {}",
            app.msg
        );

        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        for _ in 0..3_000 {
            app.tick_read();
            terminal
                .draw(|frame| {
                    crate::ui::draw(frame, &mut app, None);
                })
                .unwrap();
            for key in [
                KeyEvent::new(KeyCode::Char('v'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT),
                KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT),
            ] {
                app.on_desk_key(key);
            }
            app.open_quote_into_draft();
            if matches!(&app.overlay, Overlay::ProjectSources(d) if d.is_quote()) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(
            matches!(&app.overlay, Overlay::ProjectSources(d) if d.is_quote()),
            "expected quote preview dialog, got msg: {}",
            app.msg
        );
        assert_eq!(app.help_context(), "read-an-epub");

        let pdf_ref = PdfSourceReference {
            version: 1,
            target: PdfSourceTarget {
                edition,
                media_sha256: pdf_file.sha256,
                page_index: 0,
            },
            display: PdfSourceDisplay {
                title: "Test Book".into(),
                credits: String::new(),
                page_label: None,
                page_count: None,
                quote: None,
            },
            anchor: None,
        };
        let store = app.commonplace.store.as_mut().unwrap();
        app.commonplace
            .read
            .pdf
            .open_at_source(store, &pdf_ref)
            .unwrap();
        // The open preview came from the EPUB, so it keeps the EPUB help.
        assert_eq!(app.help_context(), "read-an-epub");
        app.restore_paired_epub(None);
        assert_eq!(app.help_context(), "read-an-epub");

        // In the menu, Quote into draft takes the PDF first, as the action does,
        // even while an EPUB is also open.
        app.overlay = Overlay::None;
        let rows = app.bar_rows(crate::palette::Title::View);
        let sel = rows
            .iter()
            .position(|row| row.action == crate::app::Action::QuoteIntoDraft)
            .expect("View menu has Quote into draft while reading a PDF");
        app.overlay = Overlay::Bar {
            title: crate::palette::Title::View,
            control: None,
            open: true,
            sel,
            side: None,
            tile: None,
        };
        assert_eq!(app.help_context(), "read-a-pdf");
    }
    #[test]
    fn nrev_143_001_masked_forms_keep_question_mark_and_allow_f1() {
        use crate::app::backup::FormKind;
        use crate::app::shell::Route;
        use crate::app::wros::Page as DeckPage;
        use crate::backup_service::Request as BackupRequest;
        use ratatui::Terminal;
        use ratatui::backend::TestBackend;
        use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        use std::sync::{Arc, Mutex};
        use wros_sys::{Backend, Reply, Request as SysRequest, Simulated};

        struct RecordingBackend {
            inner: Simulated,
            seen: Arc<Mutex<Vec<SysRequest>>>,
        }
        impl Backend for RecordingBackend {
            fn request(&mut self, request: SysRequest) -> anyhow::Result<Reply> {
                self.seen.lock().unwrap().push(request.clone());
                self.inner.request(request)
            }
            fn simulated(&self) -> bool {
                true
            }
        }

        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("manuscript/01-chapter")).unwrap();
        std::fs::write(
            dir.path().join("manuscript/01-chapter/01-scene.md"),
            "Draft text.\n",
        )
        .unwrap();
        let project = grimoire_core::project::Project::load(dir.path()).unwrap();
        let mut app = App::with(
            project,
            crate::app::Setup {
                music: crate::music::Config::default(),
                theme: crate::theme::default_theme(),
                settings: crate::app::Settings::default(),
                background: false,
            },
        )
        .unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        app.deck.use_test_backend(Box::new(RecordingBackend {
            inner: Simulated::laptop(),
            seen: Arc::clone(&seen),
        }));

        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        let render = |terminal: &mut Terminal<TestBackend>, app: &mut App| -> String {
            terminal
                .draw(|frame| {
                    crate::ui::draw(frame, app, None);
                })
                .unwrap();
            let buf = terminal.backend().buffer();
            (0..buf.area.height)
                .map(|y| {
                    (0..buf.area.width)
                        .map(|x| buf[(x, y)].symbol())
                        .collect::<String>()
                })
                .collect::<Vec<_>>()
                .join("\n")
        };
        let wait_deck = |app: &mut App| {
            let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
            while app.deck.busy && std::time::Instant::now() < end {
                app.tick_deck();
                std::thread::yield_now();
            }
            assert!(!app.deck.busy);
        };
        let send_text = |app: &mut App, text: &str| {
            let mut confirm_quit = false;
            for ch in text.chars() {
                let mods = if ch == '?' {
                    KeyModifiers::SHIFT
                } else {
                    KeyModifiers::NONE
                };
                crate::on_key(
                    app,
                    KeyEvent::new(KeyCode::Char(ch), mods),
                    &mut confirm_quit,
                );
            }
        };

        // 1. ChangePassword masked form
        app.open_settings();
        app.deck.shell.nav.open(Route::LocalAccounts);
        for _ in 0..8 {
            let screen = render(&mut terminal, &mut app);
            if screen.contains("› Change your password") {
                break;
            }
            app.on_settings_key(Key::Down);
        }
        app.on_settings_key(Key::Enter);
        assert_eq!(app.deck.shell.nav.current(), Route::ChangePassword);
        send_text(&mut app, "abc?tail");
        let screen = render(&mut terminal, &mut app);
        assert_eq!(
            app.overlay,
            Overlay::Deck(DeckPage::Settings),
            "Shift-? must not open Help on ChangePassword"
        );
        assert_eq!(app.deck.shell.nav.current(), Route::ChangePassword);
        assert!(
            !screen.contains("tail"),
            "secret suffix leaked onto screen:\n{screen}"
        );
        // Independent F1 opens Help and Esc returns to the form.
        let mut confirm_quit = false;
        crate::on_key(
            &mut app,
            KeyEvent::new(KeyCode::F(1), KeyModifiers::NONE),
            &mut confirm_quit,
        );
        assert!(matches!(app.overlay, Overlay::Help { .. }));
        crate::on_key(
            &mut app,
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            &mut confirm_quit,
        );
        assert_eq!(app.overlay, Overlay::Deck(DeckPage::Settings));
        // Complete and submit to verify full secret value with '?'.
        crate::on_key(
            &mut app,
            KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
            &mut confirm_quit,
        );
        send_text(&mut app, "new?tail1");
        crate::on_key(
            &mut app,
            KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
            &mut confirm_quit,
        );
        send_text(&mut app, "new?tail1");
        crate::on_key(
            &mut app,
            KeyEvent::new(KeyCode::Down, KeyModifiers::NONE),
            &mut confirm_quit,
        );
        crate::on_key(
            &mut app,
            KeyEvent::new(KeyCode::Down, KeyModifiers::NONE),
            &mut confirm_quit,
        );
        crate::on_key(
            &mut app,
            KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
            &mut confirm_quit,
        );
        wait_deck(&mut app);
        let pw_req = seen.lock().unwrap().iter().find_map(|r| match r {
            SysRequest::ChangePassword { current, new } => Some((
                current.as_ref().map(|s| s.as_str().to_owned()),
                new.as_ref().map(|s| s.as_str().to_owned()),
            )),
            _ => None,
        });
        assert_eq!(
            pw_req,
            Some((Some("abc?tail".into()), Some("new?tail1".into())))
        );

        // 2. WifiConnect masked form
        app.open_settings();
        app.open_wifi_network(wros_sys::WifiNetwork {
            ssid: "Studio-WPA".into(),
            security: "WPA2".into(),
            signal: 80,
            in_use: false,
        });
        assert_eq!(app.deck.shell.nav.current(), Route::WifiConnect);
        send_text(&mut app, "net?tail");
        let screen = render(&mut terminal, &mut app);
        assert_eq!(app.overlay, Overlay::Deck(DeckPage::Settings));
        assert_eq!(app.deck.shell.nav.current(), Route::WifiConnect);
        assert_eq!(
            app.deck.shell.wifi_form.as_ref().unwrap().password.as_str(),
            "net?tail"
        );
        assert!(!screen.contains("tail"));
        crate::on_key(
            &mut app,
            KeyEvent::new(KeyCode::F(1), KeyModifiers::NONE),
            &mut confirm_quit,
        );
        assert!(matches!(app.overlay, Overlay::Help { .. }));
        crate::on_key(
            &mut app,
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            &mut confirm_quit,
        );

        // 3. BackupForm masked form
        app.open_settings();
        app.deck.shell.nav.open(Route::Backups);
        app.open_backup_form(FormKind::Google, String::new());
        assert_eq!(app.deck.shell.nav.current(), Route::BackupForm);
        send_text(&mut app, "key?tail");
        let screen = render(&mut terminal, &mut app);
        assert_eq!(app.overlay, Overlay::Deck(DeckPage::Settings));
        assert_eq!(app.deck.shell.nav.current(), Route::BackupForm);
        assert!(!screen.contains("tail"));
        crate::on_key(
            &mut app,
            KeyEvent::new(KeyCode::F(1), KeyModifiers::NONE),
            &mut confirm_quit,
        );
        assert!(matches!(app.overlay, Overlay::Help { .. }));
        crate::on_key(
            &mut app,
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            &mut confirm_quit,
        );
        let req = app
            .deck
            .shell
            .backup
            .form
            .take()
            .unwrap()
            .request(dir.path());
        match req {
            BackupRequest::ConnectGoogle { authorization } => {
                assert_eq!(authorization.0.as_str(), "key?tail");
            }
            _ => panic!("unexpected backup request"),
        }

        // 4. Audit the remaining Settings text-input routes.
        for route in [
            Route::MusicServerForm,
            Route::UpdateBundleForm,
            Route::ManualClock,
            Route::KeyboardWizard,
            Route::Timezones,
        ] {
            app.open_settings();
            app.deck.shell.nav.open(route);
            assert!(
                !app.question_opens_help(),
                "Shift-? must not open Help on {route:?}"
            );
        }
    }
}
