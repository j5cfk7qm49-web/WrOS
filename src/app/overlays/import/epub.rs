//! EPUBs use the project import picker's folders and USB mount lifecycle.

use grimoire_brain::library::epub::{StagedEpub, stage_local};
use grimoire_core::epub::display_label;

use super::*;
use crate::app::read::epub::Target;

impl App {
    pub(in crate::app) fn pick_epub(&mut self, target: Target) {
        self.open_import();
        self.import_media.epub = Some(target);
    }

    pub(in crate::app) fn copy_epub_at_path(&mut self, target: Target, path: PathBuf) {
        let root = path.parent().unwrap_or(&path).to_path_buf();
        self.import_media.epub = Some(target);
        self.start_epub_copy(ImportSource::Laptop, root, path);
    }
}

impl App {
    pub(super) fn browse_epub(&mut self, source: ImportSource, dir: PathBuf) {
        let stage = if source == ImportSource::Drive {
            let request = Request::DriveEpubs {
                folder: dir.to_string_lossy().into_owned(),
            };
            let backup = &self.deck.shell.backup;
            let (state, script) = (backup.state.clone(), backup.script.clone());
            match service::spawn_work("drive-epubs", move |cancel, progress| {
                service::execute_in(&request, cancel, Some(state), Some(progress), script)
            }) {
                Ok(job) => ImportStage::ReadingEpubDrive { dir, job },
                Err(error) => ImportStage::Done(error),
            }
        } else {
            match entries(&dir, false, true) {
                Ok(entries) => ImportStage::Browse {
                    source,
                    dir,
                    entries,
                },
                Err(error) => ImportStage::Done(error),
            }
        };
        self.overlay = Overlay::Import(ImportState {
            stage,
            open_on_enter: None,
            sel: 0,
        });
    }

    pub(super) fn copy_epub(&mut self, source: ImportSource, path: PathBuf) {
        let root = source.top();
        self.start_epub_copy(source, root, path);
    }

    fn start_epub_copy(&mut self, source: ImportSource, root: PathBuf, path: PathBuf) {
        let Some(library) = self
            .commonplace
            .store
            .as_ref()
            .and_then(|store| store.library_root().ok())
        else {
            self.import_done("Commonplace is unavailable".into());
            return;
        };
        let library = library.to_path_buf();
        let name = display_label(&path.file_name().unwrap_or_default().to_string_lossy());
        let backup = &self.deck.shell.backup;
        let (state, script) = (backup.state.clone(), backup.script.clone());
        let job = service::spawn_work("EPUB import", move |cancel, progress| {
            let report = |copied, total| {
                if let Ok(mut status) = progress.lock() {
                    *status = Some(Progress {
                        phase: "Checking the local EPUB copy".into(),
                        percent: (total > 0).then(|| (copied as f64 / total as f64).min(1.0)),
                        offer: None,
                    });
                }
            };
            match source {
                ImportSource::Drive => {
                    let temp = tempfile::Builder::new()
                        .prefix(".wros-drive-epub-")
                        .tempdir_in(&library)
                        .map_err(|error| error.to_string())?;
                    let name = path.file_name().ok_or("Choose an EPUB file")?;
                    let output = temp.path().join(name);
                    let request = Request::DriveEpubDownload {
                        remote: path.to_string_lossy().into_owned(),
                        destination: output.to_string_lossy().into_owned(),
                    };
                    let reply: service::DriveEpubDownload = service::execute_in(
                        &request,
                        cancel,
                        Some(state),
                        Some(progress.clone()),
                        script,
                    )?;
                    if output.metadata().map_err(|error| error.to_string())?.len() != reply.size {
                        return Err("Google Drive returned a different size for this EPUB".into());
                    }
                    stage_local(&library, temp.path(), &output, cancel, report)
                        .map_err(|error| error.to_string())
                }
                ImportSource::Usb { .. } => stage_local(&library, &root, &path, cancel, report)
                    .map_err(|error| {
                        format!(
                            "USB copy stopped. Check that the stick is still connected. {error}"
                        )
                    }),
                _ => stage_local(&library, &root, &path, cancel, report)
                    .map_err(|error| error.to_string()),
            }
        });
        match job {
            Ok(job) => {
                self.overlay = Overlay::Import(ImportState {
                    stage: ImportStage::CopyingEpub { job, name },
                    open_on_enter: None,
                    sel: 0,
                });
            }
            Err(error) => self.import_done(error),
        }
    }

    pub(super) fn tick_epub_import(&mut self) {
        let Overlay::Import(state) = &mut self.overlay else {
            return;
        };
        match &state.stage {
            ImportStage::ReadingEpubDrive { dir, job } => {
                let reply = match job.result.try_recv() {
                    Ok(reply) => reply,
                    Err(TryRecvError::Empty) => return,
                    Err(TryRecvError::Disconnected) => Err("The Drive listing stopped".into()),
                };
                match reply {
                    Ok(reply) => {
                        let entries = reply
                            .entries
                            .into_iter()
                            .map(|entry| Entry {
                                path: PathBuf::from(&entry.path),
                                name: entry.name,
                                book: false,
                                draft: !entry.is_dir,
                                drive: None,
                            })
                            .collect();
                        state.stage = ImportStage::Browse {
                            source: ImportSource::Drive,
                            dir: dir.clone(),
                            entries,
                        };
                    }
                    Err(error) => self.import_done(error),
                }
            }
            ImportStage::CopyingEpub { job, .. } => {
                let result: Result<StagedEpub, String> = match job.result.try_recv() {
                    Ok(reply) => reply,
                    Err(TryRecvError::Empty) => return,
                    Err(TryRecvError::Disconnected) => Err("The EPUB copy stopped".into()),
                };
                self.import_media.release = true;
                if state.sel == 3 {
                    *state = ImportState::new();
                    self.msg = "EPUB import cancelled".into();
                    return;
                }
                match result {
                    Ok(staged) => {
                        self.overlay = Overlay::None;
                        if let Some(target) = self.import_media.epub.take() {
                            self.review_staged_epub(target, staged);
                        }
                    }
                    Err(error) => self.import_done(error),
                }
            }
            _ => {}
        }
    }
}
