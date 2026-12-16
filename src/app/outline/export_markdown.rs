//! App-side flow for Brain Markdown export (`File › Export Markdown…` and
//! `Ctrl-K` › `Export Markdown…`).
//!
//! Prompts for a destination folder pre-filled with
//! `~/Documents/Copies/Commonplace-markdown-YYYY-MM-DD`, refuses paths that
//! overlap the live Commonplace folder or the open project folder, refuses a
//! non-empty folder that is not an earlier export, asks before replacing an
//! earlier export, runs the export on a background
//! thread with `CancelHandle` support, and reports completion counts.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;

use chrono::Local;
use grimoire_brain::bounded_store::{resolve_export_destination, validate_export_destination};
use grimoire_brain::graph::markdown::{
    EXPORT_MARKER, ExportError, ExportOptions, ExportReport, LatestBeforeExport,
    earlier_export_latest, holds_interrupted_export_backup,
};
use grimoire_brain::graph::query::CancelHandle;
use grimoire_core::editor::Editor;
use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::Line;
use ratatui::widgets::{Block, Padding, Paragraph, Wrap};

use super::super::App;
use super::{DeskView, draw_draft};

pub(super) enum MarkdownExportState {
    Prompt {
        editor: Editor,
        error: Option<String>,
    },
    ConfirmReplace {
        destination: PathBuf,
        /// What `LATEST.txt` said when the question was asked, so agreeing
        /// replaces that export and never one published since.
        latest: LatestBeforeExport,
    },
    Running {
        destination: PathBuf,
        cancel: CancelHandle,
        rx: Receiver<Result<ExportReport, ExportError>>,
        cancelling: bool,
    },
}

impl MarkdownExportState {
    pub(super) fn is_modal(&self) -> bool {
        matches!(self, Self::Prompt { .. } | Self::ConfirmReplace { .. })
    }

    pub(super) fn has_editor(&self) -> bool {
        matches!(self, Self::Prompt { .. })
    }

    pub(super) fn is_running(&self) -> bool {
        matches!(self, Self::Running { .. })
    }

    pub(super) fn paste(&mut self, text: &str) -> bool {
        if let Self::Prompt { editor, error } = self {
            let clean = text.replace(['\r', '\n'], "");
            if !clean.is_empty() {
                editor.delete_selection();
                editor.insert_str(&clean);
                *error = None;
            }
            true
        } else {
            false
        }
    }
}

pub(super) fn default_export_path() -> String {
    format!(
        "~/Documents/Copies/Commonplace-markdown-{}",
        Local::now().format("%Y-%m-%d")
    )
}

fn expand_destination(raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed == "~" {
        return Some(crate::home());
    }
    if let Some(rest) = trimmed.strip_prefix("~/") {
        return Some(crate::home().join(rest));
    }
    let path = Path::new(trimmed);
    if path.is_absolute() {
        Some(path.to_path_buf())
    } else {
        Some(crate::home().join(path))
    }
}

fn dir_is_non_empty(path: &Path) -> io::Result<bool> {
    if !path.exists() || !path.is_dir() {
        return Ok(false);
    }
    Ok(fs::read_dir(path)?.next().is_some())
}

/// The exporter replaces only a folder it made itself, which carries its
/// marker file. Any other non-empty folder holds the writer's own files.
fn is_earlier_export(path: &Path) -> bool {
    path.join(EXPORT_MARKER)
        .symlink_metadata()
        .is_ok_and(|meta| meta.is_file())
}

fn plural(count: usize, singular: &str, plural: &str) -> String {
    if count == 1 {
        format!("1 {singular}")
    } else {
        format!("{count} {plural}")
    }
}

fn format_completion(report: &ExportReport) -> String {
    format!(
        "Exported Markdown · {}, {}, {}, {} -> {}",
        plural(report.files.len(), "file", "files"),
        plural(report.canonical_items, "item", "items"),
        plural(
            report.shared_references,
            "shared reference",
            "shared references"
        ),
        plural(report.unfiled_items, "unfiled item", "unfiled items"),
        report.published_dir.display()
    )
}

impl App {
    /// Open the destination prompt for **Export Markdown…**.
    pub fn open_brain_markdown_export(&mut self) {
        if let Some(MarkdownExportState::Running { cancelling, .. }) =
            &self.commonplace.markdown_export
        {
            self.msg = if *cancelling {
                "Markdown export is cancelling…".into()
            } else {
                "Markdown export is already running · Esc to cancel.".into()
            };
            return;
        }
        if self.desk_view != DeskView::Outline {
            self.switch_desk_view(DeskView::Outline);
        }
        if self.commonplace.store.is_none() {
            if self.msg.is_empty() {
                self.msg = "Could not open Commonplace for Markdown export.".into();
            }
            return;
        }
        let mut editor = Editor::from_text(&default_export_path());
        editor.scene_end();
        self.commonplace.markdown_export = Some(MarkdownExportState::Prompt {
            editor,
            error: None,
        });
        self.msg.clear();
    }

    /// Poll a background Markdown export and report completion, cancellation, or error.
    pub(super) fn poll_brain_markdown_export(&mut self) {
        let outcome = match &self.commonplace.markdown_export {
            Some(MarkdownExportState::Running {
                destination, rx, ..
            }) => match rx.try_recv() {
                Ok(result) => Some((destination.clone(), Ok(result))),
                Err(TryRecvError::Disconnected) => Some((destination.clone(), Err(()))),
                Err(TryRecvError::Empty) => None,
            },
            _ => None,
        };
        let Some((_destination, received)) = outcome else {
            return;
        };
        self.commonplace.markdown_export = None;
        match received {
            Ok(Ok(report)) => {
                self.msg = format_completion(&report);
            }
            Ok(Err(ExportError::Cancelled)) => {
                self.msg =
                    "Markdown export cancelled. Any earlier export was left untouched.".into();
            }
            Ok(Err(err)) => {
                self.msg = format!("Markdown export failed · {err}");
            }
            Err(()) => {
                self.msg = "Markdown export stopped unexpectedly.".into();
            }
        }
    }

    /// Handle keys when a Markdown export prompt, replace confirmation, or
    /// cancellable background export is active. Returns `true` if consumed.
    pub(super) fn on_brain_markdown_export_key(&mut self, key: KeyEvent) -> bool {
        let Some(state) = self.commonplace.markdown_export.take() else {
            return false;
        };
        match state {
            MarkdownExportState::Prompt {
                mut editor,
                mut error,
            } => {
                if key.modifiers == KeyModifiers::CONTROL {
                    match key.code {
                        KeyCode::Char('a') => editor.select_all(),
                        KeyCode::Char('v') => {
                            let clip = self.clipboard_text().replace(['\r', '\n'], "");
                            if !clip.is_empty() {
                                editor.delete_selection();
                                editor.insert_str(&clip);
                                error = None;
                            }
                        }
                        _ => {}
                    }
                } else if key.modifiers.difference(KeyModifiers::SHIFT).is_empty() {
                    match key.code {
                        KeyCode::Esc => {
                            self.msg = "Markdown export cancelled.".into();
                            return true;
                        }
                        KeyCode::Enter => {
                            let raw = editor.text();
                            // Check and use the folder the export will really
                            // write to, so a path such as `missing/../out`
                            // still asks before replacing an earlier export.
                            let resolved = expand_destination(&raw).map(|typed| {
                                resolve_export_destination(&typed).map_err(|err| err.to_string())
                            });
                            let failure = match resolved {
                                None => Some("Enter a destination folder path.".to_owned()),
                                Some(Err(reason)) => Some(reason),
                                Some(Ok(destination)) => {
                                    match self.validate_brain_markdown_destination(&destination) {
                                        Err(reason) => Some(reason),
                                        Ok(()) => {
                                            let asks =
                                                dir_is_non_empty(&destination).map(|non_empty| {
                                                    if non_empty {
                                                        is_earlier_export(&destination)
                                                            .then_some(true)
                                                    } else {
                                                        // An earlier export that an
                                                        // interrupted export left aside is
                                                        // put back and then replaced, so
                                                        // ask first here too.
                                                        Some(holds_interrupted_export_backup(
                                                            &destination,
                                                        ))
                                                    }
                                                });
                                            match asks.and_then(|asks| match asks {
                                                None => Ok((None, LatestBeforeExport::Unchecked)),
                                                Some(asks) => earlier_export_latest(&destination)
                                                    .map(|latest| (Some(asks), latest)),
                                            }) {
                                                Ok((None, _)) => Some(
                                                    "That folder already holds files that are not a Markdown export. Choose an empty or new folder."
                                                        .to_owned(),
                                                ),
                                                Ok((Some(true), latest)) => {
                                                    self.msg.clear();
                                                    self.commonplace.markdown_export =
                                                        Some(MarkdownExportState::ConfirmReplace {
                                                            destination,
                                                            latest,
                                                        });
                                                    return true;
                                                }
                                                Ok((Some(false), latest)) => {
                                                    self.start_brain_markdown_export(
                                                        destination,
                                                        latest,
                                                    );
                                                    return true;
                                                }
                                                Err(err) => {
                                                    Some(format!("Could not read that folder: {err}"))
                                                }
                                            }
                                        }
                                    }
                                }
                            };
                            if let Some(msg) = failure {
                                self.msg = format!("Cannot export there · {msg}");
                                error = Some(msg);
                            }
                        }
                        KeyCode::Left => editor.left(),
                        KeyCode::Right => editor.right(),
                        KeyCode::Home => editor.scene_start(),
                        KeyCode::End => editor.scene_end(),
                        KeyCode::Backspace => {
                            if !editor.delete_selection() {
                                editor.backspace();
                            }
                            error = None;
                        }
                        KeyCode::Delete => {
                            if !editor.delete_selection() {
                                editor.delete();
                            }
                            error = None;
                        }
                        KeyCode::Char(c) if !c.is_control() => {
                            editor.delete_selection();
                            editor.insert(c);
                            error = None;
                        }
                        _ => {}
                    }
                }
                self.commonplace.markdown_export =
                    Some(MarkdownExportState::Prompt { editor, error });
                true
            }
            MarkdownExportState::ConfirmReplace {
                destination,
                latest,
            } => {
                match key.code {
                    KeyCode::Enter => {
                        self.start_brain_markdown_export(destination, latest);
                    }
                    KeyCode::Esc => {
                        self.msg = "Markdown export cancelled.".into();
                    }
                    _ => {
                        self.commonplace.markdown_export =
                            Some(MarkdownExportState::ConfirmReplace {
                                destination,
                                latest,
                            });
                    }
                }
                true
            }
            MarkdownExportState::Running {
                destination,
                cancel,
                rx,
                mut cancelling,
            } => {
                if key.code == KeyCode::Esc && key.modifiers.is_empty() {
                    cancel.cancel();
                    cancelling = true;
                    self.msg = "Cancelling Markdown export…".into();
                    self.commonplace.markdown_export = Some(MarkdownExportState::Running {
                        destination,
                        cancel,
                        rx,
                        cancelling,
                    });
                    return true;
                }
                self.commonplace.markdown_export = Some(MarkdownExportState::Running {
                    destination,
                    cancel,
                    rx,
                    cancelling,
                });
                false
            }
        }
    }

    fn validate_brain_markdown_destination(&self, destination: &Path) -> Result<(), String> {
        let commonplace = self.commonplace.commonplace_path();
        let store_dir = commonplace.join("store");
        let files_dir = commonplace.join("files");
        let project_root = self.project.root.clone();
        let forbidden: [&Path; 4] = [
            commonplace.as_path(),
            store_dir.as_path(),
            files_dir.as_path(),
            project_root.as_path(),
        ];
        validate_export_destination(destination, &forbidden).map_err(|err| err.to_string())
    }

    /// Start the export to `destination`. It publishes only if `LATEST.txt`
    /// there still says `latest`, what it said when the writer chose the
    /// folder, so it never replaces an export they were not asked about.
    fn start_brain_markdown_export(&mut self, destination: PathBuf, latest: LatestBeforeExport) {
        if let Err(reason) = self.validate_brain_markdown_destination(&destination) {
            self.msg = format!("Cannot export there · {reason}");
            return;
        }
        let Some(store) = self.commonplace.store.as_mut() else {
            self.msg = "Could not open Commonplace for Markdown export.".into();
            return;
        };
        let project_root = self.project.root.clone();
        let options = ExportOptions {
            latest_before: latest,
            ..ExportOptions::default()
        };
        let prepared = match store.prepare_markdown_export(
            &destination,
            &options,
            &[project_root.as_path()],
        ) {
            Ok(prepared) => prepared,
            Err(err) => {
                self.msg = format!("Cannot export there · {err}");
                return;
            }
        };
        let cancel = CancelHandle::default();
        let worker_cancel = cancel.clone();
        let (tx, rx) = mpsc::channel();
        if let Err(err) = thread::Builder::new()
            .name("brain-markdown-export".into())
            .spawn(move || {
                let result = prepared.run(&worker_cancel);
                let _ = tx.send(result);
            })
        {
            self.msg = format!("Markdown export failed · {err}");
            return;
        }
        self.commonplace.markdown_export = Some(MarkdownExportState::Running {
            destination,
            cancel,
            rx,
            cancelling: false,
        });
        self.msg = "Exporting Markdown… · Esc to cancel.".into();
    }
}

/// Draw the Markdown export prompt or non-empty replace confirmation inside the
/// Outline pane. Returns `true` if a modal view was drawn.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_markdown_export(
    f: &mut Frame,
    state: &mut MarkdownExportState,
    body: Rect,
    keys: Rect,
    text: Style,
    dim: Style,
    accent: Style,
    show_cursor: bool,
) -> bool {
    match state {
        MarkdownExportState::Prompt { editor, error } => {
            let err_rows = u16::from(error.is_some());
            let [hint, err_area, input] = Layout::vertical([
                Constraint::Length(1),
                Constraint::Length(err_rows),
                Constraint::Min(0),
            ])
            .areas(body);
            f.render_widget(Line::styled(" Export Markdown to folder:", dim), hint);
            if let Some(err) = error {
                f.render_widget(Line::styled(format!(" {err}"), accent), err_area);
            }
            draw_draft(f, editor, input, text, show_cursor);
            f.render_widget(Line::styled(" Enter Export   Esc Cancel", dim), keys);
            true
        }
        MarkdownExportState::ConfirmReplace { destination, .. } => {
            let inner = Block::new().padding(Padding::horizontal(1)).inner(body);
            let lines = vec![
                Line::styled("Replace existing folder?", accent),
                Line::styled(destination.display().to_string(), text),
                Line::styled(
                    "That folder holds an earlier Markdown export. Press Enter to replace it with this one, or Esc to cancel.",
                    text,
                ),
            ];
            f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: true }), inner);
            f.render_widget(Line::styled(" Enter Replace   Esc Cancel", dim), keys);
            true
        }
        MarkdownExportState::Running { .. } => false,
    }
}
