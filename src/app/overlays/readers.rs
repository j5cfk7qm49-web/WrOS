//! Export for readers: formats, which parts, how much, the manuscript's look
//! and the author's details, then what was written.

use super::*;
use crate::app::{SAMPLE_KINDS, sample_default};
use grimoire_core::submission::Choice;
use ratatui::widgets::Wrap;

/// Rows: five formats, each act, then "How much", "Look", "Author" and the
/// Export button.
const FORMATS: usize = 5;
/// The Paperback's row among the formats: ←/→ there changes its trim.
const PAPERBACK: usize = 2;
/// Marks a mode's default sample text as untouched until the first edit.
const UNTOUCHED_SAMPLE_MARK: char = '\0';

impl App {
    pub(crate) fn open_paper_details(&mut self, back: Option<Box<Overlay>>) {
        use grimoire_core::{project_files, sync::Fingerprint};
        let path = project_files::path(&self.project.root, project_files::FileKind::Settings);
        let mut details = self.project.meta.mla.clone();
        if details.name.is_empty() {
            details.name.clone_from(&self.project.meta.author);
        }
        self.overlay = Overlay::PaperDetails {
            details,
            enabled: self.project.meta.uses_mla(),
            field: 0,
            seen: Fingerprint::read(&path),
            back,
        };
    }

    pub(super) fn on_paper_details_key(&mut self, key: Key) {
        let Overlay::PaperDetails {
            details,
            enabled,
            field,
            seen,
            back,
        } = &mut self.overlay
        else {
            return;
        };
        match key {
            Key::Tab | Key::Down => *field = (*field + 1) % 6,
            Key::BackTab | Key::Up => *field = (*field + 5) % 6,
            Key::Left | Key::Right | Key::Char(' ') if *field == 0 => *enabled = !*enabled,
            Key::Esc => self.overlay = back.take().map_or(Overlay::None, |back| *back),
            Key::Enter => {
                let root = &self.project.root;
                match grimoire_core::submission::save_mla(root, details, *enabled, *seen) {
                    Ok(()) => {
                        self.project.meta.mla = details.clone();
                        self.project.meta.export_profile = if *enabled {
                            "mla-9".into()
                        } else {
                            String::new()
                        };
                        self.overlay = back.take().map_or(Overlay::None, |back| *back);
                        if self.project.meta.uses_mla()
                            && let Overlay::Export { formats, .. } = &mut self.overlay
                        {
                            formats[2] = false;
                            formats[3] = false;
                        }
                        self.deck.shell.backup.sync.saved(Instant::now());
                        if let Some(timeline) = &self.timeline {
                            timeline.record(Entry::Save);
                        }
                        self.msg = "Paper details saved.".into();
                    }
                    Err(e) => self.msg = format!("{e:#}"),
                }
            }
            Key::Char(c) if *field > 0 && !c.is_control() => {
                let value = mla_field(details, *field);
                if value.chars().count() < 256 {
                    value.push(c);
                }
            }
            Key::Backspace if *field > 0 => {
                mla_field(details, *field).pop();
            }
            _ => (),
        }
    }

    pub fn paste_paper_details(&mut self, text: &str) {
        if let Overlay::PaperDetails { details, field, .. } = &mut self.overlay
            && *field > 0
        {
            let value = mla_field(details, *field);
            value.extend(
                text.chars()
                    .filter(|c| !c.is_control())
                    .take(256usize.saturating_sub(value.chars().count())),
            );
        }
    }

    pub(super) fn on_export_key(&mut self, key: Key) {
        if let Overlay::Export {
            review: Some(review),
            ..
        } = &mut self.overlay
        {
            match key {
                Key::Esc => {
                    if let Overlay::Export { review, .. } = &mut self.overlay {
                        *review = None;
                    }
                }
                Key::Down | Key::Char('j') => {
                    review.scroll = review.scroll.saturating_add(1).min(review.max_scroll.get())
                }
                Key::Up | Key::Char('k') => review.scroll = review.scroll.saturating_sub(1),
                Key::PageDown => {
                    review.scroll = review.scroll.saturating_add(8).min(review.max_scroll.get())
                }
                Key::PageUp => review.scroll = review.scroll.saturating_sub(8),
                Key::Home => review.scroll = 0,
                Key::End => review.scroll = review.max_scroll.get(),
                _ => {}
            }
            return;
        }
        if key == Key::Char('p') && matches!(&self.overlay, Overlay::Export { done: None, .. }) {
            self.open_export_review();
            return;
        }
        let Overlay::Export {
            formats,
            trim,
            parts,
            sample,
            sel,
            tks,
            done,
            ..
        } = &mut self.overlay
        else {
            return;
        };
        if done.is_some() {
            // The files are made: `o` shows them in the computer's own
            // file manager, and the list stays up to read.
            if matches!(key, Key::Char('o') | Key::Char('O')) {
                let dir = self.project.root.join("exports");
                self.msg = match super::about::open_url(&dir.to_string_lossy()) {
                    Ok(()) => "opened the exports folder".into(),
                    Err(_) => format!(
                        "couldn't open it here · the files are in {}",
                        crate::books::pretty(&dir)
                    ),
                };
                return;
            }
            self.overlay = Overlay::None;
            return;
        }
        let how_much = FORMATS + parts.len();
        let (look_row, author_row, paper_row, button) =
            (how_much + 1, how_much + 2, how_much + 3, how_much + 4);
        if list_nav(key, sel, button + 1, LIST) {
            return;
        }
        // Anything changed after a TK warning asks again.
        let reset = |tks: &mut Option<Vec<String>>| *tks = None;
        match key {
            // The paperback's trim size, on its row; choosing one ticks it.
            Key::Right | Key::Char('l') if *sel == PAPERBACK => {
                *trim = trim.next();
                formats[PAPERBACK] = true;
                reset(tks);
            }
            Key::Left | Key::Char('h') if *sel == PAPERBACK => {
                *trim = trim.prev();
                formats[PAPERBACK] = true;
                reset(tks);
            }
            Key::Char(' ') | Key::Enter if *sel < FORMATS => {
                formats[*sel] = !formats[*sel];
                reset(tks);
            }
            Key::Char(' ') | Key::Enter if *sel < how_much => {
                let p = &mut parts[*sel - FORMATS];
                p.2 = !p.2;
                reset(tks);
            }
            Key::Left | Key::Right if *sel == how_much => {
                let n = SAMPLE_KINDS.len();
                sample.0 = if key == Key::Right {
                    (sample.0 + 1) % n
                } else {
                    (sample.0 + n - 1) % n
                };
                sample.1 = format!("{}{UNTOUCHED_SAMPLE_MARK}", sample_default(sample.0));
                reset(tks);
            }
            Key::Char(c) if *sel == how_much && (c.is_ascii_digit() || c == '-' || c == ',') => {
                if sample.0 == 0 {
                    sample.0 = if c == '-' { 2 } else { 1 };
                    sample.1.clear();
                } else if sample.1.ends_with(UNTOUCHED_SAMPLE_MARK) {
                    sample.1.clear();
                }
                sample.1.push(c);
                reset(tks);
            }
            Key::Backspace if *sel == how_much => {
                // The untouched mark is one char, so one pop removes it (and
                // keeps the suggested number) or else the last character.
                sample.1.pop();
                reset(tks);
            }
            Key::Enter | Key::Char(' ') if *sel == look_row => {
                reset(tks);
                let back = Box::new(self.overlay.clone());
                self.open_look(Some(back));
            }
            Key::Enter | Key::Char(' ') if *sel == author_row => {
                reset(tks);
                let back = Box::new(self.overlay.clone());
                self.open_author(Some(back));
            }
            Key::Enter | Key::Char(' ') if *sel == paper_row => {
                reset(tks);
                let back = Box::new(self.overlay.clone());
                self.open_paper_details(Some(back));
            }
            Key::Enter | Key::Char('x') => self.export_pressed(),
            Key::Esc => self.overlay = Overlay::None,
            _ => {}
        }
    }

    fn open_export_review(&mut self) {
        let Overlay::Export {
            formats,
            trim,
            parts,
            sample,
            ..
        } = &self.overlay
        else {
            return;
        };
        let (formats, trim, parts, sample) = (*formats, *trim, parts.clone(), sample.clone());
        let options = match self.export_options(formats, trim, &parts, &sample) {
            Ok(options) => options,
            Err(error) => {
                self.msg = error;
                return;
            }
        };
        self.flush();
        if let Err(error) = self.ensure_document_claims() {
            self.msg = format!("Preflight unavailable: {error:#}");
            return;
        }
        match grimoire_core::export::preflight(&self.project, &options) {
            Ok(result) => {
                let report = result.report;
                let mut lines = vec![
                    format!("Loaded source snapshot · {} scenes · {} words", report.total_scenes, report.total_words),
                    format!("{} errors · {} warnings · {} notices", report.errors_count(), report.warnings_count(), report.notices_count()),
                    "Unified preflight: footnotes, public TK/TODO/FIXME markers, links, local assets, unclosed %% notes, continuity and revision notes.".into(),
                    "Review is read-only. Esc returns to export; reopen to refresh.".into(),
                    String::new(),
                ];
                if report.issues.is_empty() {
                    lines.push("No issues found by these checks.".into());
                }
                for issue in report.issues {
                    let clean = |s: &str| {
                        s.chars()
                            .map(|c| if c.is_control() { ' ' } else { c })
                            .take(400)
                            .collect::<String>()
                    };
                    let place = issue
                        .scene_title
                        .as_deref()
                        .map(clean)
                        .unwrap_or_else(|| "Project".into());
                    let line = issue.line.map_or(String::new(), |n| format!(" · line {n}"));
                    lines.push(format!(
                        "{} · {} · {place}{line}: {}",
                        issue.severity.label(),
                        issue.category,
                        clean(&issue.message)
                    ));
                    lines.push(String::new());
                }
                if let Overlay::Export { review, .. } = &mut self.overlay {
                    *review = Some(crate::app::ExportReview {
                        lines,
                        scroll: 0,
                        max_scroll: std::cell::Cell::new(0),
                    });
                }
            }
            Err(error) => self.msg = format!("Preflight unavailable: {error:#}"),
        }
    }
}

fn mla_field(details: &mut project::MlaDetails, field: usize) -> &mut String {
    match field {
        1 => &mut details.name,
        2 => &mut details.surname,
        3 => &mut details.instructor,
        4 => &mut details.course,
        _ => &mut details.date,
    }
}

pub(super) fn draw_paper_details(f: &mut Frame, app: &App, area: Rect, t: &Theme) {
    let Overlay::PaperDetails {
        details,
        enabled,
        field,
        ..
    } = &app.overlay
    else {
        return;
    };
    let r = centred(area, area.width.min(70), area.height.min(12));
    f.render_widget(Clear, r);
    let block = pane_block("MLA 9 paper details", true, t);
    let inner = block.inner(r);
    f.render_widget(block, r);
    let accent = Style::default().fg(t.accent);
    let chosen = if *enabled {
        "MLA 9 paper"
    } else {
        "Manuscript"
    };
    let mut lines = vec![Line::styled(
        format!("Layout   ◂ {chosen} ▸"),
        if *field == 0 {
            accent
        } else {
            Style::default()
        },
    )];
    for (i, (label, value)) in details.fields().into_iter().enumerate() {
        let row = truncate(&format!("{label:<17} [{value}]"), inner.width as usize);
        lines.push(Line::styled(
            row,
            if i + 1 == *field {
                accent
            } else {
                Style::default()
            },
        ));
    }
    lines.push(Line::from("Date example · 22 November 2026"));
    lines.push(hint_line(
        "←/→ layout   Tab field   Enter save   Esc cancel",
        t,
    ));
    f.render_widget(Paragraph::new(lines), inner);
}

pub(super) fn draw_export(f: &mut Frame, app: &App, area: Rect, t: &Theme) {
    let Overlay::Export {
        formats,
        trim,
        parts,
        sample,
        sel,
        tks,
        done,
        review,
    } = &app.overlay
    else {
        return;
    };
    if let Some(review) = review {
        let box_area = centred(
            area,
            area.width.saturating_sub(4).clamp(40, 100),
            area.height.saturating_sub(2),
        );
        f.render_widget(Clear, box_area);
        let body = wros_shell::render_panel(
            f,
            box_area,
            "EXPORT PREFLIGHT",
            "Loaded source snapshot · no export files written",
            "↑↓ scroll  PgUp/PgDn  Home/End  Esc back  F1 help",
            t.into(),
        );
        let paragraph = Paragraph::new(review.lines.join("\n"))
            .wrap(Wrap { trim: false })
            .style(Style::default().fg(t.text));
        let max = paragraph
            .line_count(body.width)
            .saturating_sub(body.height as usize)
            .min(u16::MAX as usize) as u16;
        review.max_scroll.set(max);
        f.render_widget(paragraph.scroll((review.scroll.min(max), 0)), body);
        return;
    }
    let warn_rows = tks.as_ref().map_or(0, |v| v.len().min(3) + 2) as u16;
    let h = (FORMATS as u16 + parts.len() as u16 + 16 + warn_rows).min(area.height);
    let box_area = centred(area, area.width.saturating_sub(4).clamp(40, 80), h);
    f.render_widget(Clear, box_area);
    let block = pane_block("EXPORT FOR READERS", true, t);
    let inner = block.inner(box_area);
    f.render_widget(block, box_area);
    let dim = Style::default().fg(t.dim);
    let bold = Style::default().fg(t.text).add_modifier(Modifier::BOLD);
    let mut lines: Vec<Line> = Vec::new();
    if let Some(result) = done {
        for l in result {
            let style = if l.starts_with('✓') {
                Style::default().fg(t.accent)
            } else if l.starts_with("couldn't") {
                Style::default().fg(t.warn)
            } else {
                Style::default().fg(t.text)
            };
            lines.push(Line::from(Span::styled(format!(" {l}"), style)));
        }
        while lines.len() < (inner.height as usize).saturating_sub(1) {
            lines.push(Line::from(""));
        }
        lines.push(hint_line(" o opens the folder   any other key closes", t));
        f.render_widget(Paragraph::new(lines), inner);
        return;
    }
    // Cursor, tick box and label take 23 columns; the note gets the rest.
    let note_room = (inner.width as usize).saturating_sub(24);
    let cursor_line = |i: usize, spans: Vec<Span<'static>>| -> Line<'static> {
        let l = Line::from(spans);
        if i == *sel {
            l.style(Style::default().bg(t.sel))
        } else {
            l
        }
    };
    let marker = |i: usize| {
        Span::styled(
            if i == *sel { " ▸ " } else { "   " },
            Style::default().fg(t.accent),
        )
    };
    let tick_row = |i: usize, on: bool, label: String, note: String| {
        cursor_line(
            i,
            vec![
                marker(i),
                Span::styled(
                    if on { "[x] " } else { "[ ] " },
                    Style::default().fg(if on { t.accent } else { t.dim }),
                ),
                Span::styled(
                    format!("{label:<16}"),
                    Style::default().fg(if i == *sel { t.accent } else { t.text }),
                ),
                Span::styled(truncate(&note, note_room), dim),
            ],
        )
    };

    lines.push(Line::from(Span::styled(" Formats", bold)));
    let pdf_note = if app.project.meta.uses_mla() {
        if grimoire_core::pdf::has_typst() {
            "MLA layout, made by Typst"
        } else {
            "needs Typst and Liberation Serif"
        }
    } else if app.has_office() {
        "the same pages, made by LibreOffice"
    } else {
        "needs LibreOffice (free) from libreoffice.org"
    };
    let paperback_note = if app.has_office() {
        format!("◂ {} ▸  print-ready DOCX + PDF", trim.label())
    } else {
        format!(
            "◂ {} ▸  print-ready DOCX (PDF needs LibreOffice)",
            trim.label()
        )
    };
    let notes = [
        (
            "Word document",
            if app.project.meta.uses_mla() {
                "editable MLA 9 paper"
            } else {
                "manuscript format, for agents and editors"
            }
            .to_string(),
        ),
        ("PDF", pdf_note.to_string()),
        ("Paperback", paperback_note),
        ("EPUB", "for phones and e-readers".to_string()),
        ("Markdown", "the plain compiled text".to_string()),
    ];
    for (i, (label, note)) in notes.into_iter().enumerate() {
        lines.push(tick_row(i, formats[i], label.to_string(), note));
    }
    if !parts.is_empty() {
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(" Include", bold)));
        for (i, (_, title, on)) in parts.iter().enumerate() {
            lines.push(tick_row(FORMATS + i, *on, title.clone(), String::new()));
        }
    }
    let how_much = FORMATS + parts.len();
    let shown_sample = sample.1.trim_end_matches(UNTOUCHED_SAMPLE_MARK);
    let what = match sample.0 {
        0 => "the whole project".to_string(),
        1 => format!("the first {shown_sample} chapters"),
        2 => format!("chapters {shown_sample}"),
        _ => format!("the first {shown_sample} words"),
    };
    lines.push(cursor_line(
        how_much,
        vec![
            marker(how_much),
            Span::styled(format!("{:<20}", "How much"), Style::default().fg(t.text)),
            Span::styled(
                format!("◂ {what} ▸"),
                Style::default().fg(if *sel == how_much { t.accent } else { t.text }),
            ),
        ],
    ));
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(" Manuscript", bold)));
    let m = &app.project.meta;
    let row2 = |i: usize, label: &str, value: String, note_style: Style| {
        cursor_line(
            i,
            vec![
                marker(i),
                Span::styled(
                    format!("{label:<20}"),
                    Style::default().fg(if i == *sel { t.accent } else { t.text }),
                ),
                Span::styled(truncate(&value, note_room.saturating_sub(4)), note_style),
            ],
        )
    };
    lines.push(row2(how_much + 1, "Look…", m.manuscript.summary(), dim));
    let who = if m.contact.is_empty() {
        (
            "not set (the title page wants your name and email)".to_string(),
            Style::default().fg(t.warn),
        )
    } else {
        let name = if m.contact.legal_name.trim().is_empty() {
            m.author.clone()
        } else {
            m.contact.legal_name.clone()
        };
        let reach = if m.contact.email.trim().is_empty() {
            m.contact.phone.clone()
        } else {
            m.contact.email.clone()
        };
        (format!("{name} · {reach}"), dim)
    };
    lines.push(row2(how_much + 2, "Author details…", who.0, who.1));
    lines.push(row2(
        how_much + 3,
        "Paper details…",
        if m.uses_mla() {
            "MLA 9 paper".into()
        } else {
            "Manuscript layout · choose MLA here".into()
        },
        dim,
    ));
    lines.push(Line::from(""));
    let button = how_much + 4;
    let on = *sel == button;
    lines.push(Line::from(vec![
        marker(button),
        Span::styled(
            " Export to exports/ ",
            Style::default()
                .fg(if on {
                    t.on_accent.unwrap_or(t.sel)
                } else {
                    t.accent
                })
                .bg(if on { t.accent } else { t.sel }),
        ),
    ]));
    let mut pinned = Vec::new();
    if let Some(found) = tks {
        lines.push(Line::from(""));
        for l in found.iter().take(3) {
            lines.push(Line::from(Span::styled(
                format!(
                    "   {}",
                    truncate(l, (inner.width as usize).saturating_sub(4))
                ),
                dim,
            )));
        }
        // Two short rows, so both steps still show in a narrow terminal.
        pinned.push(Line::from(Span::styled(
            format!(
                " {} TK{} still in the text · x again exports anyway",
                found.len(),
                if found.len() == 1 { " is" } else { "s are" }
            ),
            Style::default().fg(t.warn),
        )));
        pinned.push(Line::from(Span::styled(
            " To find them: Esc, then Ctrl-T on the writing desk",
            Style::default().fg(t.warn),
        )));
    }
    let hint = if *sel == how_much {
        " ←→ whole project / first chapters / chapters / words  0–9 set  x export"
    } else if *sel == PAPERBACK {
        " ←→ trim size   space/↵ tick   x export   esc close"
    } else {
        " ↑↓ choose   space/↵ tick   p preflight   x export   esc close"
    };
    pinned.push(hint_line(hint, t));
    while lines.len() + pinned.len() < inner.height as usize {
        lines.push(Line::from(""));
    }
    let lines = fit_rows(lines, pinned, inner.height as usize);
    f.render_widget(Paragraph::new(lines), inner);
}

/// More rows than the box holds — a short terminal, a book of many parts, a
/// TK warning: the spacer lines go first, then the list scrolls to keep the
/// cursor (the `▸` row) in view. Any active TK warning and the hint row stay
/// pinned at the bottom.
fn fit_rows(
    mut lines: Vec<Line<'static>>,
    pinned: Vec<Line<'static>>,
    room: usize,
) -> Vec<Line<'static>> {
    let total = lines.len() + pinned.len();
    if total <= room || room < 3 {
        lines.extend(pinned);
        return lines;
    }
    while lines.len() + pinned.len() > room {
        match lines.iter().rposition(|l| l.width() == 0) {
            Some(i) => {
                lines.remove(i);
            }
            None => break,
        }
    }
    let body = room.saturating_sub(pinned.len());
    if lines.len() > body {
        let cursor = lines
            .iter()
            .position(|l| l.spans.first().is_some_and(|s| s.content == " ▸ "))
            .unwrap_or(0);
        let start = (cursor + 1).saturating_sub(body).min(lines.len() - body);
        lines = lines.split_off(start);
        lines.truncate(body);
    }
    lines.extend(pinned);
    lines
}

// ── the manuscript's look ──────────────────────────────────────────────

/// The look dialog's rows, as (label, current value).
fn look_rows(look: &grimoire_core::submission::Manuscript) -> Vec<(&'static str, String)> {
    vec![
        ("Format", look.format.label().to_string()),
        ("Paper", look.paper.label().to_string()),
        ("Spacing", look.spacing.label().to_string()),
        ("Chapter headings", look.chapter_heading.label().to_string()),
        ("First paragraph", look.first_paragraph.label().to_string()),
        ("At the end", look.ending.label().to_string()),
        ("Spaced hyphen", look.spaced_hyphen.label().to_string()),
        (
            "Header keyword",
            if look.header_keyword.trim().is_empty() {
                "(the title's first word)".to_string()
            } else {
                look.header_keyword.clone()
            },
        ),
    ]
}

pub(super) const KEYWORD_ROW: usize = 7;

impl App {
    pub(super) fn on_look_key(&mut self, key: Key) {
        let Overlay::Look { sel, look, back } = &mut self.overlay else {
            return;
        };
        let rows = look_rows(look).len() + 1; // + Done
        // Letters are for typing the keyword, so j/k don't move here.
        if list_nav(key, sel, rows, TYPED) {
            return;
        }
        let done = rows - 1;
        match key {
            Key::Left | Key::Right | Key::Char(' ') | Key::Enter if *sel < KEYWORD_ROW => {
                let fwd = key != Key::Left;
                match *sel {
                    0 => look.format = look.format.step(fwd),
                    1 => look.paper = look.paper.step(fwd),
                    2 => look.spacing = look.spacing.step(fwd),
                    3 => look.chapter_heading = look.chapter_heading.step(fwd),
                    4 => look.first_paragraph = look.first_paragraph.step(fwd),
                    5 => look.ending = look.ending.step(fwd),
                    _ => look.spaced_hyphen = look.spaced_hyphen.step(fwd),
                }
            }
            Key::Char(c) if *sel == KEYWORD_ROW && !c.is_control() => {
                if look.header_keyword.chars().count() < 40 {
                    look.header_keyword.push(c);
                }
            }
            Key::Backspace if *sel == KEYWORD_ROW => {
                look.header_keyword.pop();
            }
            Key::Enter if *sel == KEYWORD_ROW => *sel += 1,
            Key::Enter | Key::Esc if *sel == done || key == Key::Esc => {
                let (look, back) = (look.clone(), back.take());
                let m = &self.project.meta;
                let (byline, contact) = (m.author.clone(), m.contact.clone());
                if self.save_submission(byline, contact, look) {
                    self.msg = "manuscript look saved".into();
                    self.overlay = back.map(|b| *b).unwrap_or(Overlay::None);
                } else if let Overlay::Look { back: b, .. } = &mut self.overlay {
                    *b = back;
                }
            }
            _ => {}
        }
    }

    pub(super) fn on_author_key(&mut self, key: Key) {
        let Overlay::Author { sel, fields, back } = &mut self.overlay else {
            return;
        };
        let n = fields.len();
        match key {
            Key::Up | Key::BackTab => {
                *sel = sel.saturating_sub(1);
                self.caret = None;
            }
            Key::Down | Key::Tab => {
                *sel = (*sel + 1).min(n - 1);
                self.caret = None;
            }
            Key::Char(_)
            | Key::Backspace
            | Key::Delete
            | Key::Left
            | Key::Right
            | Key::Home
            | Key::End => {
                line::edit(&mut fields[*sel], &mut self.caret, key, 120, |_| true);
            }
            Key::Enter if *sel + 1 < n => {
                *sel += 1;
                self.caret = None;
            }
            Key::Enter | Key::Esc => {
                let (f, back) = (fields.clone(), back.take());
                let keep = |v: &[String]| -> Vec<String> {
                    v.iter()
                        .map(|l| l.trim().to_string())
                        .filter(|l| !l.is_empty())
                        .collect()
                };
                let contact = grimoire_core::submission::Contact {
                    legal_name: f[1].trim().to_string(),
                    address: keep(&f[2..5]),
                    phone: f[5].trim().to_string(),
                    email: f[6].trim().to_string(),
                    agent: keep(&f[7..9]),
                };
                let look = self.project.meta.manuscript.clone();
                if self.save_submission(f[0].trim().to_string(), contact, look) {
                    self.msg = "author details saved".into();
                    self.overlay = back.map(|b| *b).unwrap_or(Overlay::None);
                } else if let Overlay::Author { back: b, .. } = &mut self.overlay {
                    *b = back;
                }
            }
            _ => {}
        }
    }
}

pub(super) fn draw_look(f: &mut Frame, _app: &App, area: Rect, t: &Theme) {
    let Overlay::Look { sel, look, .. } = &_app.overlay else {
        return;
    };
    let rows = look_rows(look);
    let box_area = centred(area, 72, rows.len() as u16 + 8);
    f.render_widget(Clear, box_area);
    let block = pane_block("MANUSCRIPT LOOK", true, t);
    let inner = block.inner(box_area);
    f.render_widget(block, box_area);
    let mut lines: Vec<Line> = vec![Line::from(Span::styled(
        " How the Word and PDF manuscript is set (Shunn's modern format by default)",
        Style::default().fg(t.dim),
    ))];
    lines.push(Line::from(""));
    for (i, (label, value)) in rows.iter().enumerate() {
        let on = i == *sel;
        let value = if i == KEYWORD_ROW && on {
            format!("{}▏", look.header_keyword)
        } else if i < KEYWORD_ROW && on {
            format!("◂ {value} ▸")
        } else {
            value.clone()
        };
        let l = Line::from(vec![
            Span::styled(
                if on { " ▸ " } else { "   " },
                Style::default().fg(t.accent),
            ),
            Span::styled(
                format!("{label:<18}"),
                Style::default().fg(if on { t.accent } else { t.text }),
            ),
            Span::styled(
                value,
                Style::default().fg(if on { t.accent } else { t.dim }),
            ),
        ]);
        lines.push(if on {
            l.style(Style::default().bg(t.sel))
        } else {
            l
        });
    }
    let done = rows.len();
    lines.push(Line::from(""));
    lines.push(Line::from(vec![
        Span::styled(
            if *sel == done { " ▸ " } else { "   " },
            Style::default().fg(t.accent),
        ),
        Span::styled(
            " Done ",
            Style::default()
                .fg(if *sel == done {
                    t.on_accent.unwrap_or(t.sel)
                } else {
                    t.accent
                })
                .bg(if *sel == done { t.accent } else { t.sel }),
        ),
    ]));
    while lines.len() < (inner.height as usize).saturating_sub(1) {
        lines.push(Line::from(""));
    }
    lines.push(hint_line(" ↑↓ choose   ←→ change   esc save & back", t));
    f.render_widget(Paragraph::new(lines), inner);
}

const AUTHOR_LABELS: [&str; 9] = [
    "Byline (pen name)",
    "Legal name",
    "Address",
    "",
    "",
    "Phone",
    "Email",
    "Agent",
    "",
];

pub(super) fn draw_author(f: &mut Frame, app: &App, area: Rect, t: &Theme) {
    let Overlay::Author { sel, fields, .. } = &app.overlay else {
        return;
    };
    let box_area = centred(area, 72, fields.len() as u16 + 7);
    f.render_widget(Clear, box_area);
    let block = pane_block("AUTHOR DETAILS", true, t);
    let inner = block.inner(box_area);
    f.render_widget(block, box_area);
    let mut lines: Vec<Line> = vec![Line::from(Span::styled(
        " For the title page: the byline, and where an agent writes back",
        Style::default().fg(t.dim),
    ))];
    lines.push(Line::from(""));
    let room = (inner.width as usize).saturating_sub(24);
    for (i, value) in fields.iter().enumerate() {
        let on = i == *sel;
        let l = Line::from(
            vec![
                Span::styled(
                    if on { " ▸ " } else { "   " },
                    Style::default().fg(t.accent),
                ),
                Span::styled(
                    format!("{:<19}", AUTHOR_LABELS[i]),
                    Style::default().fg(if on { t.accent } else { t.text }),
                ),
            ]
            .into_iter()
            .chain(if on {
                line::spans(value, app.caret, room, Style::default().fg(t.accent), t)
            } else {
                vec![Span::styled(
                    truncate(value, room),
                    Style::default().fg(t.text),
                )]
            })
            .collect::<Vec<_>>(),
        );
        lines.push(if on {
            l.style(Style::default().bg(t.sel))
        } else {
            l
        });
    }
    while lines.len() < (inner.height as usize).saturating_sub(1) {
        lines.push(Line::from(""));
    }
    lines.push(hint_line(" ↑↓ field   type   ↵ next   esc save & back", t));
    f.render_widget(Paragraph::new(lines), inner);
}

#[cfg(test)]
mod tests {
    use super::*;
    use grimoire_core::export::Scope;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    fn make_app(parts_count: usize, with_tk: bool) -> (tempfile::TempDir, App) {
        let dir = tempfile::TempDir::new().unwrap();
        let proj_dir = dir.path().join("project");
        std::fs::create_dir_all(proj_dir.join("manuscript")).unwrap();
        std::fs::write(proj_dir.join("novel.toml"), "title = \"Export Test\"\n").unwrap();
        for p in 1..=parts_count {
            let ch_dir = proj_dir.join(format!("manuscript/{p:02}-Part {p}/01-Chapter"));
            std::fs::create_dir_all(&ch_dir).unwrap();
            let text = if with_tk && p == 1 {
                "She took the TK train north.\n"
            } else {
                "Quiet water along the bank.\n"
            };
            std::fs::write(ch_dir.join("01-Scene.md"), text).unwrap();
        }
        let project = grimoire_core::project::Project::load(&proj_dir).unwrap();
        let mut app = App::new(project).unwrap();
        app.open_export_ready();
        (dir, app)
    }

    #[test]
    fn cr260_backspace_on_an_untouched_number_keeps_it_and_typing_appends() {
        let (_dir, mut app) = make_app(1, false);
        if let Overlay::Export { sel, .. } = &mut app.overlay {
            *sel = FORMATS + 1;
        }
        app.on_export_key(Key::Right);
        let shown = |app: &App| match &app.overlay {
            Overlay::Export { sample, .. } => sample.1.trim_end_matches('\0').to_string(),
            _ => panic!("expected export overlay"),
        };
        let default = shown(&app);
        assert!(!default.is_empty());
        app.on_export_key(Key::Backspace);
        assert_eq!(shown(&app), default, "one Backspace only marks it changed");
        app.on_export_key(Key::Char('5'));
        assert_eq!(
            shown(&app),
            format!("{default}5"),
            "typing then goes on the end"
        );
    }

    #[test]
    fn nrev_140_003_how_much_replaces_default_only_on_first_keystroke() {
        let (_dir, mut app) = make_app(1, false);
        let how_much = FORMATS + 1;
        if let Overlay::Export { sel, .. } = &mut app.overlay {
            *sel = how_much;
        }

        // First chapters: Right, 3, 2 -> Scope::first(32).
        app.on_export_key(Key::Right);
        app.on_export_key(Key::Char('3'));
        app.on_export_key(Key::Char('2'));
        let scope = match &app.overlay {
            Overlay::Export { sample, .. } => crate::app::sample_scope(sample).unwrap(),
            _ => panic!("expected export overlay"),
        };
        assert_eq!(
            scope,
            Scope::first(32),
            "Right, 3, 2 must mean first 32 chapters"
        );

        // Range: Right, 1, -, 3, 2 -> Chapters { from: 1, to: 32 }.
        app.on_export_key(Key::Right);
        for c in ['1', '-', '3', '2'] {
            app.on_export_key(Key::Char(c));
        }
        let scope = match &app.overlay {
            Overlay::Export { sample, .. } => crate::app::sample_scope(sample).unwrap(),
            _ => panic!("expected export overlay"),
        };
        assert_eq!(
            scope,
            Scope::Chapters { from: 1, to: 32 },
            "range 1-32 must not collapse to chapter 2"
        );

        // Words: Right, 1, 0, 0, 0, 0, 0 -> Words(100_000).
        app.on_export_key(Key::Right);
        for c in ['1', '0', '0', '0', '0', '0'] {
            app.on_export_key(Key::Char(c));
        }
        let scope = match &app.overlay {
            Overlay::Export { sample, .. } => crate::app::sample_scope(sample).unwrap(),
            _ => panic!("expected export overlay"),
        };
        assert_eq!(
            scope,
            Scope::Words(100_000),
            "100000 words must not collapse to 0"
        );
    }

    fn render_export(app: &App) -> String {
        render_export_at(app, 80)
    }

    fn render_export_at(app: &App, width: u16) -> String {
        let backend = TestBackend::new(width, 24);
        let mut terminal = Terminal::new(backend).unwrap();
        let theme = crate::theme::default_theme();
        terminal
            .draw(|f| draw_export(f, app, f.area(), &theme))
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
    }

    #[test]
    fn nrev_140_004_tk_warning_is_visible_at_80x24_with_12_parts() {
        for start_on_button in [false, true] {
            let (dir, mut app) = make_app(12, true);
            let export_dir = dir.path().join("project/exports");
            if let Overlay::Export { sel, parts, .. } = &mut app.overlay {
                if start_on_button {
                    *sel = FORMATS + parts.len() + 4;
                } else {
                    *sel = 0; // Word row
                }
            }
            app.on_export_key(Key::Char('x'));
            assert!(
                !export_dir.exists() || std::fs::read_dir(&export_dir).unwrap().next().is_none(),
                "first x press with a TK must not write any export files"
            );
            let screen = render_export(&app);
            assert!(
                screen.contains("TK is still in the text"),
                "TK warning must be visible at 80x24 with 12 parts (start_on_button={start_on_button}):\n{screen}"
            );
            let narrow = render_export_at(&app, 68);
            assert!(
                narrow.contains("Esc, then Ctrl-T on the writing desk"),
                "how to find the TKs stays visible at 68 columns:\n{narrow}"
            );
        }
    }
}
