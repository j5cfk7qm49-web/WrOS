//! App-side flow for Brain Markdown export (`File › Export Markdown…` and
//! `Ctrl-K` › `Export Markdown…`).
//!
//! Prompts for a destination folder pre-filled with
//! `~/Documents/Copies/Commonplace-markdown-YYYY-MM-DD`, refuses paths that
//! overlap the live Commonplace folder or the open project folder, refuses a
//! non-empty folder that is not an earlier export, asks before replacing an
//! earlier export, runs the export on a background
//! thread with `CancelHandle` support, and reports completion counts.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering, fence};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;

use chrono::Local;
use grimoire_brain::bounded_store::{resolve_export_destination, validate_export_destination};
use grimoire_brain::graph::markdown::{
    DestinationCheck, ExportConsent, ExportError, ExportOptions, ExportReport,
    inspect_export_destination,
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
        editor: Box<Editor>,
        error: Option<String>,
    },
    ConfirmReplace {
        destination: PathBuf,
        /// The exact folder identity, `LATEST.txt` pointer, and named
        /// `export-NNNN` folder identity recorded when the question was asked.
        consent: ExportConsent,
    },
    Running {
        destination: PathBuf,
        cancel: CancelHandle,
        /// Set to `true` by the worker immediately before the atomic
        /// `LATEST.txt` rename, after which `Esc` can no longer stop it.
        committing: Arc<AtomicBool>,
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
        match self {
            Self::Prompt { editor, error } => {
                let clean = text.replace(['\r', '\n'], "");
                if !clean.is_empty() {
                    editor.delete_selection();
                    editor.insert_str(&clean);
                    *error = None;
                }
                true
            }
            Self::ConfirmReplace { .. } => true,
            Self::Running { .. } => false,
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
        if let Some(MarkdownExportState::Running {
            cancelling,
            committing,
            ..
        }) = &self.commonplace.markdown_export
        {
            self.msg = if committing.load(Ordering::SeqCst) {
                "Finishing Markdown export…".into()
            } else if *cancelling {
                "Markdown export is cancelling…".into()
            } else {
                "Markdown export is already running · Esc in Outline to cancel.".into()
            };
            return;
        }
        if self.desk_view != DeskView::Outline {
            self.switch_desk_view(DeskView::Outline);
            if self.desk_view != DeskView::Outline {
                return;
            }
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
            editor: Box::new(editor),
            error: None,
        });
        self.msg.clear();
    }

    /// Poll a background Markdown export and report completion, cancellation, or error.
    pub(super) fn poll_brain_markdown_export(&mut self) {
        let mut is_committing = false;
        let outcome = match &self.commonplace.markdown_export {
            Some(MarkdownExportState::Running {
                destination,
                committing,
                rx,
                ..
            }) => match rx.try_recv() {
                Ok(result) => Some((destination.clone(), Ok(result))),
                Err(TryRecvError::Disconnected) => Some((destination.clone(), Err(()))),
                Err(TryRecvError::Empty) => {
                    is_committing = committing.load(Ordering::SeqCst);
                    None
                }
            },
            _ => None,
        };
        let Some((destination, received)) = outcome else {
            if is_committing {
                self.msg = "Finishing Markdown export…".into();
            }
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
                let replaced = err.is_replaced_after_choice();
                self.msg = format!("Markdown export failed · {err}");
                if replaced
                    && self.desk_view == DeskView::Outline
                    && !self.has_active_desk_editor()
                    && let Ok(DestinationCheck::NeedsConfirm(consent)) =
                        inspect_export_destination(&destination)
                {
                    self.commonplace.markdown_export = Some(MarkdownExportState::ConfirmReplace {
                        destination,
                        consent,
                    });
                }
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
                        KeyCode::Char('z') => {
                            editor.undo();
                            error = None;
                        }
                        KeyCode::Char('y') => {
                            editor.redo();
                            error = None;
                        }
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
                                            // Inspect once so the decision and the recorded
                                            // folder + export identity cannot drift apart.
                                            match inspect_export_destination(&destination) {
                                                Ok(DestinationCheck::NeedsConfirm(consent)) => {
                                                    self.msg.clear();
                                                    self.commonplace.markdown_export =
                                                        Some(MarkdownExportState::ConfirmReplace {
                                                            destination,
                                                            consent,
                                                        });
                                                    return true;
                                                }
                                                Ok(DestinationCheck::Ready(consent)) => {
                                                    #[cfg(test)]
                                                    if let Some(hook) =
                                                        test_hooks::take_before_no_confirm_start()
                                                    {
                                                        hook(&destination);
                                                    }
                                                    self.start_brain_markdown_export(
                                                        destination,
                                                        consent,
                                                    );
                                                    return true;
                                                }
                                                Err(ExportError::InvalidDestination(reason)) => {
                                                    if reason.contains("already holds files that are not a Markdown export") {
                                                        Some(
                                                            "That folder already holds files that are not a Markdown export. Choose an empty or new folder."
                                                                .to_owned(),
                                                        )
                                                    } else {
                                                        Some(reason)
                                                    }
                                                }
                                                Err(err) => Some(format!(
                                                    "Could not read that folder: {err}"
                                                )),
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
                consent,
            } => {
                match key.code {
                    KeyCode::Enter => {
                        self.start_brain_markdown_export(destination, consent);
                    }
                    KeyCode::Esc => {
                        self.msg = "Markdown export cancelled.".into();
                    }
                    _ => {
                        self.commonplace.markdown_export =
                            Some(MarkdownExportState::ConfirmReplace {
                                destination,
                                consent,
                            });
                    }
                }
                true
            }
            MarkdownExportState::Running {
                destination,
                cancel,
                committing,
                rx,
                mut cancelling,
            } => {
                if key.code == KeyCode::Esc && key.modifiers.is_empty() {
                    if committing.load(Ordering::SeqCst) {
                        self.msg = "Finishing Markdown export…".into();
                    } else {
                        cancel.cancel();
                        fence(Ordering::SeqCst);
                        if committing.load(Ordering::SeqCst) {
                            self.msg = "Finishing Markdown export…".into();
                        } else {
                            cancelling = true;
                            self.msg = "Cancelling Markdown export…".into();
                        }
                    }
                    self.commonplace.markdown_export = Some(MarkdownExportState::Running {
                        destination,
                        cancel,
                        committing,
                        rx,
                        cancelling,
                    });
                    return true;
                }
                self.commonplace.markdown_export = Some(MarkdownExportState::Running {
                    destination,
                    cancel,
                    committing,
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

    /// Start the export to `destination`. It publishes only if the chosen
    /// folder, `LATEST.txt`, and the `export-NNNN` folder it names still match
    /// `consent` recorded when the writer chose the folder.
    fn start_brain_markdown_export(&mut self, destination: PathBuf, consent: ExportConsent) {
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
            consent: Some(consent),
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
        let committing = Arc::new(AtomicBool::new(false));
        let worker_committing = Arc::clone(&committing);
        let (tx, rx) = mpsc::channel();
        if let Err(err) = thread::Builder::new()
            .name("brain-markdown-export".into())
            .spawn(move || {
                let result = prepared.run_tracking_commit(&worker_cancel, Some(&worker_committing));
                let _ = tx.send(result);
            })
        {
            self.msg = format!("Markdown export failed · {err}");
            return;
        }
        self.commonplace.markdown_export = Some(MarkdownExportState::Running {
            destination,
            cancel,
            committing,
            rx,
            cancelling: false,
        });
        self.msg = "Exporting Markdown… · Esc in Outline to cancel.".into();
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

#[cfg(test)]
mod test_hooks {
    use std::cell::RefCell;
    use std::path::Path;

    type Hook = Box<dyn FnOnce(&Path)>;

    thread_local! {
        static BEFORE_NO_CONFIRM_START: RefCell<Option<Hook>> = const { RefCell::new(None) };
    }

    pub(super) fn set_before_no_confirm_start(hook: impl FnOnce(&Path) + 'static) {
        BEFORE_NO_CONFIRM_START.with(|slot| *slot.borrow_mut() = Some(Box::new(hook)));
    }

    pub(super) fn take_before_no_confirm_start() -> Option<Hook> {
        BEFORE_NO_CONFIRM_START.with(|slot| slot.borrow_mut().take())
    }
}

#[cfg(test)]
mod r129_tests {
    use super::*;

    #[test]
    fn r129_f1_ui_stops_claiming_esc_cancels_once_commit_starts() {
        let dir = tempfile::TempDir::new().unwrap();
        grimoire_core::project::scaffold(dir.path()).unwrap();
        let project = grimoire_core::project::Project::load(dir.path()).unwrap();
        let mut app = App::new(project).unwrap();
        let (_tx, rx) = mpsc::channel();
        let cancel = CancelHandle::default();
        let committing = Arc::new(AtomicBool::new(true));
        app.commonplace.markdown_export = Some(MarkdownExportState::Running {
            destination: dir.path().join("out"),
            cancel: cancel.clone(),
            committing,
            rx,
            cancelling: false,
        });
        app.msg = "Exporting Markdown… · Esc in Outline to cancel.".into();

        app.poll_brain_markdown_export();
        assert_eq!(app.msg, "Finishing Markdown export…");

        app.open_brain_markdown_export();
        assert_eq!(app.msg, "Finishing Markdown export…");

        let consumed =
            app.on_brain_markdown_export_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(consumed);
        assert_eq!(app.msg, "Finishing Markdown export…");
        assert!(
            !cancel.is_cancelled(),
            "Esc must not claim to cancel once commit rename has started"
        );
    }

    #[test]
    fn r135_c_no_confirm_export_through_ui_asks_again_when_newcomer_arrives() {
        use grimoire_brain::bounded_store::PagedBrain;
        use grimoire_brain::graph::markdown::latest_markdown_export;
        use std::time::{Duration, Instant};

        let dir = tempfile::TempDir::new().unwrap();
        let proj_dir = dir.path().join("project");
        std::fs::create_dir_all(&proj_dir).unwrap();
        grimoire_core::project::scaffold(&proj_dir).unwrap();
        let project = grimoire_core::project::Project::load(&proj_dir).unwrap();
        let mut app = App::new(project).unwrap();
        app.commonplace.set_paths(
            dir.path().join("Commonplace"),
            dir.path().join("cache-main"),
        );
        app.switch_desk_view(DeskView::Outline);

        let other_lib = dir.path().join("OtherCommonplace");
        let other_cache = dir.path().join("cache-other");

        let drive_no_confirm_race = |app: &mut App, dest: &Path, marker: &'static [u8]| {
            let lib = other_lib.clone();
            let cache = other_cache.clone();
            test_hooks::set_before_no_confirm_start(move |target: &Path| {
                let mut other = PagedBrain::open_library(&lib, &cache).unwrap();
                let report = other
                    .export_markdown(target, &ExportOptions::default(), &CancelHandle::default())
                    .unwrap();
                std::fs::write(report.published_dir.join("newcomer.txt"), marker).unwrap();
            });

            app.open_brain_markdown_export();
            assert!(matches!(
                app.commonplace.markdown_export,
                Some(MarkdownExportState::Prompt { .. })
            ));
            app.on_brain_markdown_export_key(KeyEvent::new(
                KeyCode::Char('a'),
                KeyModifiers::CONTROL,
            ));
            app.on_brain_markdown_export_key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE));
            for ch in dest.display().to_string().chars() {
                app.on_brain_markdown_export_key(KeyEvent::new(
                    KeyCode::Char(ch),
                    KeyModifiers::NONE,
                ));
            }
            // Enter inspects the destination -> Ready (no confirmation prompt)
            // -> hook publishes newcomer -> UI starts background export.
            app.on_brain_markdown_export_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
            assert!(
                matches!(
                    app.commonplace.markdown_export,
                    Some(MarkdownExportState::Running { .. })
                ),
                "expected export to start without confirmation, got msg={}",
                app.msg
            );

            let deadline = Instant::now() + Duration::from_secs(60);
            while app.commonplace.is_markdown_export_running() && Instant::now() < deadline {
                app.poll_brain_markdown_export();
                std::thread::sleep(Duration::from_millis(10));
            }
            app.poll_brain_markdown_export();
            assert!(
                !app.commonplace.is_markdown_export_running(),
                "export did not finish in time; msg={}",
                app.msg
            );
            assert!(
                app.msg.contains("Markdown export failed"),
                "expected failure message, got: {}",
                app.msg
            );
            assert_eq!(
                latest_markdown_export(dest).unwrap(),
                Some(dest.join("export-0001"))
            );
            assert_eq!(
                std::fs::read(dest.join("export-0001").join("newcomer.txt")).unwrap(),
                marker
            );
            assert!(
                matches!(
                    app.commonplace.markdown_export,
                    Some(MarkdownExportState::ConfirmReplace { ref destination, .. })
                        if destination == dest
                ),
                "expected ConfirmReplace prompt to appear after newcomer arrived; msg={}",
                app.msg
            );
            // Dismiss ConfirmReplace via Esc.
            app.on_brain_markdown_export_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
            assert!(app.commonplace.markdown_export.is_none());
        };

        // Case 1: missing destination.
        let dest_missing = dir.path().join("Copies").join("fresh-missing");
        drive_no_confirm_race(&mut app, &dest_missing, b"theirs-missing");

        // Case 2: empty destination.
        let dest_empty = dir.path().join("Copies").join("fresh-empty");
        std::fs::create_dir_all(&dest_empty).unwrap();
        drive_no_confirm_race(&mut app, &dest_empty, b"theirs-empty");
    }

    #[test]
    fn rc36_cr253_006_open_export_aborts_when_view_switch_is_blocked() {
        let dir = tempfile::TempDir::new().unwrap();
        grimoire_core::project::scaffold(dir.path()).unwrap();
        let project = grimoire_core::project::Project::load(dir.path()).unwrap();
        let mut app = App::new(project).unwrap();
        app.commonplace
            .set_paths(dir.path().join("Commonplace"), dir.path().join("cache"));
        app.switch_desk_view(DeskView::Outline);
        app.switch_desk_view(DeskView::Study);
        // Simulate a paired modal blocking view switch away from Study.
        app.pair.mode = crate::app::pair::Mode::Pair;
        app.open_help(None);
        app.open_brain_markdown_export();
        assert!(
            app.commonplace.markdown_export.is_none(),
            "Export Markdown prompt must not open when switch_desk_view(Outline) was blocked"
        );
    }

    #[test]
    fn rc36_cr253_019_paste_consumed_during_confirm_replace() {
        let dir = tempfile::TempDir::new().unwrap();
        let consent = match inspect_export_destination(dir.path()).unwrap() {
            DestinationCheck::Ready(c) | DestinationCheck::NeedsConfirm(c) => c,
        };
        let mut state = MarkdownExportState::ConfirmReplace {
            destination: dir.path().to_path_buf(),
            consent,
        };
        assert!(
            state.paste("should-not-leak"),
            "ConfirmReplace must consume paste events so they do not fall through"
        );
    }

    #[test]
    fn nrev_142_003_export_modal_owns_undo_and_redo() {
        let dir = tempfile::tempdir().unwrap();
        let mut app =
            crate::app::App::new(grimoire_core::project::Project::load(dir.path()).unwrap())
                .unwrap();
        let target = dir.path().join("export_out");
        std::fs::create_dir_all(&target).unwrap();
        app.commonplace.markdown_export = Some(MarkdownExportState::Prompt {
            editor: Box::new(Editor::from_text("initial")),
            error: None,
        });
        // Type extra text into the prompt, then send Ctrl-Z through on_desk_key.
        app.on_desk_key(KeyEvent::new(KeyCode::End, KeyModifiers::NONE));
        app.on_desk_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
        app.on_desk_key(KeyEvent::new(KeyCode::Char('z'), KeyModifiers::CONTROL));
        match &app.commonplace.markdown_export {
            Some(MarkdownExportState::Prompt { editor, .. }) => {
                assert_eq!(
                    editor.text(),
                    "initial",
                    "Ctrl-Z must undo inside export prompt"
                );
            }
            _ => panic!("expected Prompt state"),
        }
        // Ctrl-Y redoes inside the export prompt.
        app.on_desk_key(KeyEvent::new(KeyCode::Char('y'), KeyModifiers::CONTROL));
        match &app.commonplace.markdown_export {
            Some(MarkdownExportState::Prompt { editor, .. }) => {
                assert_eq!(
                    editor.text(),
                    "initialx",
                    "Ctrl-Y must redo inside export prompt"
                );
            }
            _ => panic!("expected Prompt state"),
        }
        // ConfirmReplace must consume Ctrl-Z and menu undo without changing state.
        let consent = inspect_export_destination(&target)
            .ok()
            .map(|check| match check {
                DestinationCheck::Ready(c) | DestinationCheck::NeedsConfirm(c) => c,
            })
            .unwrap();
        app.commonplace.markdown_export = Some(MarkdownExportState::ConfirmReplace {
            destination: target.clone(),
            consent,
        });
        app.on_desk_key(KeyEvent::new(KeyCode::Char('z'), KeyModifiers::CONTROL));
        assert!(matches!(
            app.commonplace.markdown_export,
            Some(MarkdownExportState::ConfirmReplace { .. })
        ));
        app.undo_desk_input(false);
        assert!(matches!(
            app.commonplace.markdown_export,
            Some(MarkdownExportState::ConfirmReplace { .. })
        ));
    }

    #[test]
    fn rc36_cr253_020() {
        let dir = tempfile::TempDir::new().unwrap();
        grimoire_core::project::scaffold(dir.path()).unwrap();
        let project = grimoire_core::project::Project::load(dir.path()).unwrap();
        let mut app = App::new(project).unwrap();
        let cancel = CancelHandle::default();
        let committing = Arc::new(AtomicBool::new(false));
        let (_tx, rx) = mpsc::channel();
        app.commonplace.markdown_export = Some(MarkdownExportState::Running {
            destination: dir.path().to_path_buf(),
            cancel: cancel.clone(),
            committing,
            rx,
            cancelling: false,
        });
        app.open_brain_markdown_export();
        assert_eq!(
            app.msg,
            "Markdown export is already running · Esc in Outline to cancel."
        );
        let handled =
            app.on_brain_markdown_export_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(handled);
        assert!(cancel.is_cancelled());
        assert_eq!(app.msg, "Cancelling Markdown export…");
    }
}
