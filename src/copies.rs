//! Complete copies of every project and of Brain, made in the background.
//!
//! One worker looks at each in turn: the open project first, then Brain, then
//! the other projects. One whose files are as they were at its last copy isn't
//! copied again. `crates/grimoire-copy` says what a copy is.

use crate::backup_service::{Job, Progress, Shared, spawn_work};
use crate::book_file::{self, Pack, Packed};
use crate::books;
use crate::drive_shelf::DriveShelf;
use chrono::{DateTime, Local, Utc};
use grimoire_book::alone::Alone;
use grimoire_book::convert::{has_moved, moved_to};
use grimoire_book::store::{had_one, is_there};
use grimoire_copy::{
    Device, Kind, Marks, Outgoing, Shelf, Source, Trouble, Waiting, brain, explain, send_recording,
    stamp_of,
};
use grimoire_core::{atomic, projects_shelf, resume};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const KEPT: &str = "copies.json";
/// What the writer calls it.
const BRAIN: &str = "Commonplace";
/// It's there once the writer has said yes.
const AGREED: &str = "copies-agreed";
/// How often it looks for something new.
const EVERY: Duration = Duration::from_secs(10 * 60);
/// After opening WrOS, or when more is waiting.
const SOON: Duration = Duration::from_secs(2 * 60);
/// When trying again soon is of no use: a full Drive, for example.
const LATER: Duration = Duration::from_secs(60 * 60);
/// Big files wait for the next turn after this long, so that others get one.
const TURN: Duration = Duration::from_secs(20 * 60);
/// How long closing waits for the last copy.
const PATIENCE: Duration = Duration::from_secs(3 * 60);
/// A file that was deleted on Drive is noticed after this long.
const LOOK_AGAIN: chrono::Duration = chrono::Duration::hours(24);
/// One that couldn't be read here, or is too big, is tried again after this long.
const TRY_AGAIN: chrono::Duration = chrono::Duration::hours(1);
/// How many files that can't be sent are named.
const NAMED: usize = 5;
/// The writer hears of a copy that has been behind for this long.
const TELL: chrono::Duration = chrono::Duration::hours(24);
/// A project that isn't here can be on a stick. After this long it's gone.
const GONE: chrono::Duration = chrono::Duration::days(30);
const AWAY: &str = "its folder isn't here, and its last changes weren't copied";

/// What is known of the copy of one project, or of Brain.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Thing {
    pub title: String,
    pub id: String,
    pub number: u64,
    reserved: u64,
    /// How its files were when it was copied.
    stamp: String,
    pub made: Option<DateTime<Utc>>,
    /// Files that weren't sent yet.
    pub waiting: usize,
    /// Files that can't be sent.
    pub left: usize,
    /// The first few of them, each with the reason.
    pub which: Vec<String>,
    /// What is on Drive isn't all there is, since then.
    pub behind: Option<DateTime<Utc>>,
    /// When WrOS first saw it in this folder.
    first: Option<DateTime<Utc>>,
    /// Everything there was then is on Drive.
    whole: Option<DateTime<Utc>>,
    /// The files that changed since then, when something has to wait. None:
    /// it isn't known.
    late: Option<Vec<Had>>,
    folder: Option<Folder>,
    pub why: Option<String>,
    /// It can't be copied before it's in the new format.
    pub old: bool,
}

impl Thing {
    fn lacks_something(&self) -> bool {
        self.behind.is_some() || self.left > 0 || self.old
    }

    /// Nobody waits for it in this folder any more. If it's ever there again,
    /// all of it is looked at.
    fn let_go(&mut self) {
        (self.behind, self.why, self.old) = (None, None, false);
        (self.waiting, self.left) = (0, 0);
        self.which.clear();
        self.stamp.clear();
        (self.whole, self.late, self.folder) = (None, None, None);
    }

    /// Did the project in this folder move to `at`? Then it's the same folder,
    /// or what waits is there. An older copy has the same ID, and can have
    /// something new in it or new dates, but not those files.
    fn moved_to(&self, at: &Path) -> bool {
        if self.folder.is_some() && self.folder == Folder::of(at) {
            return true;
        }
        let (Some(late), Ok(there)) = (&self.late, files_in(at)) else {
            return false;
        };
        if late.is_empty() {
            return false;
        }
        let own: BTreeMap<&str, DateTime<Utc>> = there
            .iter()
            .filter_map(|(now, _)| Some((now.own.as_deref()?, now.changed)))
            .collect();
        late.iter().all(|had| match &had.own {
            // WrOS can have written it again there. An older copy has an older one, or none.
            Some(path) => own
                .get(path.as_str())
                .is_some_and(|now| *now >= had.changed || same_time(*now, had.changed)),
            None => there.iter().any(|(now, _)| {
                now.own.is_none() && now.size == had.size && same_time(now.changed, had.changed)
            }),
        })
    }
}

/// Is `now` the time `had`, as another drive keeps it? A stick has steps of two
/// seconds, and others have finer ones. A time between the steps is its own.
fn same_time(now: DateTime<Utc>, had: DateTime<Utc>) -> bool {
    let nanos = |t: DateTime<Utc>| {
        i128::from(t.timestamp()) * 1_000_000_000 + i128::from(t.timestamp_subsec_nanos())
    };
    let (now, had) = (nanos(now), nanos(had));
    let steps = [
        100,
        1_000,
        1_000_000,
        10_000_000,
        1_000_000_000,
        2_000_000_000,
    ];
    now == had
        || steps
            .iter()
            .any(|step| now % step == 0 && (now - had).abs() < *step)
}

/// How a file was.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Had {
    size: u64,
    changed: DateTime<Utc>,
    /// Where it is, if WrOS writes it. It can change when the project is only opened.
    #[serde(default)]
    own: Option<String>,
}

/// A folder keeps these if it's renamed. Its disk can have another number at
/// every start, so that isn't here.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Folder {
    number: u64,
    born: Option<DateTime<Utc>>,
}

impl Folder {
    fn of(root: &Path) -> Option<Self> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt as _;
            let m = fs::metadata(root).ok()?;
            let born = m.created().ok().map(DateTime::from);
            Some(Folder {
                number: m.ino(),
                born,
            })
        }
        #[cfg(not(unix))]
        {
            let _ = root;
            None
        }
    }
}

/// A project's files, each with the last time that anything about it changed:
/// one that came from elsewhere keeps its old date. Include the hidden packs,
/// but leave out the live store and temporary files just as the packer does.
fn files_in(root: &Path) -> std::io::Result<Vec<(Had, DateTime<Utc>)>> {
    let mut found = Vec::new();
    let mut left = vec![root.to_path_buf()];
    while let Some(dir) = left.pop() {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let path = entry.path();
            let relative = path.strip_prefix(root).map_err(std::io::Error::other)?;
            let hidden = relative.starts_with(".grimoire");
            let at = relative.to_string_lossy();
            if grimoire_copy::is_passing(&at)
                || !hidden && entry.file_name().to_string_lossy().starts_with('.')
            {
                continue;
            }
            let own = hidden
                || ["typst", "exports"]
                    .iter()
                    .any(|own| relative.starts_with(own));
            let own = own.then(|| at.into_owned());
            let m = path.symlink_metadata()?;
            if m.is_dir() {
                left.push(path);
            } else {
                let changed = DateTime::<Utc>::from(m.modified()?);
                let size = m.len();
                let had = Had { size, changed, own };
                let any = touched(&m).map_or(changed, |at| at.max(changed));
                found.push((had, any));
            }
        }
    }
    Ok(found)
}

#[cfg(unix)]
fn touched(m: &fs::Metadata) -> Option<DateTime<Utc>> {
    use std::os::unix::fs::MetadataExt as _;
    DateTime::from_timestamp(m.ctime(), u32::try_from(m.ctime_nsec()).ok()?)
}

#[cfg(not(unix))]
fn touched(_: &fs::Metadata) -> Option<DateTime<Utc>> {
    None
}

/// The files that changed after that, or all of them. None if that can't be
/// read, like when its stick was just taken out.
fn changed_since(root: &Path, whole: Option<DateTime<Utc>>) -> Option<Vec<Had>> {
    // A disk's clock can be a tick behind.
    let whole = whole.map(|at| at - chrono::Duration::milliseconds(20));
    let all = files_in(root).ok()?.into_iter();
    let all = all.filter(|(_, at)| whole.is_none_or(|whole| *at >= whole));
    Some(all.map(|(had, _)| had).collect())
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Kept {
    /// By folder.
    pub things: BTreeMap<PathBuf, Thing>,
    /// Drive has the note that says what this is.
    explained: bool,
    /// Copies placed by this device before the map was lost can still be on Drive.
    rebuilt: bool,
}

/// The open project and Brain, for one run.
pub(crate) enum Ask {
    /// The thread that has its book file gets it ready.
    Open(PathBuf, Receiver<Pack>),
    /// There is no book worker, so use the same packing path as closed projects.
    OnDisk(PathBuf),
    Brain(PathBuf, Vec<(&'static str, PathBuf)>),
}

/// Where the other projects are.
#[derive(Clone, Default)]
pub(crate) struct Others {
    pub documents: PathBuf,
    pub known: Vec<PathBuf>,
}

/// How a run ended.
#[derive(Debug, PartialEq)]
pub(crate) enum Ended {
    Skipped,
    Done,
    /// There's more to send.
    More,
    /// Nothing can go to Drive for now.
    Down(Trouble),
}

#[derive(Default)]
pub(crate) struct Copier {
    state: PathBuf,
    failure: Option<String>,
    start_error: Option<String>,
    pub kept: Kept,
    job: Option<Job<Ended>>,
    /// Ends what is under way.
    stop: Arc<AtomicBool>,
    marks: Arc<Mutex<HashMap<PathBuf, Marks>>>,
    next: Option<Instant>,
    /// The writer asked for a copy: what couldn't go is tried again too.
    asked: bool,
    leaving: Leaving,
    told: bool,
    /// How much there would be to send, for the writer to know before a yes.
    room: Option<Room>,
    measuring: Option<Job<Room>>,
    /// Projects that were deleted here in WrOS: nobody waits for their words.
    deleted: Vec<PathBuf>,
}

/// The last copy before WrOS closes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Leaving {
    #[default]
    No,
    /// The run before it is being stopped.
    Asked,
    Copying(Instant),
    Done,
}

impl Drop for Copier {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn read(state: &Path) -> Kept {
    let bytes = fs::read(state.join(KEPT)).unwrap_or_default();
    // Without it everything is looked at again, and what's there isn't sent.
    serde_json::from_slice(&bytes).unwrap_or_default()
}

/// Serialize with the entire run, including its last manifest and local map.
/// Only the recorded destination belongs to this folder. A duplicate project
/// can have the same internal ID and a different destination.
pub(crate) fn forget_before(
    state: &Path,
    root: &Path,
    number: u64,
    shelf: &dyn Shelf,
) -> anyhow::Result<()> {
    if state.as_os_str().is_empty() || !state.try_exists()? {
        return Ok(());
    }
    let _alone = Alone::new(File::create(state.join("copies.lock"))?)?;
    let kept = match fs::read(state.join(KEPT)) {
        Ok(bytes) => serde_json::from_slice(&bytes)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Kept {
            rebuilt: Device::recorded(state)?,
            ..Kept::default()
        },
        Err(e) => return Err(e.into()),
    };
    let canonical = fs::canonicalize(root)?;
    let root = canonical.as_path();
    if kept.rebuilt {
        let device = Device::existing(state)?;
        let project = grimoire_book::store::project_of(root)
            .ok_or_else(|| anyhow::anyhow!("missing project"))?;
        let entries = shelf.list("projects")?;
        let unlinked = entries.iter().any(|entry| {
            let Some((folder, at)) = entry.name.split_once('/') else {
                return false;
            };
            let same_project = folder == project
                || folder
                    .strip_prefix(&project)
                    .and_then(|suffix| suffix.strip_prefix('-'))
                    .is_some_and(|suffix| suffix.parse::<u64>().is_ok());
            same_project
                && at.split_once('/').is_some_and(|(of, _)| of == device.id)
                && !kept.things.values().any(|known| known.id == folder)
        });
        anyhow::ensure!(
            !unlinked,
            "Some complete copies can't be matched to this folder"
        );
    }
    let Some(thing) = kept.things.get(root).filter(|t| !t.id.is_empty()) else {
        return Ok(());
    };
    let project =
        grimoire_book::store::project_of(root).ok_or_else(|| anyhow::anyhow!("missing project"))?;
    if own_id(&kept, root, &project, &[]) != thing.id
        || grimoire_book::forget::count(root) != number
    {
        anyhow::bail!("the project changed");
    }
    let device = Device::existing(state)?;
    grimoire_copy::forget_before(shelf, &thing.id, &device.id, number)?;
    Ok(())
}

impl Copier {
    pub(crate) fn new(state: &Path) -> Self {
        let mut new = Self::default();
        new.state = state.to_path_buf();
        new.kept = read(state);
        new
    }

    pub(crate) fn state(&self) -> PathBuf {
        self.state.clone()
    }

    pub(crate) fn agreed(&self) -> bool {
        !self.state.as_os_str().is_empty() && self.state.join(AGREED).is_file()
    }

    /// The writer has read what goes to Drive, and said yes or no.
    pub(crate) fn agree(&mut self, yes: bool) -> Result<(), String> {
        let path = self.state.join(AGREED);
        let done = if yes {
            fs::create_dir_all(&self.state)
                .map_err(anyhow::Error::from)
                .and_then(|()| atomic::write(&path, b""))
        } else {
            self.stop.store(true, Ordering::Relaxed);
            match fs::remove_file(&path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
                _ => Ok(()),
            }
        };
        done.map_err(|e| format!("That can't be saved: {e:#}"))?;
        self.next = yes.then(Instant::now);
        Ok(())
    }

    /// Add up what a complete copy would take. It's done once.
    pub(crate) fn measure(&mut self, others: Others, library: PathBuf) {
        if let Some(Ok(room)) = self
            .measuring
            .as_ref()
            .and_then(|j| j.result.try_recv().ok())
        {
            self.room = Some(room);
        }
        if self.measuring.is_none() {
            let work = move |stop: &AtomicBool, _: Shared| {
                let found = projects_shelf::find_books(&others.documents, 3, 500);
                let all = found.into_iter().map(|b| b.root).chain(others.known);
                let here = |root: PathBuf| fs::canonicalize(&root).unwrap_or(root);
                let mut all: Vec<PathBuf> = all.chain([library]).map(here).collect();
                all.retain(|root| !has_moved(root));
                all.sort();
                all.dedup();
                let mut room = Room::default();
                for root in &all {
                    size_of(root, stop, &mut room);
                }
                Ok(room)
            };
            self.measuring = spawn_work("wros-measure", work).ok();
        }
    }

    pub(crate) fn room(&self) -> Option<Room> {
        self.room
    }

    pub(crate) fn is_running(&self) -> bool {
        self.job.is_some()
    }

    /// The writer deleted this project.
    pub(crate) fn deleted(&mut self, root: &Path) {
        self.deleted.push(root.to_path_buf());
    }

    /// Look for something new right away.
    pub(crate) fn now(&mut self) {
        self.next = Some(Instant::now());
        self.asked = true;
    }

    /// Is it time for a run?
    pub(crate) fn is_due(&mut self, now: Instant) -> bool {
        let next = *self.next.get_or_insert(now + SOON);
        self.job.is_none() && now >= next && self.agreed()
    }

    /// What the open project's thread needs to know whether there is something
    /// new.
    pub(crate) fn stamp(&self, root: &Path) -> String {
        self.kept.stamp(root, self.asked)
    }

    pub(crate) fn start(
        &mut self,
        script: PathBuf,
        env: Vec<(&'static str, PathBuf)>,
        asks: Vec<Ask>,
        others: Option<Others>,
    ) {
        if self.job.is_some() || !self.agreed() {
            return;
        }
        self.next = Some(Instant::now() + EVERY);
        self.stop = Arc::default();
        // A new project can have the place of one that was deleted.
        self.deleted.retain(|root| !root.exists());
        let run = Run {
            shelf: DriveShelf::new(script, env, self.stop.clone())
                .with_consent(self.state.join(AGREED)),
            state: self.state.clone(),
            marks: self.marks.clone(),
            deleted: self.deleted.clone(),
            asked: std::mem::take(&mut self.asked),
            // Before WrOS closes only the words go, and the rest at the next start.
            until: Instant::now() + others.as_ref().map_or(Duration::ZERO, |_| TURN),
        };
        let work = move |_: &AtomicBool, say: Shared| run.all(asks, others, &say);
        // Without a thread it's tried again at the next turn.
        match spawn_work("wros-copy", work) {
            Ok(job) => self.job = Some(job),
            Err(why) => self.start_error = Some(why),
        }
    }

    /// Take in a run that has ended. Something to tell the writer, if there is.
    pub(crate) fn tick(&mut self) -> Option<String> {
        use std::sync::mpsc::TryRecvError;
        let ended = if let Some(why) = self.start_error.take() {
            Err(why)
        } else {
            match self.job.as_ref()?.result.try_recv() {
                Err(TryRecvError::Empty) => return None,
                Ok(ended) => ended,
                Err(TryRecvError::Disconnected) => Err("the copy's thread ended".into()),
            }
        };
        self.job = None;
        self.kept = read(&self.state);
        let wait = match &ended {
            Ok(Ended::More) => SOON,
            Ok(Ended::Down(Trouble::Full | Trouble::SignedOut | Trouble::Limited)) => LATER,
            _ => EVERY,
        };
        self.next = Some(Instant::now() + wait);
        if let Err(why) = ended {
            let message = format!("Could not check the copy on Google Drive. {why}");
            self.failure = Some(message.clone());
            return Some(message);
        }
        if !self.stop.load(Ordering::Relaxed) && ended != Ok(Ended::Skipped) {
            self.failure = None;
        }
        let late = |t: &&Thing| {
            t.why.as_deref() != Some(AWAY)
                && t.behind.is_some_and(|since| Utc::now() - since >= TELL)
        };
        let Some(late) = self.kept.things.values().find(late) else {
            self.told = false;
            return None;
        };
        if std::mem::replace(&mut self.told, true) {
            return None;
        }
        Some(format!(
            "The copy of {} on Google Drive has been behind for a day · see Settings › Backups",
            late.title
        ))
    }

    /// Is it time for the last copy before WrOS closes? It's asked for once.
    /// A run that is under way is stopped first: it may take long.
    pub(crate) fn last_one_is_due(&mut self) -> bool {
        if !self.agreed() || !matches!(self.leaving, Leaving::No | Leaving::Asked) {
            return false;
        }
        self.leaving = Leaving::Asked;
        if self.job.is_some() {
            self.stop.store(true, Ordering::Relaxed);
            return false;
        }
        self.leaving = Leaving::Copying(Instant::now());
        true
    }

    /// Has it ended, however it went? Nobody waits long for it.
    pub(crate) fn last_one_done(&mut self) -> bool {
        if let Leaving::Copying(since) = self.leaving {
            if since.elapsed() >= PATIENCE {
                self.stop.store(true, Ordering::Relaxed);
            }
            if self.job.is_none() {
                self.leaving = Leaving::Done;
            }
        }
        !self.agreed() || self.leaving == Leaving::Done
    }

    /// The writer stays, or wrote something: there will be another last copy.
    pub(crate) fn stay(&mut self) {
        self.leaving = Leaving::No;
    }

    /// The files that can't be copied, or some of them.
    pub(crate) fn left(&self) -> Vec<String> {
        let all = self.kept.things.values().flat_map(|t| t.which.clone());
        all.take(NAMED).collect()
    }

    /// One line on where the copies stand, for the Backups page.
    pub(crate) fn line(&self) -> String {
        if let Some(job) = &self.job {
            return job.status_line().replacen("Working:", "Copying:", 1);
        }
        self.failure.clone().unwrap_or_else(|| self.kept.line())
    }
}

/// What a complete copy takes.
#[derive(Clone, Copy, Default)]
pub(crate) struct Room {
    pub(crate) bytes: u64,
    /// Something couldn't be read, so it's more.
    pub(crate) more: bool,
}

/// Add what the files in a folder take, without following links.
fn size_of(root: &Path, stop: &AtomicBool, room: &mut Room) {
    let mut dirs = vec![root.to_path_buf()];
    // What's gone by now takes nothing.
    let unread = |e: std::io::Error| e.kind() != std::io::ErrorKind::NotFound;
    while let Some(dir) = dirs.pop() {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let entries = match fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(e) => {
                room.more |= unread(e);
                continue;
            }
        };
        for entry in entries {
            match entry.and_then(|e| Ok((e.metadata()?, e.path()))) {
                Ok((meta, path)) if meta.is_dir() => dirs.push(path),
                Ok((meta, _)) if meta.is_file() => room.bytes += meta.len(),
                Ok(_) => {}
                Err(e) => room.more |= unread(e),
            }
        }
    }
}

/// "The Lamp", "The Lamp and 2 more".
fn names(all: &[&Thing]) -> String {
    match all {
        [] => String::new(),
        [one] => one.title.clone(),
        [one, rest @ ..] => format!("{} and {} more", one.title, rest.len()),
    }
}

fn files(n: usize) -> String {
    format!("{n} file{}", if n == 1 { "" } else { "s" })
}

impl Kept {
    /// Empty when it's time to look at everything again.
    fn stamp(&self, root: &Path, asked: bool) -> String {
        let thing = self.things.get(root).filter(|t| {
            let wait = match t.left {
                0 => LOOK_AGAIN,
                _ if asked => return false,
                _ => TRY_AGAIN,
            };
            (t.made).is_some_and(|made| (Utc::now() - made).abs() < wait)
        });
        thing.map(|t| t.stamp.clone()).unwrap_or_default()
    }

    fn line(&self) -> String {
        let all = || self.things.values();
        let behind: Vec<&Thing> = all().filter(|t| t.behind.is_some()).collect();
        let left: usize = all().map(|t| t.left).sum();
        let mut line = if let Some(first) = behind.iter().find(|t| t.why.is_some()) {
            let why = first.why.as_deref().unwrap_or_default();
            format!("Not complete: {}: {why}", names(&behind))
        } else if !behind.is_empty() {
            let n = behind.iter().map(|t| t.waiting).sum();
            format!("Still to send: {} of {}", files(n), names(&behind))
        } else if let Some(made) = all().filter_map(|t| t.made).max() {
            let made = made.with_timezone(&Local);
            let today = made.date_naive() == Local::now().date_naive();
            let made = made.format(if today { "%H:%M" } else { "%-d %B, %H:%M" });
            let status = if left == 0 {
                "Complete"
            } else {
                "Not complete"
            };
            format!("{status} · last copy {made}")
        } else {
            "No complete copy yet".into()
        };
        if left > 0 {
            line.push_str(&format!(" · {} can't be copied", files(left)));
        }
        let old: Vec<&Thing> = all().filter(|t| t.old).collect();
        if !old.is_empty() {
            line.push_str(&format!(
                " · in the old format, so not copied: {}",
                names(&old)
            ));
        }
        line
    }
}

struct Run {
    shelf: DriveShelf,
    state: PathBuf,
    marks: Arc<Mutex<HashMap<PathBuf, Marks>>>,
    deleted: Vec<PathBuf>,
    asked: bool,
    until: Instant,
}

/// Something that is ready to go.
struct Ready {
    kind: Kind,
    id: String,
    title: String,
    book: u64,
    stamp: String,
    files: Vec<Source>,
    left: Vec<Waiting>,
    /// Some of a project's files are made for the copy, and are in here.
    _made: Option<tempfile::TempDir>,
}

impl Run {
    fn all(self, asks: Vec<Ask>, others: Option<Others>, say: &Shared) -> Result<Ended, String> {
        fs::create_dir_all(&self.state).map_err(|e| e.to_string())?;
        let lock = File::create(self.state.join("copies.lock")).map_err(|e| e.to_string())?;
        let _alone = match Alone::new(lock) {
            // Another window does it.
            Err(TryLockError::WouldBlock) => return Ok(Ended::Skipped),
            other => other.map_err(|e| e.to_string())?,
        };
        let bytes = match fs::read(self.state.join(KEPT)) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(e.to_string()),
        };
        let mut kept = match serde_json::from_slice(&bytes) {
            Ok(kept) => kept,
            Err(_) => Kept {
                rebuilt: Device::recorded(&self.state).map_err(|e| e.to_string())?,
                ..Kept::default()
            },
        };
        let mut down = None;
        let open: Vec<PathBuf> = asks
            .iter()
            .filter_map(|ask| match ask {
                Ask::Open(root, _) | Ask::OnDisk(root) => Some(root.clone()),
                Ask::Brain(..) => None,
            })
            .collect();
        for ask in asks {
            let root = match &ask {
                Ask::Open(root, _) | Ask::OnDisk(root) | Ask::Brain(root, _) => root.clone(),
            };
            self.one(&root, Some(ask), &mut kept, &mut down, say)?;
        }
        for root in self.deleted.iter().filter(|root| !root.exists()) {
            if let Some(thing) = kept.things.get_mut(root)
                && thing.lacks_something()
            {
                thing.let_go();
                self.keep(&kept)?;
            }
        }
        if let Some(others) = others {
            let found = projects_shelf::find_books(&others.documents, 3, 500);
            // One that was copied before can be anywhere, and not opened lately.
            let before: Vec<PathBuf> = kept.things.keys().cloned().collect();
            let all = found.into_iter().map(|b| b.root);
            let all = all.chain(others.known).chain(before);
            let mut seen = open;
            for root in all {
                let root = fs::canonicalize(&root).unwrap_or(root);
                if seen.contains(&root) || !books::is_book(&root) || has_moved(&root) {
                    continue;
                }
                self.one(&root, None, &mut kept, &mut down, say)?;
                seen.push(root);
            }
            // One that isn't here can be on a stick, with words that didn't go
            // yet. One that was deleted or has moved isn't behind.
            let all: Vec<(PathBuf, Thing)> = kept.things.clone().into_iter().collect();
            for (root, thing) in &mut kept.things {
                // The old folder stays when its project is in the new format.
                if thing.old && has_moved(root) && moved_to(root).is_some() {
                    thing.let_go();
                }
                if root.exists() || !thing.lacks_something() {
                    continue;
                }
                let Some(since) = thing.behind.or(thing.made).or(thing.first) else {
                    continue;
                };
                // A project that moved is copied from the place it has now.
                let has_moved = !thing.id.is_empty()
                    && all.iter().any(|(at, t)| {
                        t.behind.is_none()
                            && t.first.is_some_and(|first| first >= since)
                            && project_id(&t.id) == project_id(&thing.id)
                            && at.exists()
                            && thing.moved_to(at)
                    });
                if thing.behind.is_some() {
                    thing.waiting = 0;
                    thing.why = Some(AWAY.into());
                }
                if has_moved || Utc::now() - since >= GONE {
                    thing.let_go();
                }
            }
            self.keep(&kept)?;
        }
        Ok(match down {
            Some(trouble) => Ended::Down(trouble),
            None if kept.things.values().any(|t| t.waiting > 0) => Ended::More,
            None => Ended::Done,
        })
    }

    fn keep(&self, kept: &Kept) -> Result<(), String> {
        let text = serde_json::to_vec_pretty(kept).map_err(|e| e.to_string())?;
        atomic::write(&self.state.join(KEPT), &text).map_err(|e| format!("{e:#}"))
    }

    fn one(
        &self,
        root: &Path,
        ask: Option<Ask>,
        kept: &mut Kept,
        down: &mut Option<Trouble>,
        say: &Shared,
    ) -> Result<(), String> {
        if self.shelf.stopped() {
            return Ok(());
        }
        let before = kept.things.get(root).cloned();
        let mut thing = before.clone().unwrap_or_else(|| Thing {
            first: Some(Utc::now()),
            ..Thing::default()
        });
        thing.title = match &ask {
            Some(Ask::Brain(..)) => BRAIN.into(),
            _ => books::title(root),
        };
        thing.old = false;
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let last = kept.stamp(root, self.asked);
        let is_project = !matches!(ask, Some(Ask::Brain(..)));
        let began = Utc::now();
        let done = self.ready(root, ask, &last, dir.path());
        let done = match done {
            Ok(None) if !last.is_empty() && thing.behind.is_some() => {
                (thing.behind, thing.why) = (None, None);
                Ok(())
            }
            Ok(None) => return Ok(()),
            // Nothing can go now. It's only noted that there's something new.
            Ok(Some(_)) if down.is_some() => Err(down.clone().unwrap_or(Trouble::Offline)),
            Ok(Some(ready)) => self.send(root, ready, kept, &mut thing, say),
            Err(Refused::Trouble(trouble)) => Err(trouble),
            Err(Refused::Busy) => return Ok(()),
            Err(Refused::Old) => {
                thing.old = true;
                (thing.behind, thing.why) = (None, None);
                Ok(())
            }
        };
        match done {
            Ok(()) => {}
            Err(Trouble::Stopped) => return Ok(()),
            Err(trouble) => {
                thing.behind.get_or_insert_with(Utc::now);
                thing.why = Some(trouble.to_string());
                use Trouble::{Full, Limited, Offline, SignedOut};
                if let Offline | Full | SignedOut | Limited = trouble {
                    down.get_or_insert(trouble);
                }
            }
        }
        if is_project {
            thing.folder = Folder::of(root).or(thing.folder);
            if thing.lacks_something() {
                // What waited before its stick went still waits.
                thing.late = changed_since(root, thing.whole).or(thing.late);
            } else {
                (thing.whole, thing.late) = (Some(began), None);
            }
        }
        if before.as_ref() != Some(&thing) {
            kept.things.insert(root.to_path_buf(), thing);
            self.keep(kept)?;
        }
        Ok(())
    }

    /// What there is to send, or `None` if that's what Drive has.
    fn ready(
        &self,
        root: &Path,
        ask: Option<Ask>,
        last: &str,
        dir: &Path,
    ) -> Result<Option<Ready>, Refused> {
        let packed = match ask {
            Some(Ask::Brain(library, places)) => {
                let mut folders = vec![library.join("store")];
                folders.extend(places.iter().map(|(_, folder)| folder.clone()));
                let stamp = stamp_of(&folders);
                if stamp == last {
                    return Ok(None);
                }
                let made = brain(&library, &places, dir)?;
                return Ok(made.map(|made| Ready {
                    kind: Kind::Brain,
                    id: made.id,
                    title: BRAIN.into(),
                    book: 0,
                    stamp,
                    files: made.files,
                    left: made.left,
                    _made: None,
                }));
            }
            // The thread drops its end if it can't: its own message says why.
            Some(Ask::Open(_, packed)) => loop {
                if self.shelf.stopped() {
                    return Err(Trouble::Stopped.into());
                }
                let reply = packed.recv_timeout(Duration::from_millis(50));
                if self.shelf.stopped() {
                    return Err(Trouble::Stopped.into());
                }
                match reply {
                    Ok(result) => break result?,
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(_) => return Err(Trouble::Here("its book file is behind".into()).into()),
                }
            },
            Some(Ask::OnDisk(_)) | None => {
                if !is_there(root) && !had_one(root) {
                    return Err(Refused::Old);
                }
                match book_file::pack_closed(root, last) {
                    None => return Err(Refused::Busy),
                    Some(packed) => packed?,
                }
            }
        };
        Ok(packed.map(|packed: Packed| Ready {
            kind: Kind::Project,
            id: packed.id,
            title: books::title(root),
            book: packed.number,
            stamp: packed.stamp,
            files: packed.what.files,
            left: packed.what.left,
            _made: Some(packed.made),
        }))
    }

    fn send(
        &self,
        root: &Path,
        ready: Ready,
        kept: &mut Kept,
        thing: &mut Thing,
        say: &Shared,
    ) -> Result<(), Trouble> {
        if let Ok(mut say) = say.lock() {
            *say = Some(Progress {
                phase: format!("copying {} to Google Drive", ready.title),
                percent: None,
                offer: None,
            });
        }
        // An open project can prepare a pack before this run takes copies.lock.
        if ready.kind == Kind::Project
            && (grimoire_book::forget::is_under_way(root)
                || grimoire_book::forget::count(root) > ready.book)
        {
            return Err(Trouble::Stopped);
        }
        if !kept.explained {
            explain(&self.shelf)?;
            kept.explained = true;
        }
        let device = Device::here(&self.state, &resume::machine_name())?;
        let mut id = own_id(kept, root, &ready.id, &[]);
        if thing.id != id {
            // After losing the local map even a matching device and project
            // ID cannot distinguish two folders copied by hand.
            if ready.kind == Kind::Project {
                let remote = self.shelf.list("projects")?;
                let here: Vec<_> = remote
                    .into_iter()
                    .filter(|entry| {
                        entry
                            .name
                            .split_once('/')
                            .and_then(|(_, path)| path.split_once('/'))
                            .is_some_and(|(of, _)| of == device.id)
                    })
                    .collect();
                id = own_id(kept, root, &ready.id, &here);
            }
            (thing.id, thing.number, thing.reserved) = (id, 0, 0);
            // A stopped first upload can already have put history on Drive.
            if ready.kind == Kind::Project {
                kept.things.insert(root.to_path_buf(), thing.clone());
                self.keep(kept).map_err(Trouble::Here)?;
            }
        }
        let out = Outgoing {
            kind: ready.kind,
            id: thing.id.clone(),
            title: ready.title,
            device,
            book: ready.book,
            time: Utc::now().to_rfc3339(),
            wros: env!("CARGO_PKG_VERSION").into(),
            last: thing.number.max(thing.reserved),
            files: ready.files,
            left: ready.left,
        };
        let mut all = self.marks.lock().unwrap_or_else(|e| e.into_inner());
        let marks = all.entry(root.to_path_buf()).or_default();
        let sent = send_recording(
            &self.shelf,
            &out,
            marks,
            &mut || Instant::now() < self.until,
            &mut |number| {
                thing.reserved = number;
                kept.things.insert(root.to_path_buf(), thing.clone());
                self.keep(kept).map_err(Trouble::Here)
            },
        )?;
        thing.number = sent.number;
        thing.waiting = sent.waiting.iter().filter(|w| w.why.is_none()).count();
        thing.left = sent.waiting.len() - thing.waiting;
        let left = sent
            .waiting
            .iter()
            .filter_map(|w| Some((w, w.why.as_ref()?)));
        thing.which = left
            .take(NAMED)
            .map(|(w, why)| format!("{}: {}: {why}", thing.title, w.name))
            .collect();
        thing.made = Some(Utc::now());
        thing.why = None;
        if thing.waiting > 0 {
            thing.behind.get_or_insert_with(Utc::now);
        } else {
            thing.behind = None;
        }
        // It's looked at again next time if something is left to do.
        let whole = thing.waiting == 0 && sent.untidy.is_none();
        thing.stamp = if whole { ready.stamp } else { String::new() };
        Ok(())
    }
}

enum Refused {
    /// Another window has it, and copies it.
    Busy,
    Old,
    Trouble(Trouble),
}

impl From<Trouble> for Refused {
    fn from(trouble: Trouble) -> Self {
        Refused::Trouble(trouble)
    }
}

/// The ID without the number that [`own_id`] gives.
fn project_id(id: &str) -> &str {
    match id.rsplit_once('-') {
        Some((id, n)) if n.bytes().all(|b| b.is_ascii_digit()) => id,
        _ => id,
    }
}

/// A project's folder that was copied by hand has the same ID as the one it
/// came from. Each of the two would delete the other's copies on Drive, so the
/// one that came later gets an ID of its own there.
fn own_id(kept: &Kept, root: &Path, id: &str, remote: &[grimoire_copy::Entry]) -> String {
    let taken = |id: &str| {
        let mut others = kept.things.iter().filter(|(at, _)| *at != root);
        // A missing folder may only be on a drive that is unplugged.
        others.any(|(_, t)| t.id == id)
            || remote.iter().any(|e| {
                e.name
                    .split_once('/')
                    .is_some_and(|(folder, _)| folder == id)
            })
    };
    let known = kept.things.get(root).map(|t| t.id.as_str());
    let known = known.filter(|k| k.strip_prefix(id).is_some_and(|n| n.starts_with('-')));
    let mut first = known.into_iter().chain([id]);
    if let Some(free) = first.find(|id| !taken(id)) {
        return free.to_string();
    }
    (2..)
        .map(|n| format!("{id}-{n}"))
        .find(|id| !taken(id))
        .unwrap_or_default()
}

#[cfg(test)]
#[cfg(target_os = "linux")]
mod tests {
    use super::*;
    use crate::book_file::BookFile;
    use crate::drive_shelf::tests::drive;
    use grimoire_copy::look;
    use std::os::unix::fs::PermissionsExt as _;

    struct Laptop {
        dir: tempfile::TempDir,
        copier: Copier,
    }

    impl Laptop {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let mut copier = Copier::new(&dir.path().join("state"));
            copier.agree(true).unwrap();
            drive(&dir.path().join("drive"));
            Laptop { dir, copier }
        }

        fn documents(&self) -> PathBuf {
            self.dir.path().canonicalize().unwrap().join("Documents")
        }

        /// A project with one scene.
        fn project(&self, name: &str) -> PathBuf {
            let root = self.documents().join(name);
            let chapter = root.join("manuscript/01-The-Harbour");
            fs::create_dir_all(&chapter).unwrap();
            fs::write(root.join("novel.toml"), format!("title = \"{name}\"\n")).unwrap();
            fs::write(chapter.join("01-Lamp.md"), "Wren lit the lamp.\n").unwrap();
            fs::create_dir_all(root.join("images")).unwrap();
            fs::write(root.join("images/lamp.png"), name).unwrap();
            book_file::give(&root).unwrap();
            root
        }

        fn others(&self) -> Others {
            Others {
                documents: self.documents(),
                known: Vec::new(),
            }
        }

        fn begin(&mut self, asks: Vec<Ask>, others: Option<Others>) {
            let (script, env) = drive(&self.dir.path().join("drive"));
            self.copier.start(script, env, asks, others);
        }

        fn wait(&mut self) -> Option<String> {
            let from = Instant::now();
            loop {
                let said = self.copier.tick();
                if !self.copier.is_running() {
                    return said;
                }
                assert!(from.elapsed() < Duration::from_secs(60));
                std::thread::sleep(Duration::from_millis(5));
            }
        }

        fn run(&mut self) -> Option<String> {
            self.begin(Vec::new(), Some(self.others()));
            self.wait()
        }

        fn thing(&self, root: &Path) -> &Thing {
            &self.copier.kept.things[root]
        }

        /// What Drive was asked for since the last time.
        fn asked(&self) -> Vec<String> {
            let log = self.dir.path().join("drive/asked");
            let asked = fs::read_to_string(&log).unwrap_or_default();
            let _ = fs::remove_file(log);
            let op = |line: &str| {
                let one: serde_json::Value = serde_json::from_str(line).unwrap();
                format!(
                    "{} {}",
                    one["op"].as_str().unwrap(),
                    one["name"].as_str().unwrap()
                )
            };
            asked.lines().map(op).collect()
        }

        fn says(&self, trouble: &str) {
            let said = format!(r#"{{"ok":true,"data":{{"trouble":"{trouble}","why":"Why."}}}}"#);
            fs::write(self.dir.path().join("drive/says"), said).unwrap();
        }

        /// The titles of the projects on Drive, each by its newest copy.
        fn titles(&self) -> Vec<String> {
            let (script, env) = drive(&self.dir.path().join("drive"));
            let shelf = DriveShelf::new(script, env, Arc::default());
            let mut newest = BTreeMap::new();
            for found in look(&shelf).unwrap().found {
                let copy = found.manifest;
                let known = newest.entry(copy.id).or_insert((0, String::new()));
                *known = known.clone().max((copy.number, copy.title));
            }
            let mut all: Vec<String> = newest.into_values().map(|(_, title)| title).collect();
            all.sort();
            all
        }
    }

    #[test]
    fn every_project_is_copied_once_and_again_when_it_changes() {
        let mut red = Laptop::new();
        let (lamp, tide) = (red.project("The Lamp"), red.project("The Tide"));
        assert_eq!(red.run(), None);
        assert_eq!(red.titles(), ["The Lamp", "The Tide"]);
        assert!(red.copier.line().starts_with("Complete · last copy "));
        red.asked();
        red.run();
        assert_eq!(red.asked(), Vec::<String>::new(), "nothing is new");
        fs::write(
            lamp.join("manuscript/01-The-Harbour/01-Lamp.md"),
            "It went out.\n",
        )
        .unwrap();
        red.run();
        assert_eq!((red.thing(&lamp).number, red.thing(&tide).number), (2, 1));
        assert!(!red.asked().iter().any(|a| a.contains(&red.thing(&tide).id)));
        // What is known is still known after a restart.
        let kept = red.copier.kept.clone();
        red.copier = Copier::new(&red.dir.path().join("state"));
        assert!(red.copier.agreed());
        assert_eq!(red.copier.kept, kept);
    }

    #[test]
    fn r7_a_lost_reply_does_not_reuse_a_hidden_copy_number_after_restart() {
        let mut laptop = Laptop::new();
        let root = laptop.project("The Lamp");
        laptop.run();
        let scene = root.join("manuscript/01-The-Harbour/01-Lamp.md");
        let drive_dir = laptop.dir.path().join("drive");
        fs::write(&scene, "The lamp flickered.").unwrap();
        fs::write(drive_dir.join("lose-manifest-reply"), "").unwrap();
        laptop.run();
        assert!(drive_dir.join("hidden").is_file());
        assert_eq!(laptop.thing(&root).number, 1);

        laptop.copier = Copier::new(&laptop.dir.path().join("state"));
        fs::write(&scene, "The lamp went out.").unwrap();
        laptop.run();
        fs::remove_file(drive_dir.join("hidden")).unwrap();
        let (script, env) = drive(&drive_dir);
        let shelf = DriveShelf::new(script, env, Arc::default());
        let found = look(&shelf).unwrap().found;
        assert_eq!(found[0].manifest.number, 3);
        assert_eq!(found[1].manifest.number, 2);
        assert_eq!(laptop.thing(&root).number, 3);
    }

    #[test]
    fn forget_waits_for_copies_it_cannot_match_after_the_map_is_lost() {
        let mut laptop = Laptop::new();
        let root = laptop.project("The Lamp");
        assert_eq!(laptop.run(), None);
        let state = laptop.copier.state();
        assert_eq!(laptop.titles(), ["The Lamp"]);
        let map = state.join(KEPT);
        let original = fs::read(&map).unwrap();
        fs::remove_file(&map).unwrap();
        let (script, env) = drive(&laptop.dir.path().join("drive"));
        let shelf = DriveShelf::new(script, env, Arc::default());
        assert!(forget_before(&state, &root, 0, &shelf).is_err());
        assert_eq!(laptop.titles(), ["The Lamp"]);

        // A later copy cannot silently turn the abandoned destination into
        // somebody else's words, or into proof that all old copies are gone.
        assert_eq!(laptop.run(), None);
        assert!(forget_before(&state, &root, 0, &shelf).is_err());

        fs::write(&map, original).unwrap();
        forget_before(&state, &root, 0, &shelf).unwrap();
    }

    #[test]
    fn the_open_project_comes_from_the_thread_that_has_its_book_file() {
        let mut red = Laptop::new();
        let lamp = red.project("The Lamp");
        let book = BookFile::start(&lamp).unwrap();
        // Once the thread has the file, a run without its help leaves it alone.
        let _ = book.pack(String::new()).recv().unwrap();
        red.run();
        assert_eq!(red.copier.kept.things.get(&lamp), None);
        let packed = book.pack(red.copier.stamp(&lamp));
        red.begin(vec![Ask::Open(lamp.clone(), packed)], Some(red.others()));
        red.wait();
        assert_eq!(red.titles(), ["The Lamp"]);
        red.asked();
        let packed = book.pack(red.copier.stamp(&lamp));
        red.begin(vec![Ask::Open(lamp.clone(), packed)], Some(red.others()));
        red.wait();
        assert_eq!(red.asked(), Vec::<String>::new());
        // A thread that couldn't do it says so by letting go.
        let (gone, packed) = std::sync::mpsc::channel();
        drop(gone);
        red.begin(vec![Ask::Open(lamp.clone(), packed)], Some(red.others()));
        red.wait();
        assert_eq!(
            red.copier.line(),
            "Not complete: The Lamp: its book file is behind"
        );
        assert!(book.finish(Duration::from_secs(30)));
    }

    #[test]
    fn a_twin_cannot_take_the_drive_history_of_an_unplugged_project() {
        let mut red = Laptop::new();
        let lamp = red.project("The Lamp");
        red.run();
        let id = red.thing(&lamp).id.clone();
        let twin = red.documents().join("Twin");
        fs::rename(&lamp, &twin).unwrap();
        fs::write(twin.join("novel.toml"), "title = \"Twin\"\n").unwrap();
        red.run();
        assert_ne!(red.thing(&twin).id, id);
        assert_eq!(red.titles(), ["The Lamp", "Twin"]);
    }

    /// It's on a stick that was pulled out, and Drive has only its older words.
    #[test]
    fn a_project_with_words_to_send_doesnt_become_complete_when_its_stick_goes() {
        let mut red = Laptop::new();
        let lamp = red.project("The Lamp");
        red.run();
        fs::write(
            lamp.join("manuscript/01-The-Harbour/01-Lamp.md"),
            "It went out.\n",
        )
        .unwrap();
        red.says("offline");
        red.run();
        let before = red.copier.line();
        assert!(before.starts_with("Not complete: The Lamp"), "{before}");
        fs::remove_file(red.dir.path().join("drive/says")).unwrap();
        let away = red.dir.path().join("stick");
        fs::rename(&lamp, &away).unwrap();
        red.run();
        assert_eq!(red.thing(&lamp).number, 1);
        let after = red.copier.line();
        assert!(!after.starts_with("Complete"), "{after}");
    }

    /// Its words are copied from the place it has now, or nobody wants them.
    #[test]
    fn a_project_that_moved_or_was_deleted_isnt_behind() {
        for moved in [true, false] {
            let mut red = Laptop::new();
            let lamp = red.project("The Lamp");
            red.project("Tides");
            red.run();
            fs::write(
                lamp.join("manuscript/01-The-Harbour/01-Lamp.md"),
                "It went out.\n",
            )
            .unwrap();
            red.says("offline");
            red.run();
            assert!(red.copier.line().starts_with("Not complete: The Lamp"));
            fs::remove_file(red.dir.path().join("drive/says")).unwrap();
            if moved {
                fs::rename(&lamp, red.documents().join("The Old Lamp")).unwrap();
            } else {
                fs::remove_dir_all(&lamp).unwrap();
                red.copier.deleted(&lamp);
            }
            red.run();
            let line = red.copier.line();
            assert!(line.starts_with("Complete"), "moved: {moved}: {line}");
        }
    }

    /// The files that couldn't be read are gone with their project, or they're
    /// counted where it is now.
    #[test]
    fn files_that_cant_be_copied_arent_counted_after_their_project_went() {
        for moved in [true, false] {
            let mut red = Laptop::new();
            let lamp = red.project("The Lamp");
            red.project("Tides");
            let shut = lamp.join("images/shut.png");
            fs::write(&shut, "nobody can read it").unwrap();
            fs::set_permissions(&shut, fs::Permissions::from_mode(0o000)).unwrap();
            let old = red.documents().join("Old");
            fs::create_dir_all(old.join("manuscript")).unwrap();
            fs::write(old.join("manuscript/01-Oil.md"), "Oil.\n").unwrap();
            fs::write(old.join("novel.toml"), "title = \"Old\"\n").unwrap();
            red.run();
            let line = red.copier.line();
            assert!(line.contains("1 file can't be copied"), "{line}");
            assert!(line.contains("in the old format"), "{line}");
            fs::remove_dir_all(&old).unwrap();
            red.copier.deleted(&old);
            if moved {
                fs::rename(&lamp, red.documents().join("The Old Lamp")).unwrap();
            } else {
                fs::remove_dir_all(&lamp).unwrap();
                red.copier.deleted(&lamp);
            }
            red.run();
            let line = red.copier.line();
            assert!(!line.contains("old format"), "{line}");
            assert_eq!(line.contains("1 file can't be copied"), moved, "{line}");
            assert!(!line.contains("2 files"), "{line}");
            assert_eq!(line.starts_with("Complete"), !moved, "{line}");
        }
    }

    /// Another project got the name and the place of one that was deleted.
    #[test]
    fn a_new_project_where_one_was_deleted_still_waits_for_its_drive() {
        let mut red = Laptop::new();
        red.project("Tides");
        let lamp = red.project("The Lamp");
        red.run();
        fs::remove_dir_all(&lamp).unwrap();
        red.copier.deleted(&lamp);
        red.run();
        red.project("The Lamp");
        red.run();
        fs::write(lamp.join("manuscript/01-The-Harbour/02-Oil.md"), "Oil.\n").unwrap();
        red.says("offline");
        red.run();
        fs::remove_file(red.dir.path().join("drive/says")).unwrap();
        fs::rename(&lamp, red.dir.path().join("stick")).unwrap();
        red.run();
        let line = red.copier.line();
        assert!(line.starts_with("Not complete: The Lamp"), "{line}");
    }

    /// The old folder stays, and the project is in the new format beside it.
    #[test]
    fn a_project_in_the_new_format_isnt_called_old_any_more() {
        let mut red = Laptop::new();
        red.project("Tides");
        let old = red.documents().join("Old");
        fs::create_dir_all(old.join("manuscript")).unwrap();
        fs::create_dir_all(old.join(".grimoire")).unwrap();
        fs::write(old.join("manuscript/01-Oil.md"), "Oil.\n").unwrap();
        fs::write(old.join("novel.toml"), "title = \"Old\"\n").unwrap();
        red.run();
        assert!(red.copier.line().contains("in the old format"));
        let note = old.join(".grimoire/moved-to-new-format.json");
        // It only tried to, and may never go on.
        let new = red.documents().join("Old (new)");
        let moved = |trying: bool| {
            serde_json::json!({ "old": old, "new": new, "trying": trying }).to_string()
        };
        fs::write(&note, moved(true)).unwrap();
        red.run();
        assert!(red.copier.line().contains("in the old format"));
        fs::write(&note, moved(false)).unwrap();
        red.run();
        let line = red.copier.line();
        assert!(!line.contains("in the old format"), "{line}");
        assert!(line.starts_with("Complete"), "{line}");
    }

    /// A stick keeps the time in steps of two seconds. Anywhere else a file
    /// with nearly the same time is another one.
    #[test]
    fn a_file_that_waits_is_known_by_its_time() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("01-Lamp.md");
        fs::write(&path, "It went out.\n").unwrap();
        let at = |secs: i64, nanos| DateTime::from_timestamp(1_800_000_000 + secs, nanos).unwrap();
        let waits = at(1, 234_567_891);
        let thing = Thing {
            late: Some(vec![Had {
                size: 13,
                changed: waits,
                own: None,
            }]),
            ..Thing::default()
        };
        for (now, same) in [
            (waits, true),
            (at(1, 234_567_800), true),
            (at(1, 230_000_000), true),
            (at(1, 0), true),
            (at(0, 0), true),
            (at(2, 0), true),
            (at(0, 765_432_198), false),
            (at(2, 234_567_891), false),
            (at(4, 0), false),
        ] {
            let file = File::options().write(true).open(&path).unwrap();
            file.set_modified(now.into()).unwrap();
            assert_eq!(thing.moved_to(dir.path()), same, "{now}");
        }
    }

    /// The last thing the writer did before it moved was to delete a scene.
    #[test]
    fn a_project_that_moved_after_a_deletion_isnt_behind() {
        let mut red = Laptop::new();
        let lamp = red.project("The Lamp");
        let extra = lamp.join("manuscript/01-The-Harbour/02-Oil.md");
        fs::write(&extra, "Oil.\n").unwrap();
        red.run();
        fs::remove_file(extra).unwrap();
        red.says("offline");
        red.run();
        assert!(red.copier.line().starts_with("Not complete: The Lamp"));
        fs::remove_file(red.dir.path().join("drive/says")).unwrap();
        fs::rename(&lamp, red.documents().join("The Old Lamp")).unwrap();
        red.run();
        let line = red.copier.line();
        assert!(line.starts_with("Complete"), "{line}");
    }

    /// An older copy of its folder isn't the project that went away with words
    /// that weren't copied.
    #[test]
    fn an_older_copy_of_a_project_isnt_where_it_moved() {
        let mut red = Laptop::new();
        let lamp = red.project("The Lamp");
        let spare = red.dir.path().join("The Lamp");
        let done = std::process::Command::new("cp")
            .arg("-a")
            .args([&lamp, &spare])
            .status();
        assert!(done.unwrap().success());
        red.run();
        fs::write(
            lamp.join("manuscript/01-The-Harbour/01-Lamp.md"),
            "It went out.\n",
        )
        .unwrap();
        red.says("offline");
        red.run();
        fs::remove_file(red.dir.path().join("drive/says")).unwrap();
        fs::rename(&lamp, red.dir.path().join("away")).unwrap();
        fs::rename(&spare, red.documents().join("A Spare Lamp")).unwrap();
        red.run();
        let line = red.copier.line();
        assert!(line.starts_with("Not complete: The Lamp"), "{line}");
    }

    /// Something new in an older copy of the folder, like its title, doesn't
    /// bring the words that are still waiting.
    #[test]
    fn a_change_in_an_older_copy_doesnt_bring_the_words_that_wait() {
        const SCENE: &str = "manuscript/01-The-Harbour/01-Lamp.md";
        let mut wrong = Vec::new();
        for waits in ["a scene", "an older copy", "a picture", "a shut file"] {
            let mut red = Laptop::new();
            let lamp = red.project("The Lamp");
            red.run();
            let spare = red.dir.path().join("The Lamp");
            let done = std::process::Command::new("cp")
                .arg("-a")
                .args([&lamp, &spare])
                .status();
            assert!(done.unwrap().success());
            match waits {
                "a scene" | "an older copy" => {
                    fs::write(lamp.join(SCENE), "It went out.\n").unwrap();
                    red.says("offline");
                    red.run();
                    fs::remove_file(red.dir.path().join("drive/says")).unwrap();
                }
                "a picture" => {
                    // The copy has no time left for it.
                    fs::write(lamp.join("images/lamp.png"), "Another lamp").unwrap();
                    red.begin(vec![Ask::OnDisk(lamp.clone())], None);
                    red.wait();
                    assert!(red.thing(&lamp).waiting > 0);
                }
                _ => {
                    let shut = lamp.join("images/shut.png");
                    fs::write(&shut, "nobody can read it").unwrap();
                    fs::set_permissions(&shut, fs::Permissions::from_mode(0o000)).unwrap();
                    red.run();
                    assert_eq!(red.thing(&lamp).left, 1);
                }
            }
            let line = red.copier.line();
            assert!(!line.starts_with("Complete"), "{waits}: {line}");
            fs::rename(&lamp, red.dir.path().join("away")).unwrap();
            fs::write(spare.join("novel.toml"), "title = \"A Spare Lamp\"\n").unwrap();
            let here = red.documents().join("A Spare Lamp");
            if waits == "an older copy" {
                // Like one that is brought back: every file has a new date.
                let done = std::process::Command::new("cp")
                    .arg("-r")
                    .args([&spare, &here])
                    .status();
                assert!(done.unwrap().success());
            } else {
                fs::rename(&spare, &here).unwrap();
            }
            red.run();
            assert!(red.titles().contains(&"A Spare Lamp".into()), "{waits}");
            let line = red.copier.line();
            if line.starts_with("Complete") {
                wrong.push(format!("{waits}: {line}"));
            }
        }
        assert!(wrong.is_empty(), "{wrong:?}");
    }

    #[test]
    fn r15_a_spare_needs_the_files_waiting_for_a_copy() {
        let mut wrong = Vec::new();
        for path in [
            ".grimoire/writingdeck/review-notes.json",
            ".grimoire/history/.draft",
            "exports/lamp.pdf",
            "typst/lamp.typ",
        ] {
            let mut red = Laptop::new();
            let lamp = red.project("The Lamp");
            red.run();
            let spare = red.dir.path().join("spare");
            assert!(
                std::process::Command::new("cp")
                    .arg("-a")
                    .args([&lamp, &spare])
                    .status()
                    .unwrap()
                    .success()
            );
            let file = lamp.join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, r#"{"note":"Check this passage."}"#).unwrap();
            red.says("offline");
            red.run();
            assert!(red.copier.line().starts_with("Not complete: The Lamp"));
            assert!(red.thing(&lamp).moved_to(&lamp));
            fs::remove_file(red.dir.path().join("drive/says")).unwrap();
            fs::rename(&lamp, red.dir.path().join("away")).unwrap();
            fs::rename(&spare, red.documents().join("A Spare Lamp")).unwrap();
            red.run();
            if !red.copier.line().starts_with("Not complete: The Lamp") {
                wrong.push(path);
            }
        }
        assert!(wrong.is_empty(), "{wrong:?}");
    }

    /// WrOS writes its own small files again when a project opens in its new place.
    #[test]
    fn r15_a_project_moved_to_another_drive_and_opened_there_isnt_behind() {
        let mut red = Laptop::new();
        let lamp = red.project("The Lamp");
        let own = ".grimoire/writingdeck/last-place.json";
        fs::create_dir_all(lamp.join(own).parent().unwrap()).unwrap();
        fs::write(lamp.join(own), "1").unwrap();
        red.run();
        fs::write(lamp.join(own), "2").unwrap();
        fs::write(
            lamp.join("manuscript/01-The-Harbour/01-Lamp.md"),
            "It went out.\n",
        )
        .unwrap();
        red.says("offline");
        red.run();
        assert!(red.copier.line().starts_with("Not complete: The Lamp"));
        fs::remove_file(red.dir.path().join("drive/says")).unwrap();
        let there = red.documents().join("The Old Lamp");
        let done = std::process::Command::new("cp")
            .arg("-a")
            .args([&lamp, &there])
            .status();
        assert!(done.unwrap().success());
        fs::remove_dir_all(&lamp).unwrap();
        fs::write(there.join(own), "a longer one").unwrap();
        red.run();
        let line = red.copier.line();
        assert!(line.starts_with("Complete"), "{line}");
    }

    #[test]
    fn r15_an_empty_inventory_cannot_identify_a_move() {
        let red = Laptop::new();
        let lamp = red.project("The Lamp");
        let thing = Thing {
            late: Some(Vec::new()),
            ..Thing::default()
        };
        assert!(!thing.moved_to(&lamp));
    }

    /// The stick goes while WrOS looks at the project on it.
    #[test]
    fn a_folder_that_cant_be_read_doesnt_say_that_nothing_waits() {
        let mut red = Laptop::new();
        let lamp = red.project("The Lamp");
        // Title, scene, picture and both Typst files (the scene and wros.typ).
        assert_eq!(changed_since(&lamp, None).unwrap().len(), 5);
        let now = Some(Utc::now() + chrono::Duration::minutes(1));
        assert_eq!(changed_since(&lamp, now), Some(Vec::new()));
        assert_eq!(changed_since(&red.documents().join("None"), now), None);
        let mut thing = Thing::default();
        assert!(!thing.moved_to(&lamp), "nobody knows what waits");
        thing.late = changed_since(&lamp, None);
        assert!(thing.moved_to(&lamp));
        red.run();
        assert!(red.thing(&lamp).late.is_none());
        assert!(red.thing(&lamp).whole.is_some());
    }

    /// The writer went on before WrOS looked: another number for the scene,
    /// and, if it's the same folder, new words in it too.
    #[test]
    fn a_project_that_moved_and_was_changed_there_isnt_behind() {
        for same_drive in [true, false] {
            let mut red = Laptop::new();
            let lamp = red.project("The Lamp");
            red.run();
            let scene = "manuscript/01-The-Harbour/01-Lamp.md";
            fs::write(lamp.join(scene), "It went out.\n").unwrap();
            red.says("offline");
            red.run();
            assert!(red.copier.line().starts_with("Not complete: The Lamp"));
            fs::remove_file(red.dir.path().join("drive/says")).unwrap();
            let there = red.documents().join("The Old Lamp");
            if same_drive {
                fs::rename(&lamp, &there).unwrap();
            } else {
                let done = std::process::Command::new("cp")
                    .arg("-a")
                    .args([&lamp, &there])
                    .status();
                assert!(done.unwrap().success());
                fs::remove_dir_all(&lamp).unwrap();
            }
            let later = there.join("manuscript/01-The-Harbour/03-Lamp.md");
            fs::rename(there.join(scene), &later).unwrap();
            if same_drive {
                fs::write(later, "It went out again.\n").unwrap();
            }
            red.run();
            let line = red.copier.line();
            assert!(line.starts_with("Complete"), "{same_drive}: {line}");
        }
    }

    /// Nobody can wait for a stick that never comes back.
    #[test]
    fn a_project_that_stays_away_isnt_waited_for_forever() {
        let mut red = Laptop::new();
        let lamp = red.project("The Lamp");
        red.run();
        red.says("offline");
        fs::write(lamp.join("images/lamp.png"), "Another lamp").unwrap();
        red.run();
        fs::remove_file(red.dir.path().join("drive/says")).unwrap();
        fs::remove_dir_all(&lamp).unwrap();
        for (days, says) in [(29, "Not complete"), (31, "Complete")] {
            let thing = red.copier.kept.things.get_mut(&lamp).unwrap();
            thing.behind = Some(Utc::now() - chrono::Duration::days(days));
            let kept = serde_json::to_vec(&red.copier.kept).unwrap();
            fs::write(red.dir.path().join("state").join(KEPT), kept).unwrap();
            assert_eq!(red.run(), None, "{days} days");
            let line = red.copier.line();
            assert!(line.starts_with(says), "{days} days: {line}");
        }
    }

    #[test]
    fn a_failed_check_replaces_complete_until_a_check_succeeds() {
        let mut red = Laptop::new();
        red.project("The Lamp");
        red.run();
        assert!(red.copier.line().starts_with("Complete"));
        let lock = red.dir.path().join("state/copies.lock");
        fs::remove_file(&lock).unwrap();
        fs::create_dir(&lock).unwrap();
        let message = red.run().expect("the failure reaches the writer");
        assert!(red.copier.line().contains(&message));
        assert!(!red.copier.line().starts_with("Complete"));
        fs::remove_dir(lock).unwrap();
        red.run();
        assert!(red.copier.line().starts_with("Complete"));
    }

    #[test]
    fn stopping_copies_in_another_window_stops_scheduled_and_final_runs() {
        let mut red = Laptop::new();
        let mut other = Copier::new(&red.dir.path().join("state"));
        red.copier.agree(false).unwrap();
        other.now();
        assert!(!other.is_due(Instant::now()));
        assert!(!other.last_one_is_due());
        assert!(other.last_one_done());
        assert!(!other.agreed());
    }

    #[test]
    fn r2_app_stop_waiting_for_pack() {
        let red = Laptop::new();
        let root = red.project("Lamp");
        let (script, env) = drive(&red.dir.path().join("drive"));
        let stop = Arc::new(AtomicBool::new(true));
        let run = Run {
            shelf: DriveShelf::new(script, env, stop),
            state: red.dir.path().join("state"),
            marks: Default::default(),
            deleted: Vec::new(),
            asked: false,
            until: Instant::now(),
        };
        let (send, packed) = std::sync::mpsc::channel();
        send.send(Err(Trouble::Here("late reply".into()))).unwrap();
        assert!(matches!(
            run.ready(
                &root,
                Some(Ask::Open(root.clone(), packed)),
                "",
                red.dir.path()
            ),
            Err(Refused::Trouble(Trouble::Stopped))
        ));
    }

    #[test]
    fn r5_consent_removed_in_another_window_rejects_the_pack_reply() {
        let red = Laptop::new();
        let root = red.project("Lamp");
        let state = red.dir.path().join("state");
        let (script, env) = drive(&red.dir.path().join("drive"));
        let stop = Arc::new(AtomicBool::new(false));
        let run = Run {
            shelf: DriveShelf::new(script, env, stop).with_consent(state.join(AGREED)),
            state: state.clone(),
            marks: Default::default(),
            deleted: Vec::new(),
            asked: false,
            until: Instant::now(),
        };
        let (send, packed) = std::sync::mpsc::channel();
        Copier::new(&state).agree(false).unwrap();
        send.send(Err(Trouble::Here("late reply".into()))).unwrap();
        assert!(matches!(
            run.ready(
                &root,
                Some(Ask::Open(root.clone(), packed)),
                "",
                red.dir.path()
            ),
            Err(Refused::Trouble(Trouble::Stopped))
        ));
    }

    #[test]
    fn stopping_copies_in_another_window_stops_a_prepared_upload() {
        let mut red = Laptop::new();
        let lamp = red.project("The Lamp");
        let book = BookFile::start(&lamp).unwrap();
        let (send, packed) = std::sync::mpsc::channel();
        red.begin(vec![Ask::Open(lamp, packed)], None);
        let mut other = Copier::new(&red.dir.path().join("state"));
        other.agree(false).unwrap();
        let _ = send.send(book.pack(String::new()).recv().unwrap());
        red.wait();
        assert!(red.asked().is_empty());
        drop(book);
    }

    #[test]
    fn r4_a_prepared_copy_cannot_send_forgotten_history() {
        let mut red = Laptop::new();
        let lamp = red.project("Lamp");
        let book = BookFile::start(&lamp).unwrap();
        let packed = book.pack(String::new());
        assert!(book.finish(crate::book_file::WAIT));
        book_file::forget(&lamp, false).unwrap();
        red.begin(vec![Ask::Open(lamp, packed)], None);
        red.wait();
        assert!(red.titles().is_empty());
    }

    #[test]
    fn r3_app_lost_ids() {
        let mut red = Laptop::new();
        let lamp = red.project("Lamp");
        red.run();
        let twin = red.documents().join("Twin");
        assert!(
            std::process::Command::new("cp")
                .arg("-r")
                .args([&lamp, &twin])
                .status()
                .unwrap()
                .success()
        );
        red.run();
        let first = red.thing(&lamp).id.clone();
        let second = red.thing(&twin).id.clone();
        assert_ne!(first, second);
        fs::remove_file(red.dir.path().join("state").join(KEPT)).unwrap();
        let book = BookFile::start(&twin).unwrap();
        red.begin(
            vec![Ask::Open(twin.clone(), book.pack(String::new()))],
            Some(red.others()),
        );
        red.wait();
        assert_ne!(red.thing(&twin).id, first);
        assert_ne!(red.thing(&lamp).id, second);
    }

    #[test]
    fn r3_app_rechecked() {
        let mut red = Laptop::new();
        let lamp = red.project("Lamp");
        red.run();
        let (gone, packed) = std::sync::mpsc::channel();
        drop(gone);
        red.begin(vec![Ask::Open(lamp, packed)], None);
        red.wait();
        assert!(red.copier.line().contains("behind"));
        red.run();
        assert!(
            red.copier.line().starts_with("Complete"),
            "{}",
            red.copier.line()
        );
    }

    #[test]
    fn a_project_copied_by_hand_has_copies_of_its_own() {
        let mut red = Laptop::new();
        let lamp = red.project("The Lamp");
        red.run();
        let twin = red.documents().join("Twin");
        let copied = std::process::Command::new("cp")
            .arg("-r")
            .args([&lamp, &twin])
            .status()
            .unwrap();
        assert!(copied.success());
        fs::write(twin.join("novel.toml"), "title = \"The Twin\"\n").unwrap();
        for _ in 0..3 {
            for root in [&lamp, &twin] {
                let scene = root.join("manuscript/01-The-Harbour/01-Lamp.md");
                let words = fs::read_to_string(&scene).unwrap() + "\nMore.\n";
                fs::write(scene, words).unwrap();
            }
            red.run();
            assert_eq!(red.titles(), ["The Lamp", "The Twin"]);
        }
        let (one, two) = (red.thing(&lamp).id.clone(), red.thing(&twin).id.clone());
        assert_eq!(two, format!("{one}-2"));
        // Its ID stays, also when the other one is gone.
        fs::remove_dir_all(&lamp).unwrap();
        fs::write(twin.join("novel.toml"), "title = \"A Twin\"\n").unwrap();
        red.run();
        assert_eq!(red.thing(&twin).id, two);
        assert_eq!(red.titles(), ["A Twin", "The Lamp"]);
    }

    #[test]
    fn a_lost_map_reserves_only_this_laptops_old_copies() {
        let mut red = Laptop::new();
        let lamp = red.project("The Lamp");
        red.run();
        let id = red.thing(&lamp).id.clone();
        red.copier = Copier::new(&red.dir.path().join("state-2"));
        red.copier.agree(true).unwrap();
        red.run();
        fs::remove_file(red.dir.path().join("state").join(KEPT)).unwrap();
        red.copier = Copier::new(&red.dir.path().join("state"));
        red.copier.agree(true).unwrap();
        red.run();
        assert_eq!(red.thing(&lamp).id, format!("{id}-2"));
    }

    #[test]
    fn a_second_laptop_copies_into_the_same_projects_folder() {
        let mut red = Laptop::new();
        let lamp = red.project("The Lamp");
        red.run();
        let id = red.thing(&lamp).id.clone();
        red.asked();
        // Another laptop, or this one after a reinstall: a new device, the same project.
        red.copier = Copier::new(&red.dir.path().join("state-2"));
        red.copier.agree(true).unwrap();
        fs::write(
            lamp.join("manuscript/01-The-Harbour/01-Lamp.md"),
            "The later words.\n",
        )
        .unwrap();
        red.run();
        assert_eq!(red.thing(&lamp).id, id);
        let sent = red.asked();
        assert!(
            !sent
                .iter()
                .any(|a| a.starts_with("copy-put projects/")
                    && !a.contains(&format!("projects/{id}/"))),
            "{sent:?}"
        );
        let (script, env) = drive(&red.dir.path().join("drive"));
        let shelf = DriveShelf::new(script, env, Arc::default());
        let found = look(&shelf).unwrap().found;
        assert_eq!(found.len(), 2);
        let times: Vec<_> = found.iter().map(|f| f.manifest.time.clone()).collect();
        assert!(
            times[0] > times[1],
            "the newest copy comes first: {times:?}"
        );
    }

    #[test]
    fn whatever_is_new_is_behind_while_drive_takes_nothing() {
        let mut red = Laptop::new();
        let (lamp, tide) = (red.project("The Lamp"), red.project("The Tide"));
        red.run();
        red.says("full");
        red.run();
        assert!(red.copier.line().starts_with("Complete"), "nothing was new");
        fs::write(lamp.join("images/lamp.png"), "brighter").unwrap();
        assert_eq!(red.run(), None);
        let why = "Not complete: The Lamp: there is no room left";
        assert_eq!(red.copier.line(), why);
        assert_eq!(red.thing(&tide).behind, None);
        fs::write(tide.join("images/lamp.png"), "darker").unwrap();
        red.asked();
        red.run();
        assert!(red.copier.line().contains("The Lamp and 1 more"));
        assert_eq!(red.asked().len(), 1, "one refusal is enough");
        assert!(!red.copier.is_due(Instant::now() + LATER - TURN));
        assert!(red.copier.is_due(Instant::now() + LATER));

        // A day later the writer hears of it, once.
        let mut kept = red.copier.kept.clone();
        let day = Utc::now() - TELL;
        kept.things.get_mut(&lamp).unwrap().behind = Some(day);
        let state = red.dir.path().join("state").join(KEPT);
        fs::write(state, serde_json::to_vec(&kept).unwrap()).unwrap();
        assert!(red.run().unwrap().contains("The Lamp"));
        assert_eq!(red.run(), None);
        assert_eq!(red.thing(&lamp).behind, Some(day));

        fs::remove_file(red.dir.path().join("drive/says")).unwrap();
        red.run();
        assert!(red.copier.line().starts_with("Complete"));
        assert_eq!(red.thing(&lamp).behind, None);
    }

    #[test]
    fn before_closing_only_the_words_go() {
        let mut red = Laptop::new();
        let lamp = red.project("The Lamp");
        let book = BookFile::start(&lamp).unwrap();
        assert!(!red.copier.last_one_done());
        assert!(red.copier.last_one_is_due());
        assert!(!red.copier.last_one_is_due(), "it's asked for once");
        let packed = book.pack(red.copier.stamp(&lamp));
        red.begin(vec![Ask::Open(lamp.clone(), packed)], None);
        assert!(!red.copier.last_one_done());
        red.wait();
        assert!(red.copier.last_one_done());
        let asked = red.asked();
        assert!(asked.iter().any(|a| a.contains("/book-")));
        assert!(!asked.iter().any(|a| a.contains("/files/")));
        assert!(red.copier.line().starts_with("Still to send: "));
        // The rest goes at the next turn.
        assert!(red.copier.is_due(Instant::now() + SOON));
        assert!(book.finish(Duration::from_secs(30)));
        red.run();
        assert!(
            red.copier.line().starts_with("Complete"),
            "{}",
            red.copier.line()
        );
        // Whoever goes on writing gets another last copy.
        red.copier.stay();
        assert!(!red.copier.last_one_done());
        assert!(red.copier.last_one_is_due());
    }

    #[test]
    fn closing_stops_a_long_run_and_doesnt_wait_for_a_drive_that_hangs() {
        let mut red = Laptop::new();
        red.project("The Lamp");
        fs::write(red.dir.path().join("drive/hang"), "").unwrap();
        let from = Instant::now();
        red.begin(Vec::new(), Some(red.others()));
        assert!(!red.copier.last_one_is_due(), "one is under way");
        red.wait();
        assert!(from.elapsed() < Duration::from_secs(40));
        assert_eq!(
            red.copier.kept.things.values().find(|t| t.why.is_some()),
            None
        );
        assert!(red.copier.last_one_is_due());
        red.asked();
        let lamp = red.documents().join("The Lamp");
        let book = BookFile::start(&lamp).unwrap();
        red.begin(vec![Ask::Open(lamp, book.pack(String::new()))], None);
        let log = red.dir.path().join("drive/asked");
        while !fs::metadata(&log).is_ok_and(|m| m.len() > 0) {
            red.copier.tick();
            assert!(red.copier.is_running(), "no final request reached Drive");
            std::thread::yield_now();
        }
        red.copier.leaving = Leaving::Copying(Instant::now() - PATIENCE);
        assert!(!red.copier.last_one_done());
        assert!(red.copier.stop.load(Ordering::Relaxed));
        red.wait();
        assert_eq!(red.asked().len(), 1);
        drop(book);
        assert!(red.copier.last_one_done());
        // And letting go of a run that hangs ends it.
        let from = Instant::now();
        red.begin(Vec::new(), Some(red.others()));
        drop(red);
        assert!(from.elapsed() < Duration::from_secs(40));
    }

    #[test]
    fn an_old_project_is_named_and_nothing_goes_without_a_yes() {
        let mut red = Laptop::new();
        let old = red.project("The Old One");
        fs::remove_dir_all(old.join(".grimoire")).unwrap();
        fs::remove_dir_all(old.join("typst")).unwrap();
        red.run();
        assert!(red.thing(&old).old);
        let line = red.copier.line();
        assert_eq!(
            line,
            "No complete copy yet · in the old format, so not copied: The Old One"
        );
        red.copier.agree(false).unwrap();
        red.copier.now();
        assert!(!red.copier.is_due(Instant::now() + LATER));
        assert!(red.copier.last_one_done() && !red.copier.last_one_is_due());
        assert!(!Copier::new(&red.dir.path().join("state")).agreed());
    }

    #[test]
    fn r8_a_project_kept_elsewhere_is_still_copied_when_it_was_opened_long_ago() {
        let mut red = Laptop::new();
        let elsewhere = red.dir.path().canonicalize().unwrap().join("Elsewhere");
        let far = red.project(&elsewhere.join("The Far One").display().to_string());
        let mut others = red.others();
        others.known.push(far.clone());
        red.begin(Vec::new(), Some(others));
        red.wait();
        assert_eq!(red.thing(&far).number, 1);
        // Eight others were opened since, and its words came from elsewhere.
        let scene = far.join("manuscript/01-The-Harbour/01-Lamp.md");
        fs::write(scene, "It went out.\n").unwrap();
        red.run();
        assert_eq!(red.thing(&far).number, 2);
    }

    #[test]
    fn a_project_that_moved_is_passed_over() {
        let mut red = Laptop::new();
        let old = red.project("The Old One");
        fs::remove_dir_all(old.join(".grimoire/book")).unwrap();
        fs::remove_dir_all(old.join("typst")).unwrap();
        fs::write(old.join(".grimoire/moved-to-new-format.json"), "{}").unwrap();
        assert!(has_moved(&old));
        let new = red.project("The New One");
        red.run();
        assert_eq!(red.copier.kept.things.get(&old), None);
        assert!(red.copier.kept.things.contains_key(&new));
    }

    #[test]
    fn r14_retry_after_read_access_returns_without_editing() {
        let mut red = Laptop::new();
        let root = red.project("The Lamp");
        let file = root.join("images/shut.png");
        fs::write(&file, "shut").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o000)).unwrap();
        red.run();
        assert_eq!(red.thing(&root).left, 1);
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
        red.copier.now();
        red.run();
        assert_eq!(red.thing(&root).left, 0);
        assert!(!red.copier.stamp(&root).is_empty());
    }

    /// One that can never go, because it's too big, say, doesn't make WrOS
    /// pack the whole project again at every look.
    #[test]
    fn a_file_that_cannot_go_is_tried_again_after_an_hour() {
        let mut red = Laptop::new();
        let root = red.project("The Lamp");
        let file = root.join("images/shut.png");
        fs::write(&file, "shut").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o000)).unwrap();
        red.run();
        assert_eq!(red.thing(&root).left, 1);
        let made = red.thing(&root).made.unwrap();
        red.run();
        assert_eq!(red.thing(&root).made, Some(made), "it was copied again");
        assert!(!red.copier.stamp(&root).is_empty());
        // The writer asked for it.
        red.copier.now();
        assert!(red.copier.stamp(&root).is_empty());
        red.run();
        assert_ne!(red.thing(&root).made, Some(made));
        assert!(!red.copier.stamp(&root).is_empty(), "it asks once");
        let hour = chrono::Duration::hours(1);
        red.copier.kept.things.get_mut(&root).unwrap().made = Some(Utc::now() - hour);
        assert!(red.copier.stamp(&root).is_empty());
    }

    #[test]
    fn a_file_nobody_can_read_is_counted_and_doesnt_hold_up_the_rest() {
        let mut red = Laptop::new();
        let lamp = red.project("The Lamp");
        let shut = lamp.join("images/shut.png");
        fs::write(&shut, "shut").unwrap();
        fs::set_permissions(&shut, fs::Permissions::from_mode(0o000)).unwrap();
        if fs::read(&shut).is_ok() {
            return; // root reads everything
        }
        red.run();
        assert_eq!(red.titles(), ["The Lamp"]);
        let status = red.copier.line();
        assert!(status.starts_with("Not complete · last copy "), "{status}");
        assert!(status.ends_with(" · 1 file can't be copied"), "{status}");
        let left = red.copier.left();
        assert_eq!(left.len(), 1);
        assert!(
            left[0].starts_with("The Lamp: files/images/shut.png: "),
            "{left:?}"
        );
        fs::set_permissions(&shut, fs::Permissions::from_mode(0o600)).unwrap();
        fs::write(&shut, "now readable").unwrap();
        red.run();
        let status = red.copier.line();
        assert!(status.starts_with("Complete · last copy "), "{status}");
        assert!(red.copier.left().is_empty());
    }

    #[test]
    fn two_windows_dont_copy_at_the_same_time() {
        let mut red = Laptop::new();
        red.project("The Lamp");
        let lock = File::create(red.dir.path().join("state/copies.lock")).unwrap();
        // A test beside this one starts programs, so closing the file isn't enough.
        let lock = Alone::new(lock).unwrap();
        red.run();
        assert_eq!(red.asked(), Vec::<String>::new());
        drop(lock);
        red.run();
        assert_eq!(red.titles(), ["The Lamp"]);
    }
}
