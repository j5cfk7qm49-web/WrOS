//! When the complete copies on Google Drive are made, and the page that brings
//! one back: see `src/copies.rs` and `src/bring_back.rs`.
use super::shell::Route;
use super::wros::Page;
use super::*;
use crate::bring_back::{Got, Library};
use crate::copies::{Ask, Others};

/// Copying waits for more than this much battery.
const BATTERY: u8 = 20;

impl App {
    /// The writer has read what goes to Drive, and said yes or no.
    pub(crate) fn agree_to_copies(&mut self, yes: bool) {
        if yes {
            self.commit_saves();
        }
        let done = self.deck.shell.backup.copies.agree(yes);
        self.deck.shell.backup.notice = match (done, yes) {
            (Err(why), _) => why,
            (Ok(()), true) => {
                "The first copy will start when it can. You can go on writing.".into()
            }
            (Ok(()), false) => {
                "No more copies are made. Those on Google Drive stay, in WrOS-Copy.".into()
            }
        };
        self.tick_copies();
    }

    /// With the words typed just now, like a backup.
    pub(crate) fn copy_now(&mut self) {
        self.commit_saves();
        self.deck.shell.backup.copies.now();
        self.tick_copies();
    }

    /// Take in a run that ended, and start one when it's time.
    pub(crate) fn tick_copies(&mut self) {
        let busy = self.changing_project_files();
        let words_wait = self.words_wait();
        let backup = &mut self.deck.shell.backup;
        if let Some(line) = backup.copies.tick() {
            self.msg = line;
        }
        if words_wait {
            backup.copies.stay();
        }
        let low = self.deck.gauges.battery.is_some_and(|p| p <= BATTERY);
        if low || busy || backup.sync.job.is_some() {
            return;
        }
        if backup.copies.is_due(Instant::now()) {
            let others = self.other_projects();
            self.start_copies(Some(others));
        }
        // Before the first yes, its page says how much would go.
        let shell = &self.deck.shell;
        let asks = shell.nav.current() == Route::Backups && !shell.backup.copies.agreed();
        if asks
            && shell.backup.copies.room().is_none()
            && self.overlay == Overlay::Deck(Page::Settings)
        {
            let (mut others, library) =
                (self.other_projects(), self.commonplace.commonplace_path());
            others.known.push(self.project.root.clone());
            self.deck.shell.backup.copies.measure(others, library);
        }
    }

    fn other_projects(&self) -> Others {
        Others {
            documents: crate::books::documents(),
            known: self
                .state_file
                .as_deref()
                .map(crate::books::recent)
                .unwrap_or_default(),
        }
    }

    fn start_copies(&mut self, others: Option<Others>) {
        let Some((script, env)) = self.drive() else {
            return;
        };
        let copies = &self.deck.shell.backup.copies;
        let mut asks = Vec::new();
        let root = &self.project.root;
        if let Some(book) = &self.book_file {
            let root = root.canonicalize().unwrap_or_else(|_| root.clone());
            let packed = book.pack(copies.stamp(&root));
            asks.push(Ask::Open(root, packed));
        } else if !self.folder_is_away()
            && (grimoire_book::store::is_there(root) || grimoire_book::store::had_one(root))
        {
            asks.push(Ask::OnDisk(
                root.canonicalize().unwrap_or_else(|_| root.clone()),
            ));
        }
        let library = self.commonplace.commonplace_path();
        if library.join("store").is_dir() {
            let places = vec![("reader", self.commonplace.reading_data().join("reader"))];
            asks.push(Ask::Brain(library, places));
        }
        self.deck
            .shell
            .backup
            .copies
            .start(script, env, asks, others);
    }

    /// True once the last copy before closing has ended, however it went.
    /// Otherwise it's started; ask again.
    pub(crate) fn final_copy_done(&mut self) -> bool {
        let copies = &mut self.deck.shell.backup.copies;
        // The caller has seen to the message, if there is one.
        let _ = copies.tick();
        if copies.last_one_is_due() {
            self.start_copies(None);
        }
        self.deck.shell.backup.copies.last_one_done()
    }

    /// For Quit: like a last sync, it's asked for once and waited for.
    pub(crate) fn copy_before_leave(&mut self) -> bool {
        if self.final_copy_done() {
            return true;
        }
        self.msg =
            "Copying your words to Google Drive before closing; try again when it finishes.".into();
        self.deck.note = self.msg.clone();
        self.deck.shell.notices.push(&self.msg);
        false
    }

    /// The program for Drive, and what it needs to know.
    pub(super) fn drive(&self) -> Option<(PathBuf, Vec<(&'static str, PathBuf)>)> {
        let sync = &self.deck.shell.backup.sync;
        let script = sync.script.clone().or_else(crate::sync_service::script)?;
        Some((script, sync.env.clone()))
    }

    /// See which copies are on Google Drive.
    pub(super) fn look_for_copies(&mut self) {
        let Some((script, env)) = self.drive() else {
            return;
        };
        self.deck.shell.backup.notice.clear();
        self.deck.shell.backup.back.look(script, env);
    }

    /// Bring back the copy with this place in the list.
    pub(super) fn bring_back(&mut self, n: usize) {
        let there = self.deck.shell.backup.back.there.as_ref();
        let copy = there
            .and_then(|t| t.found.get(n))
            .map(|f| f.manifest.clone());
        let (Some(copy), Some((script, env))) = (copy, self.drive()) else {
            return;
        };
        let library = Library {
            path: self.commonplace.commonplace_path(),
            places: vec![("reader", self.commonplace.reading_data().join("reader"))],
        };
        let documents = crate::books::documents();
        let backup = &mut self.deck.shell.backup;
        backup.notice.clear();
        backup.back.bring(script, env, copy, documents, library);
    }

    /// Take in what came back, and go on with the books that are to come.
    pub(crate) fn tick_bring_back(&mut self) {
        let said = match self.deck.shell.backup.back.tick() {
            None => None,
            Some(Err(why)) => Some(why),
            Some(Ok(Got::There(there))) if there.found.is_empty() && there.refused.is_empty() => {
                Some("There are no complete copies on Google Drive.".into())
            }
            Some(Ok(Got::There(_))) => None,
            Some(Ok(Got::Project { at, lacks })) => {
                let at = crate::books::pretty(&at);
                Some(format!("The project is back, in {at}.{}", lacking(&lacks)))
            }
            Some(Ok(Got::Notes(notes))) => Some(self.settle_notes(&notes)),
            Some(Ok(Got::Media { left: _, gone: 0 })) => {
                Some("Commonplace has finished downloading files from Google Drive.".into())
            }
            Some(Ok(Got::Media { left: _, gone })) => Some(format!(
                "{gone} of Commonplace's files are damaged on Google Drive, so they can't come back."
            )),
        };
        let library = self.commonplace.commonplace_path();
        self.commonplace.read.coming = self.deck.shell.backup.back.sums(&library);
        if let Some(said) = said {
            // What holds up a download is found again at every try.
            if self.deck.shell.backup.notice != said {
                self.msg.clone_from(&said);
            }
            self.deck.shell.backup.notice = said;
        }
        let low = self.deck.gauges.battery.is_some_and(|p| p <= BATTERY);
        if !low
            && self.deck.shell.backup.back.coming.is_some()
            && let Some((script, env)) = self.drive()
        {
            self.deck.shell.backup.back.tick_media(script, env);
        }
    }

    fn settle_notes(&mut self, notes: &crate::bring_back::Notes) -> String {
        let library = self.commonplace.commonplace_path();
        // Commonplace was called Brain once, and that folder would be taken for it.
        if let Err(e) = super::outline::migrate_commonplace(&library) {
            return format!("The notes can't be put in place: {e:#}");
        }
        let empty = library.join("store").is_dir() && self.commonplace.has_nothing();
        if empty {
            self.commonplace.let_go();
        }
        let settled = self.deck.shell.backup.back.settle(notes, &library, empty);
        let view_error = if empty || settled.as_ref().is_ok_and(|put| put.in_place) {
            self.reopen_commonplace_views()
                .err()
                .map(|error| format!(" Commonplace could not reopen. {error}"))
                .unwrap_or_default()
        } else {
            String::new()
        };
        match settled {
            Err(why) => why + &view_error,
            Ok(put) => {
                let lacks = lacking(&notes.lacks);
                let places = match put.missing_places {
                    0 => String::new(),
                    1 => " One reading place could not be saved.".into(),
                    n => format!(" {n} reading places could not be saved."),
                };
                let books = if self.deck.shell.backup.back.coming.is_some() {
                    " Its books, PDFs and recordings follow in the background."
                } else {
                    ""
                };
                if put.in_place {
                    format!(
                        "Commonplace is back, with every note.{books}{lacks}{places}{view_error}"
                    )
                } else {
                    let at = crate::books::pretty(&put.at);
                    format!(
                        "Commonplace has notes already, so the one from Google Drive is beside it, in {at}.{books}{lacks}{places}"
                    )
                }
            }
        }
    }
}

/// Which files didn't come, or the first of them.
fn lacking(lacks: &[String]) -> String {
    match lacks {
        [] => String::new(),
        [one] => format!(" One file isn't in the copy: {one}."),
        [one, rest @ ..] => format!(" These aren't in the copy: {one} and {} more.", rest.len()),
    }
}
