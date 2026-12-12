//! PDF and audio files reuse the import picker's staging step and enter metadata review.

use crate::app::read::pdf::review::MediaTarget;
use crate::catalogue::review::{StagedMedia, stage_local_media};

use super::*;

impl App {
    #[allow(dead_code)] // Entry point for the import picker and drop-folder inbox.
    pub(in crate::app) fn pick_media(&mut self, target: MediaTarget) {
        self.open_import();
        self.import_media.media = Some(target);
    }

    pub(in crate::app) fn copy_media_at_path(&mut self, target: MediaTarget, path: PathBuf) {
        self.import_media.media = Some(target);
        self.start_media_copy(ImportSource::Laptop, path);
    }

    pub(super) fn start_media_copy(&mut self, source: ImportSource, path: PathBuf) {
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
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let job = service::spawn_work("Media import", move |cancel, progress| {
            if let Ok(mut status) = progress.lock() {
                *status = Some(Progress {
                    phase: "Staging and reading file details".into(),
                    percent: None,
                    offer: None,
                });
            }
            match source {
                ImportSource::Usb { .. } => {
                    stage_local_media(&library, &path, cancel).map_err(|error| {
                        format!(
                            "USB copy stopped. Check that the stick is still connected. {error}"
                        )
                    })
                }
                _ => stage_local_media(&library, &path, cancel),
            }
        });
        match job {
            Ok(job) => {
                self.overlay = Overlay::Import(ImportState {
                    stage: ImportStage::CopyingMedia {
                        job,
                        name,
                        entry: None,
                    },
                    open_on_enter: None,
                    sel: 0,
                });
            }
            Err(error) => self.import_done(error),
        }
    }

    pub(super) fn tick_media_import(&mut self) {
        let Overlay::Import(state) = &mut self.overlay else {
            return;
        };
        let ImportStage::CopyingMedia { job, entry, .. } = &mut state.stage else {
            return;
        };
        let result: Result<StagedMedia, String> = match job.result.try_recv() {
            Ok(reply) => reply,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("The file staging stopped".into()),
        };
        self.import_media.release = true;
        if state.sel == 3 {
            *state = ImportState::new();
            self.import_media.media = None;
            self.msg = "Import cancelled".into();
            return;
        }
        match result {
            Ok(staged) => {
                let entry = entry.take();
                self.overlay = Overlay::None;
                if let Some(target) = self.import_media.media.take() {
                    self.review_staged_media(target, staged);
                    if let Some(entry) = entry {
                        self.set_pdf_drop(*entry);
                    }
                }
            }
            Err(error) => {
                self.import_media.media = None;
                self.import_done(error);
            }
        }
    }
}
