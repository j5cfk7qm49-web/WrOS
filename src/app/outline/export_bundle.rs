//! In-app "Export WrOS library…" prompt and background export worker.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};

use chrono::{Local, NaiveDate};
use grimoire_brain::bounded_store::bundle::{
    ExportOptions, ExportReport, export_library_dir_checked, path_is_inside,
};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph};

use super::migrate_commonplace;
use crate::app::{App, Key, Overlay};
use crate::theme::Theme;

pub(super) struct BundleExportJob {
    rx: Receiver<Result<ExportReport, String>>,
}

/// Choose `Commonplace-bundle-YYYY-MM-DD`, adding `-2`, `-3`, ... when that
/// folder already exists.
pub(crate) fn default_bundle_destination(copies_dir: &Path, date: NaiveDate) -> PathBuf {
    let base = format!("Commonplace-bundle-{}", date.format("%Y-%m-%d"));
    let first = copies_dir.join(&base);
    if first.symlink_metadata().is_err() {
        return first;
    }
    let mut suffix = 2u32;
    loop {
        let candidate = copies_dir.join(format!("{base}-{suffix}"));
        if candidate.symlink_metadata().is_err() {
            return candidate;
        }
        suffix = suffix.saturating_add(1);
    }
}

fn expand_destination(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("~/") {
        crate::home().join(rest)
    } else if trimmed == "~" {
        crate::home()
    } else {
        PathBuf::from(trimmed)
    }
}

fn display_path(path: &Path) -> String {
    let home = crate::home();
    if let Ok(rel) = path.strip_prefix(&home) {
        format!("~/{}", rel.display())
    } else {
        path.display().to_string()
    }
}

pub(crate) fn format_completion_message(report: &ExportReport) -> String {
    let frontier = &report.manifest.frontier;
    let blob_word = if report.included_blobs.len() == 1 {
        "blob"
    } else {
        "blobs"
    };
    if report.missing_blobs.is_empty() {
        format!(
            "Exported WrOS library to {} ({} {blob_word}, 0 missing; {} edits, {} graph commands, {} frontier tips).",
            display_path(&report.bundle_dir),
            report.included_blobs.len(),
            frontier.legacy_edit_count,
            frontier.graph_command_count,
            frontier.tips.len(),
        )
    } else {
        let hashes: Vec<&str> = report
            .missing_blobs
            .iter()
            .map(|blob| blob.sha256.as_str())
            .collect();
        format!(
            "Exported WrOS library to {} ({} {blob_word}, {} missing: {}; {} edits, {} graph commands, {} frontier tips).",
            display_path(&report.bundle_dir),
            report.included_blobs.len(),
            report.missing_blobs.len(),
            hashes.join(", "),
            frontier.legacy_edit_count,
            frontier.graph_command_count,
            frontier.tips.len(),
        )
    }
}

impl App {
    pub(crate) fn open_export_wros_library(&mut self) {
        if self.commonplace.bundle_export_job.is_some() {
            self.msg = "A WrOS library export is already running.".into();
            return;
        }
        let copies_dir = self.commonplace.bundle_copies_dir();
        let suggested = default_bundle_destination(&copies_dir, Local::now().date_naive());
        self.overlay = Overlay::ExportWrosLibrary {
            buf: display_path(&suggested),
        };
        self.caret = None;
    }

    pub(crate) fn on_export_wros_library_key(&mut self, key: Key) {
        let Overlay::ExportWrosLibrary { buf } = &mut self.overlay else {
            return;
        };
        match key {
            Key::Esc => {
                self.overlay = Overlay::None;
            }
            Key::Enter => {
                let raw = buf.trim().to_owned();
                if raw.is_empty() {
                    self.msg = "Choose a new folder for the WrOS library export.".into();
                    return;
                }
                let destination = expand_destination(&raw);
                let live = self.commonplace.commonplace_path();
                if let Err(error) = migrate_commonplace(&live) {
                    self.msg = format!("Couldn't prepare Commonplace: {error}");
                    return;
                }
                if !live.join("store/journal").is_dir() {
                    self.msg = "Nothing in Commonplace to export yet.".into();
                    return;
                }
                if destination.symlink_metadata().is_ok() {
                    self.msg = "That folder already exists. Choose a new folder name.".into();
                    return;
                }
                match path_is_inside(&destination, &live) {
                    Ok(true) => {
                        self.msg = "Choose a folder outside your Commonplace library.".into();
                        return;
                    }
                    Ok(false) => {}
                    Err(error) => {
                        self.msg = format!("Couldn't check destination folder: {error}");
                        return;
                    }
                }
                self.overlay = Overlay::None;
                self.msg = format!("Exporting WrOS library to {}…", display_path(&destination));
                let (tx, rx) = mpsc::channel();
                std::thread::spawn(move || {
                    let outcome =
                        export_library_dir_checked(&live, &destination, &ExportOptions::default())
                            .map_err(|error| error.to_string());
                    let _ = tx.send(outcome);
                });
                self.commonplace.bundle_export_job = Some(BundleExportJob { rx });
            }
            other => {
                edit_line(buf, &mut self.caret, other, 240);
            }
        }
    }

    pub fn tick_wros_bundle_export(&mut self) {
        let Some(job) = &self.commonplace.bundle_export_job else {
            return;
        };
        match job.rx.try_recv() {
            Ok(Ok(report)) => {
                self.commonplace.bundle_export_job = None;
                self.msg = format_completion_message(&report);
            }
            Ok(Err(error)) => {
                self.commonplace.bundle_export_job = None;
                self.msg = format!("WrOS library export failed: {error}");
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => {
                self.commonplace.bundle_export_job = None;
                self.msg = "WrOS library export stopped unexpectedly.".into();
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn bundle_export_running(&self) -> bool {
        self.commonplace.bundle_export_job.is_some()
    }
}

pub(crate) fn draw_export_wros_library(f: &mut Frame, app: &App, area: Rect, t: &Theme) {
    let Overlay::ExportWrosLibrary { buf } = &app.overlay else {
        return;
    };
    let width = area.width.min(68);
    let height = 8u16.min(area.height);
    let x = area.x + area.width.saturating_sub(width) / 2;
    let y = area.y + area.height.saturating_sub(height) / 2;
    let box_area = Rect::new(x, y, width, height);

    f.render_widget(Clear, box_area);
    let block = Block::default()
        .title(" EXPORT WROS LIBRARY ")
        .borders(Borders::ALL)
        .border_style(Style::default().fg(t.accent))
        .style(t.bg.map_or_else(
            || Style::default().fg(t.text),
            |bg| Style::default().bg(bg).fg(t.text),
        ));
    let inner = block.inner(box_area);
    f.render_widget(block, box_area);

    let dest = expand_destination(buf);
    let live = app.commonplace.commonplace_path();
    let status_line = if buf.trim().is_empty() {
        Line::from(Span::styled(
            " Choose a new folder for the bundle.",
            Style::default().fg(t.dim),
        ))
    } else if dest.symlink_metadata().is_ok() {
        Line::from(Span::styled(
            " That folder already exists. Choose a new folder name.",
            Style::default().fg(t.warn),
        ))
    } else if path_is_inside(&dest, &live).unwrap_or(false) {
        Line::from(Span::styled(
            " Choose a folder outside your Commonplace library.",
            Style::default().fg(t.warn),
        ))
    } else {
        Line::from(Span::styled(
            " Writes a new versioned WrOS library folder.",
            Style::default().fg(t.dim),
        ))
    };

    let inner_w = usize::from(inner.width.saturating_sub(2)).max(1);
    let chars: Vec<char> = buf.chars().collect();
    let caret = app.caret.unwrap_or(chars.len()).min(chars.len());
    let start = caret.saturating_sub(inner_w.saturating_sub(1));
    let shown: String = chars.iter().skip(start).take(inner_w).collect();

    let lines = vec![
        Line::from(Span::styled(
            " New folder for the WrOS library bundle:",
            Style::default().fg(t.text),
        )),
        Line::from(vec![
            Span::raw(" "),
            Span::styled(
                shown,
                Style::default()
                    .fg(t.accent)
                    .add_modifier(Modifier::UNDERLINED),
            ),
        ]),
        Line::from(""),
        status_line,
        Line::from(Span::styled(
            " ↵ export   esc cancel",
            Style::default().fg(t.dim),
        )),
    ];
    f.render_widget(Paragraph::new(lines), inner);
    if inner.height >= 2 && inner.width >= 2 {
        let cursor_col = u16::try_from(caret.saturating_sub(start)).unwrap_or(0);
        f.set_cursor_position((
            inner.x + 1 + cursor_col.min(inner.width.saturating_sub(2)),
            inner.y + 1,
        ));
    }
}

fn edit_line(buf: &mut String, caret: &mut Option<usize>, key: Key, cap: usize) {
    let len = buf.chars().count();
    let at = caret.unwrap_or(len).min(len);
    let byte = |s: &str, i: usize| s.char_indices().nth(i).map_or(s.len(), |(b, _)| b);
    let to = match key {
        Key::Char(c) if !c.is_control() => {
            if len < cap {
                buf.insert(byte(buf, at), c);
                at + 1
            } else {
                at
            }
        }
        Key::Backspace if at > 0 => {
            buf.remove(byte(buf, at - 1));
            at - 1
        }
        Key::Delete if at < len => {
            buf.remove(byte(buf, at));
            at
        }
        Key::Left => at.saturating_sub(1),
        Key::Right => (at + 1).min(len),
        Key::Home => 0,
        Key::End => len,
        _ => return,
    };
    *caret = (to < buf.chars().count()).then_some(to);
}
