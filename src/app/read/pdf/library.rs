//! Library preview, confirmation, and readable filing hooks for PDF and audio
//! attachments on the Read desk.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};

use anyhow::Context;
use grimoire_brain::bounded_store::{FilingPaths, MediaDestination, MediaImport, PagedBrain};
use grimoire_brain::library::filing::{StagedMedia, is_audio, is_pdf, stage_local_media};
use grimoire_brain::library::{Edition, EditionKey};
use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::Line;
use ratatui::widgets::{Paragraph, Wrap};

use super::super::{App, Input, ReadDesk, Theme};

#[derive(Default)]
pub(in crate::app::read) struct ReadFiling {
    dialog: Option<FilingDialog>,
    selected: usize,
    pub(in crate::app::read) project: PathBuf,
    staging: Option<StagingJob>,
}

struct StagingJob {
    edition: EditionKey,
    cancel: Arc<AtomicBool>,
    receiver: Receiver<Result<StagedMedia, String>>,
}

enum FilingDialog {
    Correct(EditionKey, Edition, FilingPaths),
    Duplicate(StagedMedia, EditionKey, EditionKey, String),
}

impl ReadFiling {
    pub(in crate::app::read) fn active(&self) -> bool {
        self.dialog.is_some()
    }

    pub(in crate::app::read) fn clear(&mut self) {
        self.dialog = None;
        self.selected = 0;
        if let Some(job) = self.staging.take() {
            job.cancel.store(true, Ordering::Relaxed);
        }
    }

    fn show(&mut self, dialog: FilingDialog) {
        self.dialog = Some(dialog);
        self.selected = 0;
    }

    pub(in crate::app::read) fn draw(&self, frame: &mut Frame, area: Rect, theme: &Theme) -> bool {
        let Some(dialog) = &self.dialog else {
            return false;
        };
        let (title, options, footer, selectable): (&str, Vec<String>, &str, bool) = match dialog {
            FilingDialog::Correct(_, _, proposed) => (
                "Save edition details and update filenames?",
                proposed.proposed().map(str::to_owned).collect(),
                "Enter Save · Esc Cancel",
                false,
            ),
            FilingDialog::Duplicate(_, _, _, title) => (
                "This file is already in Commonplace",
                vec![
                    format!("Open {title}"),
                    "Attach a reference to the same file".into(),
                ],
                "↑↓ Choose · Enter Confirm · Esc Cancel",
                true,
            ),
        };
        let [head, body, foot] = Layout::vertical([
            Constraint::Length(2),
            Constraint::Min(1),
            Constraint::Length(2),
        ])
        .areas(area);
        frame.render_widget(
            Paragraph::new(title).style(Style::default().fg(theme.accent)),
            head,
        );
        let room = usize::from(body.height).max(1);
        let start = self.selected.saturating_add(1).saturating_sub(room);
        let lines: Vec<_> = options
            .into_iter()
            .enumerate()
            .skip(start)
            .take(room)
            .map(|(index, line)| {
                let style = if selectable && index == self.selected {
                    Style::default().fg(theme.accent).bg(theme.sel)
                } else {
                    Style::default().fg(theme.text)
                };
                Line::styled(line, style)
            })
            .collect();
        frame.render_widget(Paragraph::new(lines), body);
        frame.render_widget(
            Paragraph::new(footer)
                .wrap(Wrap { trim: true })
                .style(Style::default().fg(theme.dim)),
            foot,
        );
        true
    }
}

impl ReadDesk {
    /// Preview readable filename updates across EPUB, PDF, and audio
    /// attachments before committing an edition correction. EPUB-only edits
    /// delegate to the existing EPUB dialog so its copy and shortcuts stay
    /// unchanged; PDF, audio, and mixed editions use the shared filing dialog.
    pub(in crate::app::read) fn preview_filing_correction(
        &mut self,
        store: &mut PagedBrain,
        key: EditionKey,
        edition: &Edition,
    ) -> anyhow::Result<bool> {
        let paths = store
            .preview_edition_filing(key, edition)
            .map_err(anyhow::Error::msg)?;
        if paths.is_empty() {
            return Ok(false);
        }
        let epub_only = paths
            .proposed()
            .all(|path| path.to_ascii_lowercase().ends_with(".epub"));
        if epub_only {
            return self.preview_epub_correction(store, key, edition);
        }
        self.filing
            .show(FilingDialog::Correct(key, edition.clone(), paths));
        Ok(true)
    }

    pub(in crate::app::read) fn poll_filing(
        &mut self,
        store: &mut PagedBrain,
    ) -> Option<anyhow::Result<String>> {
        let job = self.filing.staging.as_ref()?;
        let result = match job.receiver.try_recv() {
            Ok(result) => result.map_err(anyhow::Error::msg),
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => Err(anyhow::anyhow!("The media copy stopped")),
        };
        let key = self.filing.staging.take()?.edition;
        Some(result.and_then(|staged| self.finish_staged_media(store, key, staged)))
    }

    fn finish_staged_media(
        &mut self,
        store: &mut PagedBrain,
        key: EditionKey,
        staged: StagedMedia,
    ) -> anyhow::Result<String> {
        match store
            .import_media_staged(MediaDestination::Existing(key), &staged, false)
            .map_err(anyhow::Error::msg)?
        {
            MediaImport::Saved {
                already_attached: true,
                ..
            } => {
                self.refresh(store)?;
                Ok("File already attached".into())
            }
            MediaImport::Saved {
                already_attached: false,
                ..
            } => {
                self.refresh(store)?;
                Ok("Media saved".into())
            }
            MediaImport::Duplicate {
                key: existing,
                title,
            } => {
                self.filing
                    .show(FilingDialog::Duplicate(staged, key, existing, title));
                Ok("This file is already in Commonplace".into())
            }
        }
    }

    pub(super) fn offer_shared_file(
        &mut self,
        staged: StagedMedia,
        target: EditionKey,
        existing: EditionKey,
        title: String,
    ) {
        self.filing
            .show(FilingDialog::Duplicate(staged, target, existing, title));
    }

    pub(in crate::app) fn select_filed_edition(
        &mut self,
        store: &mut PagedBrain,
        key: EditionKey,
    ) -> anyhow::Result<()> {
        let edition = store
            .edition(key)
            .map_err(anyhow::Error::msg)?
            .context("The selected edition is gone")?;
        self.open = Some((key.work, edition.title().into()));
        self.refresh(store)?;
        self.edition = self
            .editions
            .iter()
            .position(|(id, _)| *id == key)
            .unwrap_or(0);
        Ok(())
    }
}

impl App {
    pub(in crate::app::read) fn on_read_filing_key(&mut self, key: KeyEvent) -> bool {
        if !key.modifiers.difference(KeyModifiers::SHIFT).is_empty() {
            return false;
        }
        if self.commonplace.read.filing.active() {
            self.msg = self
                .filing_dialog_key(key.code)
                .unwrap_or_else(|error| error.to_string());
            return true;
        }
        let read = &mut self.commonplace.read;
        if key.code == KeyCode::Enter && matches!(read.prompt, Some((Input::Edit(_), _))) {
            read.filing.project = self.project.root.clone();
        }
        if key.code == KeyCode::Enter
            && let Some((Input::Attach(edition_key), editor)) = &read.prompt
        {
            let path = PathBuf::from(editor.text().trim());
            if path.is_absolute() && (is_pdf(&path) || is_audio(&path)) {
                let Some(store) = &self.commonplace.store else {
                    return false;
                };
                if read.filing.staging.is_some() || read.attach.is_some() {
                    self.msg = "A media file is already being added".into();
                    return true;
                }
                let library = match store.library_root() {
                    Ok(root) => root.to_path_buf(),
                    Err(error) => {
                        self.msg = format!("read · {error}");
                        return true;
                    }
                };
                let edition_key = *edition_key;
                let cancel = Arc::new(AtomicBool::new(false));
                let thread_cancel = Arc::clone(&cancel);
                let (tx, rx) = mpsc::sync_channel(1);
                match std::thread::Builder::new()
                    .name("Commonplace media filing".into())
                    .spawn(move || {
                        let root = path.parent().unwrap_or_else(|| Path::new("/"));
                        let done =
                            stage_local_media(&library, root, &path, &thread_cancel, |_, _| {})
                                .map_err(|error| error.to_string());
                        let _ = tx.send(done);
                    }) {
                    Ok(_) => {
                        read.prompt = None;
                        read.filing.project = self.project.root.clone();
                        read.filing.staging = Some(StagingJob {
                            edition: edition_key,
                            cancel,
                            receiver: rx,
                        });
                        self.msg = "Adding media in the background".into();
                    }
                    Err(error) => {
                        self.msg = format!("read · {error}");
                    }
                }
                return true;
            }
        }
        false
    }

    fn filing_dialog_key(&mut self, key: KeyCode) -> anyhow::Result<String> {
        let read = &mut self.commonplace.read;
        let Some(dialog) = read.filing.dialog.take() else {
            return Ok(String::new());
        };
        if !read.filing.project.as_os_str().is_empty() && read.filing.project != self.project.root {
            return Ok("Project changed. Filing action cancelled.".into());
        }
        let store = self
            .commonplace
            .store
            .as_mut()
            .context("Commonplace is unavailable")?;
        let selected = read.filing.selected;
        let mut msg = String::new();
        let next = match (dialog, key) {
            (_, KeyCode::Esc) => None,
            (FilingDialog::Correct(id, edition, paths), KeyCode::Enter) => {
                store
                    .confirm_edition_filing(id, edition, paths)
                    .map_err(anyhow::Error::msg)?;
                read.refresh(store)?;
                msg = "Edition details saved".into();
                None
            }
            (FilingDialog::Duplicate(_, _, existing, _), KeyCode::Enter) if selected == 0 => {
                read.select_filed_edition(store, existing)?;
                None
            }
            (FilingDialog::Duplicate(staged, target, _, _), KeyCode::Enter) => {
                store
                    .import_media_staged(MediaDestination::Existing(target), &staged, true)
                    .map_err(anyhow::Error::msg)?;
                read.refresh(store)?;
                msg = "Media saved".into();
                None
            }
            (FilingDialog::Duplicate(staged, target, existing, title), KeyCode::Up) => {
                read.filing.selected = selected.saturating_sub(1);
                Some(FilingDialog::Duplicate(staged, target, existing, title))
            }
            (FilingDialog::Duplicate(staged, target, existing, title), KeyCode::Down) => {
                read.filing.selected = (selected + 1).min(1);
                Some(FilingDialog::Duplicate(staged, target, existing, title))
            }
            (other, _) => Some(other),
        };
        read.filing.dialog = next;
        Ok(msg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use grimoire_brain::library::{MediaKind, bibliography_for_work};
    use grimoire_brain::model::{Builtin, Place};
    use serde_json::json;

    fn sample_edition(title: &str, family: &str, given: &str) -> Edition {
        let mut record = bibliography_for_work(Builtin::Book, title, &[]);
        record.insert(
            "author".into(),
            json!([{ "family": family, "given": given }]),
        );
        Edition::new(record, 1)
    }

    fn write_file(dir: &std::path::Path, name: &str, bytes: &[u8]) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn preview_and_confirm_pdf_and_audio_correction_renames_filed_paths() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("library");
        let cache = temp.path().join("cache");
        let mut store = PagedBrain::open_library(&library, &cache).unwrap();

        let pdf_src = write_file(temp.path(), "draft.pdf", b"%PDF-1.7\nbody\n%%EOF\n");
        let mp3_src = write_file(temp.path(), "talk.mp3", b"ID3\x03\x00audio-bytes");

        let staged_pdf = stage_local_media(
            &library,
            temp.path(),
            &pdf_src,
            &AtomicBool::new(false),
            |_, _| {},
        )
        .unwrap();
        let MediaImport::Saved { key, .. } = store
            .import_media_staged(
                MediaDestination::New(sample_edition("Old Title", "Rao", "Mira")),
                &staged_pdf,
                false,
            )
            .unwrap()
        else {
            panic!("expected saved PDF");
        };
        drop(staged_pdf);
        let staged_mp3 = stage_local_media(
            &library,
            temp.path(),
            &mp3_src,
            &AtomicBool::new(false),
            |_, _| {},
        )
        .unwrap();
        store
            .import_media_staged(MediaDestination::Existing(key), &staged_mp3, false)
            .unwrap();

        let mut updated = store.edition(key).unwrap().unwrap();
        updated
            .bibliography
            .insert("title".into(), json!("New Title"));

        let mut desk = ReadDesk::default();
        assert!(
            desk.preview_filing_correction(&mut store, key, &updated)
                .unwrap()
        );
        assert!(desk.filing.active());

        let Some(FilingDialog::Correct(_, _, ref paths)) = desk.filing.dialog else {
            panic!("expected Correct dialog");
        };
        let proposed: Vec<_> = paths.proposed().collect();
        assert_eq!(
            proposed,
            vec![
                "Books/Rao_Mira/New_Title.pdf",
                "Audio/Rao_Mira/New_Title.mp3",
            ]
        );

        // Confirming renames both files atomically.
        let Some(FilingDialog::Correct(id, edition, paths)) = desk.filing.dialog.take() else {
            unreachable!();
        };
        store.confirm_edition_filing(id, edition, paths).unwrap();
        assert!(library.join("Books/Rao_Mira/New_Title.pdf").is_file());
        assert!(library.join("Audio/Rao_Mira/New_Title.mp3").is_file());
        assert!(!library.join("Books/Rao_Mira/Old_Title.pdf").exists());
        assert!(!library.join("Audio/Rao_Mira/Old_Title.mp3").exists());
    }

    #[test]
    fn preview_offers_readable_filing_for_legacy_pdf_attachment() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("library");
        let cache = temp.path().join("cache");
        let mut store = PagedBrain::open_library(&library, &cache).unwrap();

        let key = store
            .create_work(
                Place::default(),
                sample_edition("Legacy Book", "Patel", "Asha"),
            )
            .unwrap();
        let pdf_src = write_file(temp.path(), "legacy.pdf", b"%PDF-1.7\nlegacy\n%%EOF\n");
        let media = store.attach_media(key, &pdf_src).unwrap();
        assert_eq!(media.kind, MediaKind::Pdf);
        assert!(!library.join("Books").exists());

        let mut updated = store.edition(key).unwrap().unwrap();
        updated
            .bibliography
            .insert("title".into(), json!("Filed Book"));

        let mut desk = ReadDesk::default();
        assert!(
            desk.preview_filing_correction(&mut store, key, &updated)
                .unwrap()
        );
        let Some(FilingDialog::Correct(id, edition, paths)) = desk.filing.dialog.take() else {
            panic!("expected Correct dialog");
        };
        assert_eq!(
            paths.proposed().collect::<Vec<_>>(),
            vec!["Books/Patel_Asha/Filed_Book.pdf"]
        );
        store.confirm_edition_filing(id, edition, paths).unwrap();
        assert!(library.join("Books/Patel_Asha/Filed_Book.pdf").is_file());
        assert!(library.join("files").join(&media.sha256).is_file());
    }

    #[test]
    fn finish_staged_media_files_readably_and_detects_duplicates() {
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("library");
        let cache = temp.path().join("cache");
        let mut store = PagedBrain::open_library(&library, &cache).unwrap();

        let first = store
            .create_work(Place::default(), sample_edition("First", "Rao", "Mira"))
            .unwrap();
        let second = store
            .create_work(Place::default(), sample_edition("Second", "Patel", "Asha"))
            .unwrap();
        let pdf_src = write_file(temp.path(), "shared.pdf", b"%PDF-1.7\nshared\n%%EOF\n");

        let mut desk = ReadDesk::default();
        let staged_first = stage_local_media(
            &library,
            temp.path(),
            &pdf_src,
            &AtomicBool::new(false),
            |_, _| {},
        )
        .unwrap();
        let hash = staged_first.media().sha256.clone();
        let msg = desk
            .finish_staged_media(&mut store, first, staged_first)
            .unwrap();
        assert_eq!(msg, "Media saved");
        assert!(library.join("Books/Rao_Mira/First.pdf").is_file());
        assert!(library.join("files").join(&hash).is_file());

        let staged_second = stage_local_media(
            &library,
            temp.path(),
            &pdf_src,
            &AtomicBool::new(false),
            |_, _| {},
        )
        .unwrap();
        let msg = desk
            .finish_staged_media(&mut store, second, staged_second)
            .unwrap();
        assert_eq!(msg, "This file is already in Commonplace");
        assert!(matches!(
            desk.filing.dialog,
            Some(FilingDialog::Duplicate(..))
        ));
    }
}
