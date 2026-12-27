//! What WrOS adds to Export for readers: the details of an MLA 9 paper, and
//! the review of what's going out before anything is written.

use super::*;
use ratatui::widgets::Wrap;

/// The rows of a paper's details: which layout, and the five lines of its
/// heading, each with what's in an empty one and what's said about it.
const LAYOUTS: [&str; 2] = ["Manuscript", "MLA 9 paper"];
const PAPER: [(&str, &str, &str); 5] = [
    (
        "Your name",
        "Alex Writer",
        "The first line of the heading, the way you sign a paper.",
    ),
    (
        "Running surname",
        "Writer",
        "At the top right of every page, before the page number.",
    ),
    (
        "Instructor",
        "Professor Gray",
        "Whose class it's for, on the second line.",
    ),
    ("Course", "English 101", "On the third line of the heading."),
    (
        "Date",
        "22 November 2026",
        "On the last line of the heading: the day, the month, the year.",
    ),
];

/// Whether a row is typed on, and not the choice of a layout.
pub(super) fn typed_in(field: usize) -> bool {
    field > 0
}

impl App {
    pub(crate) fn open_paper_details(&mut self, back: Option<Box<Overlay>>) {
        use grimoire_core::{project_files, sync::Fingerprint};
        let path = project_files::path(&self.project.root, project_files::FileKind::Settings);
        let mut details = self.project.meta.mla.clone();
        if details.name.is_empty() {
            details.name.clone_from(&self.project.meta.author);
        }
        self.caret = None;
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
        if kit::next_row(key, field, PAPER.len() + 1, &mut self.caret) {
            return;
        }
        match key {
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
                        self.msg = "paper details saved".into();
                    }
                    Err(e) => self.msg = format!("{e:#}"),
                }
            }
            _ if typed_in(*field) => {
                let value = mla_field(details, *field);
                line::edit(value, &mut self.caret, key, 256, |c| !c.is_control());
            }
            _ => {}
        }
    }

    pub(super) fn open_export_review(&mut self) {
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
    let mut rows = vec![kit::Row {
        label: "Layout",
        value: kit::Value::OneOf(&LAYOUTS, Some(usize::from(*enabled))),
        about: "How the Word and PDF pages are set: a manuscript for editors, or an MLA 9 paper.",
    }];
    for ((label, ghost, about), (_, value)) in PAPER.into_iter().zip(details.fields()) {
        rows.push(kit::Row {
            label,
            value: kit::Value::words(value, ghost),
            about,
        });
    }
    kit::Form {
        title: "MLA 9 PAPER DETAILS",
        says: "The heading of a paper for a class. The project's title goes under it.",
        rows,
        sel: *field,
        enter: "save",
        esc: "cancel",
        width: 78,
    }
    .draw(f, app, area, t);
}

/// A key while the review is up: it reads on, and Esc goes back to the box.
pub(super) fn read_review(showing: &mut Option<crate::app::ExportReview>, key: Key) {
    let Some(review) = showing else { return };
    let last = review.max_scroll.get();
    review.scroll = review.scroll.min(last);
    review.scroll = match key {
        Key::Esc => {
            *showing = None;
            return;
        }
        Key::Down | Key::Char('j') => review.scroll.saturating_add(1).min(last),
        Key::Up | Key::Char('k') => review.scroll.saturating_sub(1),
        Key::PageDown => review.scroll.saturating_add(8).min(last),
        Key::PageUp => review.scroll.saturating_sub(8),
        Key::Home => 0,
        Key::End => last,
        _ => return,
    };
}

/// What the review found, over the whole box.
pub(super) fn draw_review(f: &mut Frame, area: Rect, review: &crate::app::ExportReview, t: &Theme) {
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
}

#[test]
fn r2_box_review_up() {
    let mut showing = Some(crate::app::ExportReview {
        lines: vec![],
        scroll: 100,
        max_scroll: 10.into(),
    });
    read_review(&mut showing, Key::Up);
    assert_eq!(showing.unwrap().scroll, 9);
}
