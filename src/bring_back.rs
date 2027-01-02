//! Bringing a complete copy back from Google Drive.
//!
//! A project comes into a new folder beside the others, and nothing that is
//! here is written over. Commonplace comes back with its notes first. Its
//! books, PDFs and recordings follow in the background, also after a restart.
//! `src/copies.rs` makes the copies, and `crates/grimoire-copy` checks them.

use crate::backup_service::{Job, Progress, Shared, spawn_work};
use crate::drive_shelf::DriveShelf;
use grimoire_book::alone::Alone;
use grimoire_book::store::BOOK;
use grimoire_copy::{
    Held, Kind, Looked, Manifest, Shelf, Trouble, fetch, look, shelve, unfold, unfold_brain,
};
use grimoire_core::book_copy::{project_folder, rename_new};
use grimoire_core::projects_shelf::free_destination;
use grimoire_core::{atomic, shelf};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, VecDeque};
use std::fs::{self, File, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::TryRecvError;
use std::time::{Duration, Instant};
use tempfile::TempDir;

/// The books of Commonplace that are still on Drive.
const COMING: &str = "coming.json";
const LOCK: &str = "bring-back.lock";
/// Folders that aren't finished. The projects list passes over hidden ones.
const HIDDEN: &str = ".bring-back-";
/// Commonplace's books, PDFs and recordings are in here, by checksum.
const MEDIA: &str = "files/";
const PLACES: &str = ".wros-reading-places";
/// How long until a book that couldn't be fetched is tried again.
const AGAIN: Duration = Duration::from_secs(10 * 60);
/// What stays free on the disk.
const RESERVE: u64 = 512 * 1024 * 1024;

/// Books that are still to come, and the library they belong to.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Coming {
    library: PathBuf,
    /// Its files are those that aren't here yet.
    copy: Manifest,
    #[serde(default)]
    damaged: usize,
    #[serde(default)]
    places: Vec<ReadingPlace>,
    #[cfg(unix)]
    #[serde(default)]
    folder: Option<(u64, u64)>,
    /// The folder that the library is in. Another one is there when its drive
    /// is out.
    #[cfg(unix)]
    #[serde(default)]
    home: Option<u64>,
    /// Set only after this job is saved. Never take a record path from JSON.
    #[serde(skip)]
    record: Option<PathBuf>,
}

impl Coming {
    fn done(&self) -> bool {
        self.copy.files.is_empty() && self.places.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct ReadingPlace {
    stage: usize,
    target: PathBuf,
    #[cfg(unix)]
    parent: (u64, u64),
}
/// Where Commonplace is, and where the places in its books are kept.
pub(crate) struct Library {
    pub path: PathBuf,
    pub places: Vec<(&'static str, PathBuf)>,
}

/// Commonplace, unpacked and checked but not in its place yet.
#[derive(Debug)]
pub(crate) struct Notes {
    /// Holds `new`, and goes when it's dropped.
    dir: TempDir,
    /// Until it's in its place, nobody else clears it away.
    _alone: Alone,
    copy: Manifest,
    pub lacks: Vec<String>,
    places: Vec<(tempfile::TempPath, PathBuf)>,
    /// The places that couldn't be saved here.
    no_place: usize,
}

#[derive(Debug)]
pub(crate) struct PlacedNotes {
    pub at: PathBuf,
    pub in_place: bool,
    pub missing_places: usize,
}

/// What a job came back with.
#[derive(Debug)]
pub(crate) enum Got {
    There(Looked),
    Project {
        at: PathBuf,
        lacks: Vec<String>,
    },
    Notes(Notes),
    /// The books that still aren't here, and those that never will be.
    Media {
        left: Coming,
        gone: usize,
        changed: bool,
    },
}

#[derive(Default)]
pub(crate) struct BringBack {
    state: PathBuf,
    /// The copies that are on Drive, once somebody looked.
    pub there: Option<Looked>,
    pub coming: Option<Coming>,
    more: VecDeque<Coming>,
    job: Option<Job<Got>>,
    error: Option<String>,
    /// The job is one the writer asked for and waits for.
    asked: bool,
    stop: Arc<AtomicBool>,
    next: Option<Instant>,
}

impl Drop for BringBack {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

type Env = Vec<(&'static str, PathBuf)>;

#[cfg(test)]
thread_local! {static NO_THREAD:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};}
impl BringBack {
    #[cfg(test)]
    pub(crate) fn return_notes_for_test(&mut self, parent: &Path, fill: impl FnOnce(&Path)) {
        let dir = tempfile::tempdir_in(parent).unwrap();
        fill(&dir.path().join("new"));
        let device = grimoire_copy::Device {
            name: "Test".into(),
            id: "test".into(),
        };
        self.job = Some(Job::returned_for_test(Ok(Got::Notes(Notes {
            _alone: alone(parent).unwrap(),
            dir,
            copy: Manifest {
                format: 1,
                kind: Kind::Brain,
                id: "test".into(),
                title: "Commonplace".into(),
                device,
                number: 1,
                book: 0,
                time: String::new(),
                wros: String::new(),
                files: Vec::new(),
                waiting: Vec::new(),
            },
            lacks: Vec::new(),
            places: Vec::new(),
            no_place: 0,
        }))));
    }

    pub(crate) fn new(state: &Path) -> Self {
        let mut new = Self::default();
        new.state = state.to_path_buf();
        let trouble = |e: String| {
            format!(
                "WrOS couldn't read the download list in {}. Check the folder and reopen WrOS. {e}",
                state.display()
            )
        };
        let entries = match fs::read_dir(state) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return new,
            Err(e) => {
                new.error = Some(trouble(e.to_string()));
                return new;
            }
        };
        for entry in entries {
            let loaded = (|| -> anyhow::Result<Option<Coming>> {
                let entry = entry?;
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if name != COMING
                    && name
                        .strip_prefix("coming-")
                        .and_then(|s| s.strip_suffix(".json"))
                        .is_none_or(|s| s.parse::<u32>().is_err())
                {
                    return Ok(None);
                }
                anyhow::ensure!(entry.file_type()?.is_file(), "A regular file is needed.");
                let mut job: Coming = serde_json::from_slice(&fs::read(entry.path())?)?;
                job.record = Some(entry.path());
                Ok(Some(job))
            })();
            match loaded {
                Ok(Some(job)) => new.more.push_back(job),
                Err(e) => new.error = Some(trouble(e.to_string())),
                Ok(None) => {}
            }
        }
        new.coming = new.more.pop_front();
        new
    }

    /// Something the writer asked for is under way.
    pub(crate) fn is_busy(&self) -> bool {
        self.asked && self.job.is_some()
    }

    /// Stop what the writer asked for. What was fetched so far is dropped.
    pub(crate) fn cancel(&mut self) {
        if self.is_busy() {
            self.stop.store(true, Ordering::Relaxed);
        }
    }

    pub(crate) fn line(&self) -> Option<String> {
        self.job
            .as_ref()
            .filter(|_| self.asked)
            .map(Job::status_line)
    }

    /// Which copies are there?
    pub(crate) fn look(&mut self, script: PathBuf, env: Env) {
        self.begin(script, env, true, |shelf, _, say| {
            tell(say, "looking at Google Drive", None);
            look(shelf).map(Got::There).map_err(|e| on_drive(&e))
        });
    }

    /// Get a copy. A project goes into `documents`.
    pub(crate) fn bring(
        &mut self,
        script: PathBuf,
        env: Env,
        copy: Manifest,
        documents: PathBuf,
        library: Library,
    ) {
        self.begin(script, env, true, move |shelf, state, say| {
            match copy.kind {
                Kind::Project => project(shelf, state, &copy, &documents, say),
                Kind::Brain => notes(shelf, state, copy, &library, say),
            }
        });
    }

    /// Go on with the books that are still to come, when it's time.
    pub(crate) fn tick_media(&mut self, script: PathBuf, env: Env) {
        let due = self.next.is_none_or(|next| Instant::now() >= next);
        if self.job.is_some() || !due {
            return;
        }
        if let Some(coming) = self.coming.clone() {
            self.begin(script, env, false, move |shelf, state, say| {
                media(shelf, state, coming, say)
            });
        }
    }

    fn begin(
        &mut self,
        script: PathBuf,
        env: Env,
        asked: bool,
        work: impl FnOnce(&DriveShelf, &Path, &Shared) -> Result<Got, String> + Send + 'static,
    ) {
        if self.job.is_some() {
            if !asked || self.asked {
                return;
            }
            // The books that follow can wait.
            self.stop.store(true, Ordering::Relaxed);
            self.job = None;
        }
        self.stop = Arc::default();
        self.asked = asked;
        let shelf = DriveShelf::new(script, env, self.stop.clone());
        let state = self.state.clone();
        let work = move |_: &AtomicBool, say: Shared| work(&shelf, &state, &say);
        let started = spawn_work("wros-bring-back", work);
        #[cfg(test)]
        let started = if NO_THREAD.replace(false) {
            Err("no thread".into())
        } else {
            started
        };
        match started {
            Ok(job) => self.job = Some(job),
            Err(why) => {
                self.error = Some(format!("WrOS couldn't start the download. {why}"));
                self.next = Some(Instant::now() + AGAIN);
            }
        }
    }

    /// Give each restored library a turn, even if one can't make progress.
    fn rotate(&mut self, pending: Option<Coming>) {
        self.more.extend(pending);
        self.coming = self.more.pop_front();
    }

    /// Take in what a job came back with.
    pub(crate) fn tick(&mut self) -> Option<Result<Got, String>> {
        if let Some(why) = self.error.take() {
            return Some(Err(why));
        }
        let got = match self.job.as_ref()?.result.try_recv() {
            Err(TryRecvError::Empty) => return None,
            Ok(got) => got,
            Err(TryRecvError::Disconnected) => Err("the thread ended".into()),
        };
        self.job = None;
        self.next = Some(Instant::now() + AGAIN);
        let before = self.coming.as_ref().map_or(0, |c| c.copy.files.len());
        match got {
            Ok(Got::There(there)) => {
                self.there = Some(there.clone());
                Some(Ok(Got::There(there)))
            }
            Ok(Got::Media { changed: true, .. }) => {
                self.rotate(None);
                Some(Err("The folder for these downloads has changed.".into()))
            }
            Ok(Got::Media { left, gone, .. }) => {
                let all_here = left.done();
                if left.copy.files.len() < before {
                    self.next = None;
                }
                self.rotate((!all_here).then(|| left.clone()));
                let wanted = left.library.join("store").is_dir();
                (wanted && (self.coming.is_none() || gone > 0)).then_some(Ok(Got::Media {
                    left,
                    gone,
                    changed: false,
                }))
            }
            Err(why) if !self.asked => {
                let pending = self.coming.take();
                self.rotate(pending);
                Some(Err(why))
            }
            Ok(Got::Notes(_)) if self.stop.load(Ordering::Relaxed) => None,
            other => Some(other),
        }
    }

    /// Put the notes into their place, or beside it if there are others.
    pub(crate) fn settle(
        &mut self,
        notes: &Notes,
        library: &Path,
        empty: bool,
    ) -> Result<PlacedNotes, String> {
        if self.stop.load(Ordering::Relaxed) {
            return Err(Trouble::Stopped.to_string());
        }
        let new = notes.dir.path().join("new");
        let parent = library.parent().ok_or("Commonplace has no folder")?;
        let shown = |e: anyhow::Error| format!("The notes can't be put in place: {e:#}");
        let taken = library.symlink_metadata().is_ok();
        let there = !taken || empty;
        let to = if there {
            library.to_path_buf()
        } else {
            free_destination(parent, "Commonplace from Google Drive")
        };
        let mut copy = notes.copy.clone();
        copy.files.retain(|f| f.name.starts_with(MEDIA));
        let (places, failed_to_stage) = stage_reading_places(&new, &notes.places).map_err(shown)?;
        // Save the list before any notes can become visible. A crash
        // before the move must not attach it to a different library.
        let mut pending = None;
        if !copy.files.is_empty() || !places.is_empty() {
            let mut coming = Coming {
                library: to.clone(),
                copy,
                record: None,
                damaged: 0,
                places,
                #[cfg(unix)]
                folder: Some(
                    new.symlink_metadata()
                        .map(identity)
                        .map_err(|e| e.to_string())?,
                ),
                #[cfg(unix)]
                home: Some(
                    parent
                        .metadata()
                        .map(|m| identity(m).1)
                        .map_err(|e| e.to_string())?,
                ),
            };
            keep(&self.state, &mut coming).map_err(|e| {
                format!("The notes are still on Drive. WrOS couldn't save the download list. {e}")
            })?;
            pending = Some(coming);
        }
        let aside = (taken && empty).then(|| free_destination(parent, "Commonplace (empty)"));
        let placed = (|| {
            if let Some(aside) = &aside {
                rename_new(library, aside)?;
            }
            rename_new(&new, &to).inspect_err(|_| {
                if let Some(aside) = &aside {
                    let _ = rename_new(aside, library);
                }
            })
        })();
        if let Err(why) = placed {
            if let Some(path) = pending.and_then(|c| c.record) {
                let _ = fs::remove_file(path);
            }
            return Err(shown(why));
        }
        atomic::sync_parent(&to);
        let mut missing_places = notes.no_place + failed_to_stage;
        if let Some(mut coming) = pending {
            let before = coming.clone();
            let completed = resume_reading_places(&to, &mut coming.places);
            if keep(&self.state, &mut coming).is_ok() {
                clear_reading_places(&to, completed);
            } else {
                coming = before;
            }
            missing_places += coming.places.len();
            if !coming.done() {
                self.more.push_back(coming);
                if self.coming.is_none() {
                    self.coming = self.more.pop_front();
                }
                self.next = None;
            }
        }
        Ok(PlacedNotes {
            at: to,
            in_place: there,
            missing_places,
        })
    }

    /// How many books, PDFs and recordings are still on Drive, and their size.
    pub(crate) fn still_there(&self) -> Option<(usize, u64)> {
        self.coming
            .iter()
            .chain(&self.more)
            .filter(|c| !c.copy.files.is_empty())
            .map(|c| (c.copy.files.len(), c.copy.size()))
            .reduce(|(n, size), (m, bytes)| (n + m, size.saturating_add(bytes)))
    }

    /// The checksums of `library`'s files that are still on Drive.
    pub(crate) fn sums(&self, library: &Path) -> BTreeSet<String> {
        let coming = self
            .coming
            .iter()
            .chain(&self.more)
            .filter(|c| c.library == library);
        let files = coming.flat_map(|c| &c.copy.files);
        files.map(|f| f.sha256.clone()).collect()
    }
}

/// `Google Drive: it can't be reached just now`.
fn on_drive(trouble: &Trouble) -> String {
    match trouble {
        Trouble::Damaged(_) | Trouble::Here(_) | Trouble::Newer | Trouble::Stopped => {
            trouble.to_string()
        }
        _ => format!("Google Drive: {trouble}"),
    }
}

fn tell(say: &Shared, phase: &str, percent: Option<f64>) {
    if let Ok(mut say) = say.lock() {
        *say = Some(Progress {
            phase: phase.into(),
            percent,
            offer: None,
        });
    }
}

/// Only one window brings something back at a time.
fn alone(state: &Path) -> Result<Alone, String> {
    fs::create_dir_all(state).map_err(|e| e.to_string())?;
    let lock = File::create(state.join(LOCK)).map_err(|e| e.to_string())?;
    match Alone::new(lock) {
        Err(TryLockError::WouldBlock) => {
            Err("Another window is bringing something back. Try again when it's done.".into())
        }
        Err(TryLockError::Error(e)) => Err(e.to_string()),
        Ok(alone) => Ok(alone),
    }
}

/// Clear away a download left by a power cut before measuring free space.
/// [`alone`] says that nobody uses it.
fn clear_interrupted(parent: &Path) -> Result<(), String> {
    let shown = |e: std::io::Error| format!("{}: {e}", parent.display());
    fs::create_dir_all(parent).map_err(shown)?;
    #[cfg(unix)]
    for entry in fs::read_dir(parent).map_err(shown)?.flatten() {
        let path = entry.path();
        if entry.file_name().to_string_lossy().starts_with(HIDDEN)
            && let Some(mark) = restore_mark(&path)
            && mark.symlink_metadata().is_ok_and(|m| m.is_dir())
        {
            // Claim the folder before removing it. If another folder took
            // its place, return that one without ever replacing anything.
            let bin = tempfile::tempdir_in(parent).map_err(shown)?;
            let held = bin.path().join("old");
            if rename_new(&path, &held).is_ok()
                && !restore_mark(&held).is_some_and(|after| {
                    after.file_name() == mark.file_name()
                        && after.symlink_metadata().is_ok_and(|m| m.is_dir())
                })
                && rename_new(&held, &path).is_err()
            {
                let kept = bin.keep();
                return Err(format!("The folder changed. Check {}", kept.display()));
            }
        }
    }
    Ok(())
}

fn hidden(parent: &Path) -> Result<TempDir, String> {
    let shown = |e: std::io::Error| format!("{}: {e}", parent.display());
    let dir = tempfile::Builder::new()
        .prefix(HIDDEN)
        .tempdir_in(parent)
        .map_err(shown)?;
    #[cfg(unix)]
    if let Some(mark) = restore_mark(dir.path()) {
        fs::create_dir(mark).map_err(shown)?;
    }
    Ok(dir)
}

/// The folder's own number is in the name, so a folder that was copied isn't
/// taken for this one. The disk's isn't: that can change at every start.
#[cfg(unix)]
fn restore_mark(path: &Path) -> Option<PathBuf> {
    let info = path.symlink_metadata().ok()?;
    if !info.is_dir() {
        return None;
    }
    Some(path.join(format!(".wros-restore-{}", identity(info).1)))
}

/// Is there room for this much?
fn room(parent: &Path, bytes: u64) -> Result<(), String> {
    match prepare_download(parent, bytes)? {
        None => Ok(()),
        Some((need, free)) => Err(format!(
            "There isn't enough room on this laptop: it needs {}, and {} is free.",
            size(need),
            size(free)
        )),
    }
}

/// What it needs and what is free, if that's too little.
fn prepare_download(parent: &Path, bytes: u64) -> Result<Option<(u64, u64)>, String> {
    clear_interrupted(parent)?;
    #[cfg(test)]
    let free = TEST_FREE
        .get()
        .map(Ok)
        .unwrap_or_else(|| crate::library::available_bytes(parent))
        .map_err(|e| format!("{e:#}"))?;
    #[cfg(not(test))]
    let free = crate::library::available_bytes(parent).map_err(|e| format!("{e:#}"))?;
    let need = bytes.saturating_add(RESERVE);
    Ok((free < need).then_some((need, free)))
}

#[cfg(test)]
thread_local! { static TEST_FREE: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) }; }

pub(crate) fn size(bytes: u64) -> String {
    const MB: f64 = 1_000_000.0;
    let mb = bytes as f64 / MB;
    if mb >= 1000.0 {
        format!("{:.1} GB", mb / 1000.0)
    } else if mb >= 0.95 {
        format!("{mb:.0} MB")
    } else {
        format!("{} kB", bytes.div_ceil(1000))
    }
}

/// Fetch into `dir`/got, saying how far it is. The files that are damaged.
fn get(
    shelf: &dyn Shelf,
    copy: &Manifest,
    dir: &Path,
    say: &Shared,
) -> Result<Vec<(String, Trouble)>, String> {
    let (all, mut done) = (copy.size().max(1), 0);
    let phase = format!("bringing back {}", copy.title);
    let mut step = |file: &Held| {
        tell(say, &phase, Some(done as f64 * 100.0 / all as f64));
        done += file.size;
        true
    };
    fetch(shelf, copy, &dir.join("got"), &mut step).map_err(|e| on_drive(&e))
}

/// What isn't there after all: what was damaged, what had no place, and what
/// wasn't on Drive to begin with.
fn lacking(copy: &Manifest, bad: Vec<(String, Trouble)>, left: Vec<String>) -> Vec<String> {
    let bad = bad.into_iter().map(|(name, _)| name);
    let waiting = copy.waiting.iter().map(|w| w.name.clone());
    let all = bad.chain(left).chain(waiting);
    let mut all: Vec<String> = all
        .map(|name| name.strip_prefix(MEDIA).unwrap_or(&name).to_string())
        .collect();
    all.sort();
    all.dedup();
    all
}

fn unusable(trouble: &Trouble) -> String {
    match trouble {
        Trouble::Damaged(why) => {
            format!("This copy can't be used: {why}. An older one in the list may be whole.")
        }
        other => on_drive(other),
    }
}

fn project(
    shelf: &DriveShelf,
    state: &Path,
    copy: &Manifest,
    documents: &Path,
    say: &Shared,
) -> Result<Got, String> {
    let _alone = alone(state)?;
    // Once as it comes, and once as a folder.
    room(documents, copy.size().saturating_mul(2))?;
    let dir = hidden(documents)?;
    let bad = get(shelf, copy, dir.path(), say)?;
    if let Some((_, why)) = bad.iter().find(|(name, _)| name == BOOK) {
        return Err(unusable(why));
    }
    tell(say, &format!("checking every word of {}", copy.title), None);
    let new = dir.path().join("new");
    let left = unfold(&dir.path().join("got"), &new).map_err(|e| unusable(&e))?;
    let name = shelf::file_name_for(&copy.title, Path::new("Project"));
    let at = loop {
        let to = free_destination(documents, &name);
        if shelf.stopped() {
            return Err(Trouble::Stopped.to_string());
        }
        match rename_new(&new, &to) {
            Ok(()) => break to,
            // Somebody was quicker.
            Err(_) if to.symlink_metadata().is_ok() => {}
            Err(e) => return Err(format!("{}: {e:#}", to.display())),
        }
    };
    atomic::sync_parent(&at);
    let lacks = lacking(copy, bad, left);
    Ok(Got::Project { at, lacks })
}

fn notes(
    shelf: &DriveShelf,
    state: &Path,
    copy: Manifest,
    library: &Library,
    say: &Shared,
) -> Result<Got, String> {
    let alone = alone(state)?;
    let parent = library.path.parent().ok_or("Commonplace has no folder")?;
    let mut first = copy.clone();
    first.files.retain(|f| !f.name.starts_with(MEDIA));
    room(parent, first.size().saturating_mul(2))?;
    let dir = hidden(parent)?;
    let bad = get(shelf, &first, dir.path(), say)?;
    tell(say, "checking every note", None);
    let (got, new) = (dir.path().join("got"), dir.path().join("new"));
    if shelf.stopped() {
        return Err(Trouble::Stopped.to_string());
    }
    // The app can still cancel while unpacking, or before it takes the result.
    let staged: Vec<_> = library
        .places
        .iter()
        .map(|(key, _)| (*key, dir.path().join(key)))
        .collect();
    unfold_brain(&got, &new, &staged).map_err(|e| unusable(&e))?;
    let (mut places, mut no_place) = (Vec::new(), 0);
    for ((_, from), (_, to)) in staged.iter().zip(&library.places) {
        if from.is_dir() {
            no_place += stage_places(from, to, &mut places).map_err(|e| e.to_string())?;
        }
    }
    // A place in a book that is here already stays, and isn't lacking.
    let lacks = lacking(&copy, bad, Vec::new());
    Ok(Got::Notes(Notes {
        dir,
        _alone: alone,
        places,
        no_place,
        copy,
        lacks,
    }))
}

/// Stage on the reader's filesystem, which can be separate from Documents.
/// Says how many can't be saved there: the notes come back without them.
fn stage_places(
    from: &Path,
    to: &Path,
    out: &mut Vec<(tempfile::TempPath, PathBuf)>,
) -> std::io::Result<usize> {
    let mut failed = 0;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let path = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            failed += stage_places(&entry.path(), &path, out)?;
            continue;
        }
        let put = || -> std::io::Result<Option<tempfile::TempPath>> {
            fs::create_dir_all(to)?;
            if !to.symlink_metadata()?.is_dir() {
                return Err(std::io::Error::other("The reading places need a folder."));
            }
            if path.try_exists()? {
                return Ok(None);
            }
            let mut file = tempfile::NamedTempFile::new_in(to)?;
            std::io::copy(&mut File::open(entry.path())?, &mut file)?;
            file.as_file().sync_all()?;
            Ok(Some(file.into_temp_path()))
        };
        match put() {
            Ok(file) => out.extend(file.map(|file| (file, path))),
            Err(_) => failed += 1,
        }
    }
    Ok(failed)
}

/// Save the inputs inside the new library before installing it. The
/// original temporary files may be on another drive and disappear on exit.
fn stage_reading_places(
    library: &Path,
    places: &[(tempfile::TempPath, PathBuf)],
) -> anyhow::Result<(Vec<ReadingPlace>, usize)> {
    if places.is_empty() {
        return Ok((Vec::new(), 0));
    }
    let folder = library.join(PLACES);
    fs::create_dir(&folder)?;
    let mut staged = Vec::with_capacity(places.len());
    for (stage, (file, target)) in places.iter().enumerate() {
        let put = || -> anyhow::Result<ReadingPlace> {
            let place = ReadingPlace {
                stage,
                target: target.clone(),
                #[cfg(unix)]
                parent: identity(
                    target
                        .parent()
                        .ok_or_else(|| anyhow::anyhow!("The reading place has no folder."))?
                        .symlink_metadata()?,
                ),
            };
            let mut out = tempfile::NamedTempFile::new_in(&folder)?;
            std::io::copy(&mut File::open(file)?, &mut out)?;
            out.as_file().sync_all()?;
            out.persist_noclobber(folder.join(stage.to_string()))?;
            Ok(place)
        };
        staged.extend(put());
    }
    let missing = places.len() - staged.len();
    if staged.is_empty() {
        fs::remove_dir(&folder)?;
        return Ok((staged, missing));
    }
    File::open(&folder)?.sync_all()?;
    atomic::sync_parent(&folder);
    Ok((staged, missing))
}

fn resume_reading_places(library: &Path, places: &mut Vec<ReadingPlace>) -> Vec<usize> {
    let mut completed = Vec::new();
    places.retain(|place| {
        let put = || -> anyhow::Result<()> {
            let parent = place
                .target
                .parent()
                .ok_or_else(|| anyhow::anyhow!("The reading place has no folder."))?;
            let (_held, folder) = project_folder(parent, Path::new(""))?;
            #[cfg(unix)]
            anyhow::ensure!(
                same_folder(identity(_held.metadata()?), place.parent),
                "The reading folder has moved."
            );
            let target = folder.join(
                place
                    .target
                    .file_name()
                    .ok_or_else(|| anyhow::anyhow!("The reading place has no name."))?,
            );
            if target.try_exists()? {
                return Ok(());
            }
            let (_stage, staged) = project_folder(library, Path::new(PLACES))?;
            let source = staged.join(place.stage.to_string());
            let mut tmp = tempfile::NamedTempFile::new_in(&folder)?;
            std::io::copy(
                &mut grimoire_core::book_copy::open_regular(&source)?,
                &mut tmp,
            )?;
            tmp.as_file().sync_all()?;
            match fs::hard_link(tmp.path(), &target) {
                Ok(()) => atomic::sync_parent(&target),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e.into()),
            }
            Ok(())
        };
        if put().is_err() {
            true
        } else {
            completed.push(place.stage);
            false
        }
    });
    completed
}

fn clear_reading_places(library: &Path, completed: Vec<usize>) {
    if let Ok((_stage, staged)) = project_folder(library, Path::new(PLACES)) {
        for place in completed {
            let _ = fs::remove_file(staged.join(place.to_string()));
        }
    }
    let _ = fs::remove_dir(library.join(PLACES));
}

/// Is this the folder that was written down, maybe before a restart? The disk
/// it's on can have another number since then.
#[cfg(unix)]
fn same_folder(now: (u64, u64), kept: (u64, u64)) -> bool {
    now.1 == kept.1
}

/// Is the drive out that had the library on it? Then the folder it was in has
/// gone too, or another one is in its place. The disk's number doesn't say it:
/// that can change at every start.
fn drive_is_out(coming: &Coming) -> bool {
    let Some(parent) = coming.library.parent() else {
        return false;
    };
    let Ok(_now) = parent.metadata() else {
        return true;
    };
    #[cfg(unix)]
    return coming.home.is_some_and(|home| home != identity(_now).1);
    #[cfg(not(unix))]
    return false;
}

#[cfg(unix)]
fn identity(folder: fs::Metadata) -> (u64, u64) {
    use std::os::unix::fs::MetadataExt;
    (folder.dev(), folder.ino())
}

// The restore lock covers choosing a free record as well as writing it.
// Keep the original name and format for the first library.
fn keep(state: &Path, coming: &mut Coming) -> Result<(), String> {
    let mut path = state.join(COMING);
    if let Some(record) = &coming.record {
        path.clone_from(record);
    } else {
        let mut i = 0u32;
        loop {
            match path.symlink_metadata() {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
                Err(e) => return Err(e.to_string()),
                Ok(m) => {
                    // A retry may have saved the list before being interrupted.
                    if m.is_file()
                        && let Ok(bytes) = fs::read(&path)
                        && let Ok(saved) = serde_json::from_slice::<Coming>(&bytes)
                        && saved == *coming
                    {
                        coming.record = Some(path);
                        return Ok(());
                    }
                    i += 1;
                    path = state.join(format!("coming-{i}.json"));
                }
            }
        }
    }
    if coming.done() {
        return match fs::remove_file(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
            _ => Ok(()),
        };
    }
    fs::create_dir_all(state).map_err(|e| e.to_string())?;
    let text = serde_json::to_vec(coming).map_err(|e| e.to_string())?;
    atomic::write(&path, &text).map_err(|e| format!("{e:#}"))?;
    #[cfg(unix)]
    File::open(state)
        .and_then(|d| d.sync_all())
        .map_err(|e| e.to_string())?;
    coming.record = Some(path);
    Ok(())
}

fn retire_media(state: &Path, mut coming: Coming, changed: bool) -> Result<Got, String> {
    coming.copy.files.clear();
    coming.places.clear();
    keep(state, &mut coming)?;
    Ok(Got::Media {
        changed,
        left: coming,
        gone: 0,
    })
}

/// One of the books, the smallest first, so that what is known stays up to
/// date. One that is damaged on Drive is given up.
fn media(shelf: &dyn Shelf, state: &Path, mut coming: Coming, say: &Shared) -> Result<Got, String> {
    let _alone = alone(state)?;
    let library = coming.library.clone();
    let parent = library.parent().ok_or("Commonplace has no folder")?;
    if let Some(path) = &coming.record {
        // A different window may already have finished or reused this slot.
        match fs::read(path) {
            Ok(bytes) => {
                let current: Coming = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
                if current.library == library {
                    coming.copy = current.copy;
                    coming.damaged = current.damaged;
                    coming.places = current.places;
                    #[cfg(unix)]
                    {
                        (coming.folder, coming.home) = (current.folder, current.home);
                    }
                } else {
                    coming.copy.files.clear();
                    coming.places.clear();
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                coming.copy.files.clear();
                coming.places.clear();
            }
            Err(e) => return Err(e.to_string()),
        }
        if coming.done() {
            return Ok(Got::Media {
                changed: false,
                left: coming,
                gone: 0,
            });
        }
    } else {
        keep(state, &mut coming)?;
    }
    const UNAVAILABLE: &str = "Commonplace can't be opened. Downloads will try again.";
    // Another library, or what lies there while the drive is out.
    #[cfg(unix)]
    let another = |coming: Coming| {
        if drive_is_out(&coming) {
            return Err(UNAVAILABLE.into());
        }
        retire_media(state, coming, true)
    };
    #[cfg(unix)]
    if let Some(expected) = coming.folder
        && let Ok(now) = library.symlink_metadata().map(identity)
        && !same_folder(now, expected)
    {
        return another(coming);
    }
    let (_root, at) = match project_folder(&library, Path::new("")) {
        Ok(held) => held,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && !drive_is_out(&coming) => {
            return retire_media(state, coming, false);
        }
        Err(_) => return Err(UNAVAILABLE.into()),
    };
    // The descriptor keeps reads and writes in the same library, even if it moves.
    let at = at.join(".");
    #[cfg(unix)]
    let held = _root.metadata().map(identity).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    if (coming.folder).is_some_and(|expected| !same_folder(held, expected)) {
        return another(coming);
    }
    let moved = || -> Result<bool, String> {
        #[cfg(unix)]
        match library.symlink_metadata() {
            Ok(m) => Ok(identity(m) != held),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(true),
            Err(_) => Err(UNAVAILABLE.into()),
        }
        #[cfg(not(unix))]
        Ok(false)
    };
    match at.join("store").symlink_metadata() {
        Ok(m) if m.is_dir() => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            // It was deleted or moved, and nobody waits for its books.
            return retire_media(state, coming, false);
        }
        _ => return Err(UNAVAILABLE.into()),
    }
    let completed = resume_reading_places(&at, &mut coming.places);
    if !completed.is_empty() {
        keep(state, &mut coming)?;
        clear_reading_places(&at, completed);
    }
    if !coming.places.is_empty() && coming.copy.files.is_empty() {
        return Err("Some reading places could not be saved. WrOS will try them again.".into());
    }
    let files = match project_folder(&at, Path::new("files")) {
        Ok(held) => Some(held),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => return Err(UNAVAILABLE.into()),
    };
    let mut all = std::mem::take(&mut coming.copy.files);
    all.sort_by_key(|f| f.size);
    let mut conflict = None;
    let mut missing = Vec::new();
    for file in all {
        let Some((_, folder)) = &files else {
            missing.push(file);
            continue;
        };
        let Some(name) = file.name.strip_prefix(MEDIA) else {
            return Err("The list of files for this download can't be read.".into());
        };
        let path = folder.join(name);
        match path.symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => missing.push(file),
            Ok(m)
                if m.is_file()
                    && m.len() == file.size
                    && grimoire_copy::Mark::of(&path)
                        .is_ok_and(|mark| mark.sha256 == file.sha256) => {}
            _ => {
                conflict = Some(library.join(&file.name));
                coming.copy.files.push(file);
            }
        }
    }
    if missing.is_empty()
        && let Some(path) = conflict
    {
        return Err(format!(
            "WrOS can't verify {}. Move it aside to let the download finish.",
            crate::books::pretty(&path)
        ));
    }
    let mut gone = coming.damaged;
    if let Some(file) = missing.first().cloned() {
        // The smallest comes first, so nothing else would fit either.
        if let Some((need, _)) = prepare_download(parent, file.size.saturating_mul(2))? {
            return Err(format!(
                "Commonplace's files wait on Google Drive until this laptop has more room. The \
                 next one needs {} free.",
                size(need)
            ));
        }
        let one = (|| {
            let mut copy = coming.copy.clone();
            copy.files = vec![file.clone()];
            // It may only have been damaged on the way, so there's a second try.
            for _ in 0..2 {
                let dir = hidden(parent)?;
                let fetched = get(shelf, &copy, dir.path(), say);
                if moved()? {
                    return Err(UNAVAILABLE.into());
                }
                let bad = fetched?;
                let got = dir.path().join("got").join(&file.name);
                if bad.is_empty() && shelve(&got, &file.sha256, &at).map_err(|e| on_drive(&e))? {
                    return Ok(true);
                }
            }
            Ok::<_, String>(false)
        })();
        // Otherwise it's tried again later.
        if let Ok(there) = one {
            gone = gone.saturating_add(usize::from(!there));
            coming.damaged = gone;
            missing.remove(0);
        }
    }
    if moved()? {
        return retire_media(state, coming, true);
    }
    coming.copy.files.extend(missing);
    keep(state, &mut coming)?;
    Ok(Got::Media {
        left: coming,
        gone,
        changed: false,
    })
}

#[cfg(test)]
#[cfg(target_os = "linux")]
mod tests {
    use super::*;
    use crate::copies::{Ask, Copier, Others};
    use crate::drive_shelf::tests::drive;
    use grimoire_brain::bounded_store::PagedBrain;
    use grimoire_brain::library::{Edition, bibliography_for_work};
    use grimoire_brain::model::{Builtin, Place};

    const SCENE: &str = "manuscript/01-The-Harbour/01-Lamp.md";

    struct Laptop {
        dir: TempDir,
        back: BringBack,
    }

    /// A laptop whose Drive has a copy of everything that `fill` made.
    fn laptop(fill: impl Fn(&Laptop)) -> Laptop {
        let dir = tempfile::tempdir().unwrap();
        drive(&dir.path().join("drive"));
        let back = BringBack::new(&dir.path().join("state"));
        let red = Laptop { dir, back };
        fs::create_dir_all(red.documents()).unwrap();
        fill(&red);
        red.copy();
        red
    }

    impl Laptop {
        fn documents(&self) -> PathBuf {
            self.dir.path().canonicalize().unwrap().join("Documents")
        }

        fn library(&self) -> Library {
            Library {
                path: self.documents().join("Commonplace"),
                places: vec![("reader", self.dir.path().join("reader"))],
            }
        }

        fn project(&self) -> PathBuf {
            let root = self.documents().join("The Lamp");
            fs::create_dir_all(root.join(SCENE).parent().unwrap()).unwrap();
            fs::write(root.join("novel.toml"), "title = \"The Lamp\"\n").unwrap();
            fs::write(root.join(SCENE), "Wren lit the lamp.\n").unwrap();
            fs::create_dir_all(root.join("images")).unwrap();
            fs::write(root.join("images/lamp.png"), "a lamp").unwrap();
            crate::book_file::give(&root).unwrap();
            root
        }

        /// With the cache that the library before it had, as in WrOS.
        fn open(&self, path: &Path) -> PagedBrain {
            PagedBrain::open_library(path, &self.dir.path().join("cache")).unwrap()
        }

        /// Two notes and a book.
        fn commonplace(&self) {
            let mut brain = self.open(&self.library().path);
            for text in ["Wren keeps the lamp", "Quillon"] {
                brain.create_note_with_text(Place::default(), text).unwrap();
            }
            let work = bibliography_for_work(Builtin::Book, "Lamps", &[]);
            let edition = Edition::new(work, 1);
            let key = brain.create_work(Place::default(), edition).unwrap();
            let book = self.dir.path().join("Lamps.pdf");
            fs::write(&book, "pages about lamps").unwrap();
            brain.attach_media(key, &book).unwrap();
            let places = &self.library().places[0].1;
            fs::create_dir_all(places).unwrap();
            fs::write(places.join("a.json"), "{\"page\":7}").unwrap();
        }

        fn drive(&self) -> (PathBuf, Env) {
            drive(&self.dir.path().join("drive"))
        }

        /// Everything here goes to Drive.
        fn copy(&self) {
            let mut copier = Copier::new(&self.dir.path().join("state"));
            copier.agree(true).unwrap();
            let mut asks = Vec::new();
            let library = self.library();
            if library.path.is_dir() {
                asks.push(Ask::Brain(library.path, library.places));
            }
            let others = Others {
                documents: self.documents(),
                known: Vec::new(),
            };
            let (script, env) = self.drive();
            copier.start(script, env, asks, Some(others));
            let from = Instant::now();
            while copier.is_running() {
                assert!(from.elapsed() < Duration::from_secs(60));
                copier.tick();
                std::thread::sleep(Duration::from_millis(5));
            }
            assert!(copier.kept.things.values().all(|t| t.why.is_none()));
        }

        fn wait(&mut self) -> Option<Result<Got, String>> {
            let from = Instant::now();
            loop {
                let got = self.back.tick();
                if self.back.job.is_none() {
                    return got;
                }
                assert!(from.elapsed() < Duration::from_secs(60));
                std::thread::sleep(Duration::from_millis(5));
            }
        }

        fn look(&mut self) -> Looked {
            let (script, env) = self.drive();
            self.back.look(script, env);
            match self.wait() {
                Some(Ok(Got::There(there))) => there,
                other => panic!("{other:?}"),
            }
        }

        fn bring(&mut self) -> Result<Got, String> {
            let copy = self.look().found.remove(0).manifest;
            self.start(copy);
            self.wait().unwrap()
        }

        fn start(&mut self, copy: Manifest) {
            let (script, env) = self.drive();
            let (documents, library) = (self.documents(), self.library());
            self.back.bring(script, env, copy, documents, library);
        }

        fn notes(&mut self) -> Notes {
            match self.bring() {
                Ok(Got::Notes(notes)) => notes,
                other => panic!("{other:?}"),
            }
        }

        fn media(&mut self) -> Option<Result<Got, String>> {
            self.back.next = None;
            let (script, env) = self.drive();
            self.back.tick_media(script, env);
            self.wait()
        }

        /// The one file on Drive whose name has this in it.
        fn on_drive(&self, what: &str) -> PathBuf {
            fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
                for entry in fs::read_dir(dir).unwrap() {
                    let path = entry.unwrap().path();
                    if path.is_dir() {
                        walk(&path, out);
                    } else {
                        out.push(path);
                    }
                }
            }
            let mut all = Vec::new();
            walk(&self.dir.path().join("drive/drive"), &mut all);
            all.retain(|p| p.to_string_lossy().contains(what));
            assert_eq!(all.len(), 1, "{what}: {all:?}");
            all.remove(0)
        }

        fn names(&self) -> Vec<String> {
            let mut all: Vec<String> = fs::read_dir(self.documents())
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            all.sort();
            all
        }
    }

    fn bodies(brain: &mut PagedBrain) -> Vec<String> {
        let rows = brain.children(None, 0, 120).unwrap();
        let mut all: Vec<String> = rows.into_iter().map(|r| r.body).collect();
        all.sort();
        all
    }

    #[test]
    fn r2_app_reports_a_bad_list() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join(COMING), b"?").unwrap();
        let mut back = BringBack::new(d.path());
        assert!(matches!(back.tick(), Some(Err(_))));
    }
    #[test]
    fn r2_app_reports_a_failed_start() {
        let mut red = laptop(Laptop::commonplace);
        NO_THREAD.set(true);
        let (script, env) = red.drive();
        red.back.look(script, env);
        assert!(matches!(red.back.tick(), Some(Err(_))));
    }
    #[test]
    fn r2_app_no_notes_without_a_durable_list() {
        let mut red = laptop(Laptop::commonplace);
        let library = red.library().path;
        fs::remove_dir_all(&library).unwrap();
        let notes = red.notes();
        let obstacle = red.dir.path().join("blocked");
        fs::write(&obstacle, "Other").unwrap();
        red.back.state = obstacle;
        assert!(red.back.settle(&notes, &library, false).is_err());
        assert!(!library.exists());
    }
    #[test]
    fn r2_app_the_last_download_remembers_damage() {
        let mut red = laptop(|red| {
            red.commonplace();
            let mut brain = red.open(&red.library().path);
            let work = bibliography_for_work(Builtin::Book, "Lights", &[]);
            let key = brain
                .create_work(Place::default(), Edition::new(work, 1))
                .unwrap();
            let file = red.dir.path().join("light.pdf");
            fs::write(&file, "More pages about the lights.").unwrap();
            brain.attach_media(key, &file).unwrap();
        });
        let library = red.library().path;
        fs::remove_dir_all(&library).unwrap();
        let notes = red.notes();
        red.back.settle(&notes, &library, false).unwrap();
        drop(notes);
        let sum = grimoire_copy::Mark::of_bytes(b"pages about lamps").sha256;
        fs::write(red.on_drive(&sum), "pages about lambs").unwrap();
        assert!(matches!(red.media(), Some(Ok(Got::Media { gone: 1, .. }))));
        assert!(matches!(red.media(), Some(Ok(Got::Media { gone: 1, .. }))));
    }
    #[test]
    fn a_project_comes_into_a_new_folder() {
        let mut red = laptop(|red| drop(red.project()));
        let first = red.documents().join("The Lamp");
        fs::write(first.join(SCENE), "It went out.\n").unwrap();
        for name in ["The Lamp 2", "The Lamp 3"] {
            let Ok(Got::Project { at, lacks }) = red.bring() else {
                panic!("no project");
            };
            assert_eq!(
                (at.as_path(), lacks),
                (red.documents().join(name).as_path(), vec![])
            );
            let scene = fs::read_to_string(at.join(SCENE)).unwrap();
            assert_eq!(scene, "Wren lit the lamp.\n");
            assert_eq!(fs::read(at.join("images/lamp.png")).unwrap(), b"a lamp");
            assert!(crate::books::is_book(&at));
        }
        // What was here is as it was.
        let here = fs::read_to_string(first.join(SCENE)).unwrap();
        assert_eq!(here, "It went out.\n");
        assert_eq!(red.names(), ["The Lamp", "The Lamp 2", "The Lamp 3"]);
    }

    #[test]
    fn a_damaged_book_file_is_refused_and_a_damaged_picture_is_named() {
        let mut red = laptop(|red| drop(red.project()));
        let sum = grimoire_copy::Mark::of_bytes(b"a lamp").sha256;
        fs::write(red.on_drive(&sum), "a lamb").unwrap();
        let Ok(Got::Project { at, lacks }) = red.bring() else {
            panic!("no project");
        };
        assert_eq!(lacks, ["images/lamp.png"]);
        assert!(at.join(SCENE).is_file() && !at.join("images/lamp.png").exists());
        let book = red.on_drive("/book-");
        let mut bytes = fs::read(&book).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 1;
        fs::write(&book, bytes).unwrap();
        let why = red.bring().unwrap_err();
        assert!(why.starts_with("This copy can't be used: "), "{why}");
        assert!(
            why.ends_with("An older one in the list may be whole."),
            "{why}"
        );
        assert_eq!(red.names(), ["The Lamp", "The Lamp 2"]);
    }

    #[test]
    fn stopping_and_no_connection_leave_nothing_behind() {
        let mut red = laptop(|red| drop(red.project()));
        let copy = red.look().found.remove(0).manifest;
        fs::write(red.dir.path().join("drive/hang"), "").unwrap();
        red.start(copy.clone());
        assert!(red.back.is_busy());
        red.back.cancel();
        assert_eq!(red.wait().unwrap().unwrap_err(), "stopped");
        fs::remove_file(red.dir.path().join("drive/hang")).unwrap();
        let said = r#"{"ok":true,"data":{"trouble":"offline","why":"Why."}}"#;
        fs::write(red.dir.path().join("drive/says"), said).unwrap();
        red.start(copy);
        let why = red.wait().unwrap().unwrap_err();
        assert_eq!(why, "Google Drive: it can't be reached just now");
        assert_eq!(red.names(), ["The Lamp"]);
    }

    #[test]
    fn r7c_restore_leaves_unrelated_hidden_folders_alone() {
        let mut red = laptop(|red| drop(red.project()));
        let old = red.documents().join(".bring-back-research");
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join("draft"), "A first line").unwrap();
        red.bring().unwrap();
        assert_eq!(
            fs::read_to_string(old.join("draft")).unwrap(),
            "A first line"
        );
    }

    #[test]
    fn one_window_at_a_time_and_what_a_power_cut_left_goes() {
        let mut red = laptop(|red| drop(red.project()));
        let old = hidden(&red.documents()).unwrap().keep();
        fs::create_dir_all(old.join("got")).unwrap();
        let other = alone(&red.dir.path().join("state")).unwrap();
        let why = red.bring().unwrap_err();
        assert!(why.starts_with("Another window"), "{why}");
        assert!(old.exists(), "the other window may be using it");
        drop(other);
        red.bring().unwrap();
        assert_eq!(red.names(), ["The Lamp", "The Lamp 2"]);
    }

    /// The disk can have another number at every start.
    #[test]
    fn what_a_power_cut_left_goes_when_the_disk_has_another_number() {
        use std::os::unix::fs::MetadataExt as _;
        let dir = tempfile::tempdir().unwrap();
        let old = hidden(dir.path()).unwrap().keep();
        fs::write(old.join("got"), "A download").unwrap();
        let mark = restore_mark(&old).unwrap();
        assert!(mark.is_dir());
        let name = mark.file_name().unwrap().to_str().unwrap();
        let disk = old.metadata().unwrap().dev();
        let before = name.replace(&format!("-{disk}-"), &format!("-{}-", disk + 1));
        fs::rename(&mark, old.join(before)).unwrap();
        let other = dir.path().join(format!("{HIDDEN}other"));
        fs::create_dir_all(other.join(name)).unwrap();
        room(dir.path(), 1).unwrap();
        let _new = hidden(dir.path()).unwrap();
        assert!(!old.exists());
        assert!(other.exists(), "the mark is another folder's");
    }

    #[test]
    fn a_full_disk_is_noticed_first() {
        let dir = tempfile::tempdir().unwrap();
        room(dir.path(), 1).unwrap();
        let why = room(dir.path(), u64::MAX / 2).unwrap_err();
        assert!(why.starts_with("There isn't enough room"), "{why}");
        assert_eq!(size(12), "1 kB");
        assert_eq!(size(3_400_000), "3 MB");
        assert_eq!(size(2_350_000_000), "2.4 GB");
    }

    #[test]
    fn r4_app_notes_only_need_room_for_the_first_download() {
        let mut red = laptop(Laptop::commonplace);
        let mut copy = red.look().found.remove(0).manifest;
        let library = red.library();
        let (script, env) = red.drive();
        let stop = Arc::new(AtomicBool::new(false));
        let shelf = DriveShelf::new(script, env, stop);
        let audio = copy
            .files
            .iter_mut()
            .find(|f| f.name.starts_with(MEDIA))
            .unwrap();
        audio.size = 1_000_000_000;
        let notes_size: u64 = copy
            .files
            .iter()
            .filter(|f| !f.name.starts_with(MEDIA))
            .map(|f| f.size)
            .sum();
        let say = Shared::default();
        TEST_FREE.set(Some(RESERVE + notes_size * 2 - 1));
        let no_room = notes(&shelf, &red.back.state, copy.clone(), &library, &say);
        TEST_FREE.set(Some(RESERVE + notes_size * 2));
        let fits = notes(&shelf, &red.back.state, copy, &library, &say);
        TEST_FREE.set(None);
        assert!(no_room.unwrap_err().contains("isn't enough room"));
        assert!(matches!(fits, Ok(Got::Notes(_))), "{fits:?}");
    }

    #[test]
    fn stopping_before_placement_does_not_publish_notes_or_places() {
        let mut red = laptop(Laptop::commonplace);
        let library = red.library();
        let place = library.places[0].1.join("a.json");
        fs::remove_file(&place).unwrap();
        let copy = red.look().found.remove(0).manifest;
        red.start(copy);
        // The result has arrived but the app hasn't taken it in yet.
        let got = red
            .back
            .job
            .as_ref()
            .unwrap()
            .result
            .recv()
            .unwrap()
            .unwrap();
        let Got::Notes(notes) = got else {
            panic!("no notes")
        };
        red.back.cancel();
        assert!(red.back.settle(&notes, &library.path, false).is_err());
        drop(notes);
        assert!(!place.exists());
        assert_eq!(red.names(), ["Commonplace"]);
    }

    #[test]
    fn restored_places_leave_current_progress_and_links_alone() {
        let mut red = laptop(Laptop::commonplace);
        let library = red.library();
        let place = library.places[0].1.join("a.json");
        fs::write(&place, "page 10").unwrap();
        let notes = red.notes();
        red.back.settle(&notes, &library.path, false).unwrap();
        drop(notes);
        assert_eq!(fs::read(&place).unwrap(), b"page 10");
        fs::remove_file(&place).unwrap();
        let missing = red.dir.path().join("elsewhere");
        std::os::unix::fs::symlink(&missing, &place).unwrap();
        let notes = red.notes();
        red.back.settle(&notes, &library.path, false).unwrap();
        assert!(!missing.exists());
        assert!(place.is_symlink());
    }

    #[test]
    fn restored_notes_keep_the_other_places_if_one_cannot_be_saved() {
        let mut red = laptop(Laptop::commonplace);
        let library = red.library();
        let reader = &library.places[0].1;
        fs::remove_file(reader.join("a.json")).unwrap();
        let mut notes = red.notes();
        assert_eq!(notes.places.len(), 1);
        let (staged, _) = &notes.places[0];
        fs::remove_file(staged).unwrap();

        let other = tempfile::NamedTempFile::new_in(reader).unwrap();
        fs::write(other.path(), r#"{"page":4}"#).unwrap();
        let place = reader.join("b.json");
        notes.places.push((other.into_temp_path(), place.clone()));

        let settled = red.back.settle(&notes, &library.path, false);
        assert_eq!(
            fs::read_to_string(place).as_deref().ok(),
            Some(r#"{"page":4}"#)
        );
        let settled = settled.unwrap();
        assert_eq!(settled.missing_places, 1);
        assert!(settled.at.join("store").is_dir());
    }

    #[test]
    fn notes_come_back_even_if_no_reading_place_can_be_put_back() {
        let mut red = laptop(Laptop::commonplace);
        let library = red.library();
        let reader = &library.places[0].1;
        fs::remove_dir_all(reader).unwrap();
        fs::write(reader, "a file has the folder's name").unwrap();
        let notes = red.notes();
        let put = red.back.settle(&notes, &library.path, false).unwrap();
        assert_eq!(put.missing_places, 1);
        assert!(put.at.join("store").is_dir());
        assert!(reader.is_file());
    }

    #[test]
    fn a_full_disk_is_named_while_files_still_have_to_come() {
        let (red, _) = waiting_for_lamps();
        let coming = red.back.coming.clone().unwrap();
        let (script, env) = red.drive();
        let shelf = DriveShelf::new(script, env, Arc::default());
        let say = Shared::default();
        TEST_FREE.set(Some(RESERVE));
        let full = media(&shelf, &red.back.state, coming.clone(), &say);
        TEST_FREE.set(None);
        let why = full.unwrap_err();
        assert!(why.contains("room"), "{why}");
        // Nothing was given up: it comes once there is room.
        let room = media(&shelf, &red.back.state, coming, &say);
        assert!(matches!(room, Ok(Got::Media { left, gone: 0, .. }) if left.done()));
    }

    fn waiting_for_lamps() -> (Laptop, PathBuf) {
        let mut red = laptop(Laptop::commonplace);
        let library = red.library().path;
        let notes = red.notes();
        let at = red.back.settle(&notes, &library, false).unwrap().at;
        (red, at)
    }

    #[test]
    fn media_does_not_follow_a_replacement_commonplace() {
        for during_download in [false, true] {
            let (mut red, at) = waiting_for_lamps();
            let moved = at.with_extension("old");
            let (script, mut env) = red.drive();
            if during_download {
                let fixture = fs::read_to_string(&script).unwrap();
                let get = "elif request['op'] == 'copy-get':\n";
                let move_notes = "    library = Path(os.environ['TEST_LIBRARY'])\n    library.rename(library.with_suffix('.old'))\n    (library / 'store').mkdir(parents=True)\n";
                assert!(fixture.contains(get));
                fs::write(&script, fixture.replace(get, &format!("{get}{move_notes}"))).unwrap();
                env.push(("TEST_LIBRARY", at.clone()));
            } else {
                fs::rename(&at, &moved).unwrap();
                fs::create_dir_all(at.join("store")).unwrap();
            }

            red.back.tick_media(script, env);
            let result = red.wait();
            assert!(at.join("store").is_dir());
            assert!(moved.join("store").is_dir());
            let sum = grimoire_copy::Mark::of_bytes(b"pages about lamps").sha256;
            assert!(
                !at.join("files").join(&sum).exists(),
                "wrote into another library"
            );
            assert!(!moved.join("files").join(sum).exists());
            assert!(
                matches!(result, Some(Err(why)) if why.contains("folder for these downloads has changed"))
            );
            red.back = BringBack::new(&red.dir.path().join("state"));
            assert_eq!(red.back.still_there(), None);
        }
    }

    #[test]
    fn an_unreadable_store_keeps_its_downloads_after_restart() {
        let (mut red, at) = waiting_for_lamps();
        let store = at.join("store");
        let safe = at.join("safe");
        fs::rename(&store, &safe).unwrap();
        std::os::unix::fs::symlink(&store, &store).unwrap();
        red.media();
        fs::remove_file(&store).unwrap();
        fs::rename(&safe, &store).unwrap();
        red.back = BringBack::new(&red.dir.path().join("state"));
        assert_eq!(red.back.still_there(), Some((1, 17)));
        assert!(matches!(red.media(), Some(Ok(Got::Media { gone: 0, .. }))));
    }

    #[test]
    fn matching_length_does_not_make_a_different_file_complete() {
        let (mut red, at) = waiting_for_lamps();
        let sum = grimoire_copy::Mark::of_bytes(b"pages about lamps").sha256;
        let file = at.join("files").join(&sum);
        fs::create_dir_all(at.join("files")).unwrap();
        fs::write(&file, "pages about lambs").unwrap();
        let result = red.media();
        assert_eq!(fs::read(&file).unwrap(), b"pages about lambs");
        assert!(matches!(result, Some(Err(_))), "{result:?}");
        assert!(red.back.sums(&at).contains(&sum));
        fs::remove_file(&file).unwrap();
        red.media();
        assert_eq!(fs::read(file).unwrap(), b"pages about lamps");
        assert_eq!(red.back.still_there(), None);
    }

    #[test]
    fn both_restored_libraries_get_their_files_after_restart() {
        let (mut red, first) = waiting_for_lamps();
        let notes = red.notes();
        let second = red
            .back
            .settle(&notes, &red.library().path, false)
            .unwrap()
            .at;
        drop(notes);
        let sum = grimoire_copy::Mark::of_bytes(b"pages about lamps").sha256;
        assert!(red.back.sums(&first).contains(&sum));
        assert!(red.back.sums(&second).contains(&sum));
        red.back = BringBack::new(&red.dir.path().join("state"));
        assert_eq!(red.back.still_there(), Some((2, 34)));
        red.media();
        red.media();
        assert_eq!(red.back.still_there(), None);
        for at in [first, second] {
            assert_eq!(
                fs::read(at.join("files").join(&sum)).unwrap(),
                b"pages about lamps"
            );
        }
    }

    #[test]
    fn installed_notes_keep_their_downloads_when_the_list_cannot_be_saved() {
        let mut red = laptop(Laptop::commonplace);
        let library = red.library().path;
        let notes = red.notes();
        let list = red.dir.path().join("state").join(COMING);
        fs::create_dir(&list).unwrap();
        let _ = red.back.settle(&notes, &library, false);
        drop(notes);
        let at = red.documents().join("Commonplace from Google Drive");
        assert!(at.join("store").is_dir());
        fs::remove_dir(list).unwrap();
        assert_eq!(red.back.still_there(), Some((1, 17)));
        red.media();
        let sum = grimoire_copy::Mark::of_bytes(b"pages about lamps").sha256;
        assert_eq!(
            fs::read(at.join("files").join(sum)).unwrap(),
            b"pages about lamps"
        );
    }

    #[test]
    fn commonplace_comes_back_with_its_notes_first() {
        let mut red = laptop(Laptop::commonplace);
        let library = red.library();
        fs::remove_dir_all(&library.path).unwrap();
        fs::remove_dir_all(&library.places[0].1).unwrap();
        let notes = red.notes();
        assert_eq!(notes.lacks, Vec::<String>::new());
        let put = red.back.settle(&notes, &library.path, false).unwrap();
        assert_eq!(put.at, library.path);
        assert!(put.in_place);
        assert_eq!(put.missing_places, 0);
        drop(notes);
        let all = bodies(&mut red.open(&library.path));
        assert!(all.contains(&"Wren keeps the lamp".to_string()), "{all:?}");
        let place = fs::read_to_string(library.places[0].1.join("a.json")).unwrap();
        assert_eq!(place, "{\"page\":7}");
        // Its book is still on Drive, also after a restart.
        let sum = grimoire_copy::Mark::of_bytes(b"pages about lamps").sha256;
        let book = library.path.join("files").join(&sum);
        assert_eq!(red.back.still_there(), Some((1, 17)));
        assert!(red.back.sums(&library.path).contains(&sum) && !book.exists());
        red.back = BringBack::new(&red.dir.path().join("state"));
        assert!(red.back.sums(&library.path).contains(&sum));
        // Without a connection it waits, and says nothing.
        let says = red.dir.path().join("drive/says");
        let said = r#"{"ok":true,"data":{"trouble":"offline","why":"Why."}}"#;
        fs::write(&says, said).unwrap();
        assert!(red.media().is_none());
        assert_eq!(red.back.still_there(), Some((1, 17)));
        fs::remove_file(says).unwrap();
        assert!(matches!(red.media(), Some(Ok(Got::Media { gone: 0, .. }))));
        assert_eq!(fs::read(book).unwrap(), b"pages about lamps");
        assert_eq!(red.back.still_there(), None);
        assert_eq!(BringBack::new(&red.dir.path().join("state")).coming, None);
        assert_eq!(red.names(), ["Commonplace"]);
    }

    #[test]
    fn notes_that_are_here_are_never_replaced() {
        let mut red = laptop(Laptop::commonplace);
        let library = red.library().path;
        let notes = red.notes();
        let put = red.back.settle(&notes, &library, false).unwrap();
        assert!(!put.in_place);
        assert_eq!(
            put.at,
            red.documents().join("Commonplace from Google Drive")
        );
        let here = bodies(&mut red.open(&library));
        assert_eq!(here, bodies(&mut red.open(&put.at)));
        drop(notes);
        // An empty one makes room, and isn't deleted.
        let notes = red.notes();
        let put = red.back.settle(&notes, &library, true).unwrap();
        assert_eq!(put.at, library);
        assert!(put.in_place);
        drop(notes);
        let all = [
            "Commonplace",
            "Commonplace (empty)",
            "Commonplace from Google Drive",
        ];
        assert_eq!(red.names(), all);
    }

    /// The laptop was switched off and on. Nobody touched the folder, and the
    /// system gave its disk another number, as Linux may at every start.
    #[test]
    fn books_still_come_after_a_restart_gave_the_disk_another_number() {
        let (mut red, at) = waiting_for_lamps();
        let list = red.dir.path().join("state").join(COMING);
        let mut kept: serde_json::Value =
            serde_json::from_slice(&fs::read(&list).unwrap()).unwrap();
        let disk = kept["folder"][0].as_u64().unwrap();
        kept["folder"][0] = (disk + 1).into();
        fs::write(&list, serde_json::to_vec(&kept).unwrap()).unwrap();
        red.back = BringBack::new(&red.dir.path().join("state"));
        assert_eq!(red.back.still_there().map(|(files, _)| files), Some(1));

        let said = red.media();
        red.back = BringBack::new(&red.dir.path().join("state"));
        let sum = grimoire_copy::Mark::of_bytes(b"pages about lamps").sha256;
        assert!(
            at.join("files").join(&sum).is_file() || red.back.still_there().is_some(),
            "the book is on Drive, and WrOS stopped asking for it: {said:?}"
        );
    }

    #[test]
    fn reading_places_still_come_after_a_restart_gave_the_disk_another_number() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let (library, reader) = (root.join("library"), root.join("reader"));
        fs::create_dir(&library).unwrap();
        fs::create_dir(&reader).unwrap();
        let place = tempfile::NamedTempFile::new_in(&root).unwrap();
        fs::write(place.path(), "page 3").unwrap();
        let target = reader.join("a.json");
        let staged = [(place.into_temp_path(), target.clone())];
        let (mut places, missing) = stage_reading_places(&library, &staged).unwrap();
        assert_eq!((places.len(), missing), (1, 0));
        places[0].parent.0 += 1;
        resume_reading_places(&library, &mut places);
        assert_eq!(fs::read(&target).ok().as_deref(), Some(&b"page 3"[..]));
        assert!(places.is_empty());
    }

    /// Documents is on a drive of its own, and it's out for a moment.
    #[test]
    fn books_still_come_after_the_drive_with_documents_was_out() {
        let (mut red, at) = waiting_for_lamps();
        let out = red.dir.path().join("the drive, in a pocket");
        fs::rename(red.documents(), &out).unwrap();
        let said = red.media();
        fs::rename(&out, at.parent().unwrap()).unwrap();
        red.back = BringBack::new(&red.dir.path().join("state"));
        assert_eq!(
            red.back.still_there().map(|(files, _)| files),
            Some(1),
            "the book is on Drive, and WrOS stopped asking for it: {said:?}"
        );
    }

    /// The same, and something lies in the folder that the drive is put on.
    #[test]
    fn books_still_come_after_the_drive_was_out_over_a_folder_with_files() {
        let (mut red, at) = waiting_for_lamps();
        let list = red.dir.path().join("state").join(COMING);
        let mut kept: serde_json::Value =
            serde_json::from_slice(&fs::read(&list).unwrap()).unwrap();
        let disk = kept["folder"][0].as_u64().unwrap();
        kept["folder"][0] = (disk + 1).into();
        fs::write(&list, serde_json::to_vec(&kept).unwrap()).unwrap();
        red.back = BringBack::new(&red.dir.path().join("state"));
        let out = red.dir.path().join("the drive, in a pocket");
        fs::rename(red.documents(), &out).unwrap();
        let under = at.parent().unwrap();
        fs::create_dir(under).unwrap();
        fs::write(under.join("shopping.txt"), "Oil").unwrap();
        let said = red.media();
        fs::remove_dir_all(under).unwrap();
        fs::rename(&out, under).unwrap();
        red.back = BringBack::new(&red.dir.path().join("state"));
        assert_eq!(
            red.back.still_there().map(|(files, _)| files),
            Some(1),
            "the book is on Drive, and WrOS stopped asking for it: {said:?}"
        );
    }

    /// The same, and it's another Commonplace that lies there.
    #[test]
    fn books_still_come_after_the_drive_was_out_over_another_library() {
        let (mut red, at) = waiting_for_lamps();
        let out = red.dir.path().join("the drive, in a pocket");
        fs::rename(red.documents(), &out).unwrap();
        let under = at.parent().unwrap();
        fs::create_dir_all(at.join("store")).unwrap();
        let said = red.media();
        assert!(!at.join("files").exists(), "that one didn't ask for them");
        fs::remove_dir_all(under).unwrap();
        fs::rename(&out, under).unwrap();
        red.back = BringBack::new(&red.dir.path().join("state"));
        assert_eq!(
            red.back.still_there().map(|(files, _)| files),
            Some(1),
            "the book is on Drive, and WrOS stopped asking for it: {said:?}"
        );
    }

    #[test]
    fn a_damaged_book_is_given_up_and_a_deleted_library_wants_none() {
        let mut red = laptop(Laptop::commonplace);
        let library = red.library().path;
        fs::remove_dir_all(&library).unwrap();
        let notes = red.notes();
        red.back.settle(&notes, &library, false).unwrap();
        drop(notes);
        let coming = red.back.coming.clone();
        let sum = grimoire_copy::Mark::of_bytes(b"pages about lamps").sha256;
        fs::write(red.on_drive(&sum), "pages about lambs").unwrap();
        assert!(matches!(red.media(), Some(Ok(Got::Media { gone: 1, .. }))));
        assert!(!library.join("files").join(&sum).exists());
        assert_eq!(red.back.coming, None);
        red.back.coming = coming;
        fs::remove_dir_all(&library).unwrap();
        assert!(red.media().is_none(), "there's nothing to say");
        assert_eq!(red.back.coming, None);
        assert!(!library.exists());
    }

    #[test]
    fn r15_project_clears_interrupted_download_before_refusing_space() {
        let mut red = laptop(|red| drop(red.project()));
        let copy = red.look().found.remove(0).manifest;
        let (script, env) = red.drive();
        let shelf = DriveShelf::new(script, env, Arc::default());
        let parent = red.documents();
        let old = hidden(&parent).unwrap().keep();
        TEST_FREE.set(Some(RESERVE));
        let result = project(&shelf, &red.back.state, &copy, &parent, &Shared::default());
        TEST_FREE.set(None);
        assert!(result.unwrap_err().contains("room"));
        assert!(!old.exists());
    }

    #[test]
    fn r15_notes_clear_interrupted_download_before_refusing_space() {
        let mut red = laptop(Laptop::commonplace);
        let copy = red.look().found.remove(0).manifest;
        let (script, env) = red.drive();
        let shelf = DriveShelf::new(script, env, Arc::default());
        let old = hidden(&red.documents()).unwrap().keep();
        TEST_FREE.set(Some(RESERVE));
        let say = Shared::default();
        let result = notes(&shelf, &red.back.state, copy, &red.library(), &say);
        TEST_FREE.set(None);
        assert!(result.unwrap_err().contains("room"));
        assert!(!old.exists());
    }

    #[test]
    fn r15_media_clear_interrupted_download_before_refusing_space() {
        let (red, _) = waiting_for_lamps();
        let coming = red.back.coming.clone().unwrap();
        let (script, env) = red.drive();
        let shelf = DriveShelf::new(script, env, Arc::default());
        let old = hidden(&red.documents()).unwrap().keep();
        TEST_FREE.set(Some(RESERVE));
        let result = media(&shelf, &red.back.state, coming, &Shared::default());
        TEST_FREE.set(None);
        assert!(result.unwrap_err().contains("room"));
        assert!(!old.exists());
    }

    #[test]
    fn r15_replaced_library_leaves_the_queue_with_its_warning() {
        let (mut red, at) = waiting_for_lamps();
        assert!(!red.back.sums(&at).is_empty());
        fs::rename(&at, at.with_extension("old")).unwrap();
        fs::create_dir_all(at.join("store")).unwrap();
        let why = red.media().unwrap().unwrap_err();
        assert!(why.contains("folder for these downloads has changed"));
        assert_eq!(red.back.still_there(), None);
        assert!(red.back.sums(&at).is_empty());
    }
}
