//! Native setup, encrypted snapshots and project recovery controls.
use super::*;
use crate::backup_service::{self as service, QueuedBackup, Request, Secret, Status};
use crate::book_file::{self, BookFile, Turn};
use crate::sync_service::{self, Reply as SyncReply, Request as Sync};
use std::collections::VecDeque;
use std::sync::atomic::AtomicBool;
use zeroize::Zeroizing;

pub(super) fn sync_enabled(root: &Path) -> bool {
    // An old project that moved to the new format is finished with Drive.
    root.join(".grimoire/sync.json").is_file() && !grimoire_book::convert::has_moved(root)
}

/// Before a last sync, the book file takes in the folder.
fn take_in_first(book: &mut Option<BookFile>) -> Option<Turn> {
    book.as_mut().map(|book| book.take_in_now(book_file::WAIT))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FormKind {
    NewLocal,
    NewDrive,
    Connect,
    Restore,
    RestoreWithSettings,
    RestoreCommonplace,
    ExportKey,
    Google,
    GoogleFile,
    DriveBrowse,
    DriveMaterialize,
}
/// What the file form looks for on a mounted `WROS-UPDATE` stick.
pub const GOOGLE_TOKEN_FILE: &str = "wros-drive-token.json";
pub struct Form {
    pub kind: FormKind,
    fields: [Zeroizing<String>; 2],
    pub selected: usize,
    snapshot: String,
}
impl Form {
    pub(crate) fn field_count(&self) -> usize {
        if self.kind == FormKind::Connect { 2 } else { 1 }
    }
    fn secret(&self) -> bool {
        self.kind == FormKind::Google
    }
    pub fn title(&self) -> &'static str {
        match self.kind {
            FormKind::NewLocal => "New encrypted backup on a local drive",
            FormKind::NewDrive => "New encrypted backup on Google Drive",
            FormKind::Connect => "Connect an existing encrypted repository",
            FormKind::Restore => "Restore snapshot",
            FormKind::RestoreWithSettings => "Restore snapshot and your settings",
            FormKind::RestoreCommonplace => "Restore Commonplace into a new isolated folder",
            FormKind::ExportKey => "Export recovery key to a safe separate place",
            FormKind::Google => "Connect Google Drive from a trusted computer",
            FormKind::GoogleFile => "Connect Google Drive from a file on a USB stick",
            FormKind::DriveBrowse => "Go to a Google Drive folder",
            FormKind::DriveMaterialize => "Copy from Google Drive to this laptop",
        }
    }
    /// What submitting the filled-in form asks the backup helper to do.
    pub fn request(mut self, project: &Path) -> Request {
        let project = || Some(project.to_string_lossy().into_owned());
        match self.kind {
            FormKind::NewLocal | FormKind::NewDrive => Request::Init {
                repository: self.fields[0].to_string(),
            },
            FormKind::Connect => Request::Connect {
                repository: self.fields[0].to_string(),
                key: self.fields[1].to_string(),
            },
            FormKind::Restore | FormKind::RestoreWithSettings | FormKind::RestoreCommonplace => {
                Request::Restore {
                    settings: self.kind == FormKind::RestoreWithSettings,
                    snapshot: self.snapshot,
                    destination: self.fields[0].to_string(),
                    project: if self.kind == FormKind::RestoreCommonplace {
                        None
                    } else {
                        project()
                    },
                }
            }
            FormKind::ExportKey => Request::ExportKey {
                destination: self.fields[0].to_string(),
            },
            FormKind::Google => Request::ConnectGoogle {
                authorization: Secret(std::mem::take(&mut self.fields[0])),
            },
            FormKind::GoogleFile => Request::ConnectGoogleFile {
                path: self.fields[0].to_string(),
            },
            FormKind::DriveBrowse => Request::DriveList {
                folder: self.fields[0].to_string(),
            },
            FormKind::DriveMaterialize => Request::DriveMaterialize {
                remote: self.fields[0].to_string(),
                destination: self.fields[1].to_string(),
                project: project(),
            },
        }
    }
    pub fn rows(&self) -> Vec<String> {
        let labels: &[&str] = match self.kind {
            FormKind::NewLocal => &["New repository folder (absolute path)"],
            FormKind::NewDrive => &["Google Drive destination (drive:Folder)"],
            FormKind::Connect => &[
                "Repository (absolute path or drive:Folder)",
                "Recovery key file",
            ],
            FormKind::Restore | FormKind::RestoreWithSettings => {
                &["This project or a new folder (absolute path)"]
            }
            FormKind::RestoreCommonplace => &["New folder (absolute path)"],
            FormKind::ExportKey => &["New recovery key file (absolute path)"],
            FormKind::Google => &["Paste authorization JSON (hidden)"],
            FormKind::GoogleFile => &["Authorization file (absolute path)"],
            FormKind::DriveBrowse => &["Google Drive folder (drive:Novels/Drafts)"],
            FormKind::DriveMaterialize => &[
                "From Google Drive",
                "To a new folder or file on this laptop",
            ],
        };
        let mut rows = labels
            .iter()
            .enumerate()
            .map(|(i, label)| {
                format!(
                    "{label}: {}",
                    if self.secret() && !self.fields[i].is_empty() {
                        "[hidden]"
                    } else {
                        self.fields[i].as_str()
                    }
                )
            })
            .collect::<Vec<_>>();
        rows.push("Confirm and continue".into());
        if self.kind == FormKind::Google {
            rows.push("On a trusted computer: rclone authorize drive".into());
            rows.push("Approve in your browser; paste the returned JSON here.".into());
            rows.push("Stored privately outside manuscripts. Escape discards it.".into());
        } else if self.kind == FormKind::GoogleFile {
            rows.push("On a trusted computer: rclone authorize drive, then save only".into());
            rows.push(format!(
                "the returned JSON as {GOOGLE_TOKEN_FILE} on a stick labelled WROS-UPDATE."
            ));
            rows.push(
                "The stick is mounted read-only and the path filled in; or type a path.".into(),
            );
            rows.push("Delete the file from the stick once Google Drive is connected.".into());
        } else if matches!(self.kind, FormKind::NewLocal | FormKind::NewDrive) {
            rows.push("Creates an encrypted repository and a private recovery key.".into());
            rows.push("Export the key separately; losing it makes backups unreadable.".into());
        } else if self.kind == FormKind::RestoreCommonplace {
            rows.push(
                "Open the isolated copy to review its notes before bringing them back.".into(),
            );
        } else if matches!(self.kind, FormKind::Restore | FormKind::RestoreWithSettings) {
            rows.push("This project keeps its text. Older scenes go to history or Trash.".into());
            rows.push("A new folder gets the full verified copy with Drive sync off.".into());
            if self.kind == FormKind::RestoreWithSettings {
                rows.push("Your current settings are kept in a dated folder first.".into());
            }
        } else if self.kind == FormKind::DriveBrowse {
            rows.push("drive: alone is the top of your Drive.".into());
        } else if self.kind == FormKind::DriveMaterialize {
            rows.push("Nothing on this laptop is written over; the place must be new.".into());
            rows.push("The copy is checked against Google Drive before it is kept.".into());
        }
        rows
    }
}

#[derive(Default)]
pub struct Backups {
    pub(super) state: PathBuf,
    /// Test seam for Import's Drive requests, like SyncState's stand-in helper.
    pub script: Option<PathBuf>,
    pub status: Status,
    pub form: Option<Form>,
    pub notice: String,
    pub job: Option<service::Job>,
    pub sync: SyncState,
    pub(crate) copies: crate::copies::Copier,
    pub(crate) back: crate::bring_back::BringBack,
    pub(crate) forget: super::overlays::forget::OnDrive,
    /// Keep each project's worker and replies until its project is reopened.
    shelved_sync: std::collections::BTreeMap<PathBuf, SyncState>,
    /// True once a backup-service reply has been read since `status_ok` was
    /// last cleared. The update gate clears it before asking for fresh status
    /// so a stale or never-loaded status can never be mistaken for "no backups".
    pub status_ok: bool,
    /// Automatic backups of the open book, and whether the running job is one.
    pub auto: AutoBackup,
    pub auto_running: bool,
    /// What the running job is, when a tutorial lesson counts its outcome.
    pub(crate) running: Option<Finished>,
    /// What the running job is doing, said while it runs (#167).
    pub activity: Option<&'static str>,
    /// The last such operation that finished well, until the app reads it.
    pub finished: Option<Finished>,
}

/// A finished backup operation a tutorial lesson can count.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Finished {
    Restore,
    /// Linking ended with Drive connected.
    LinkPhone,
    DriveList,
}

/// The name a backup of this folder is given, as in `project_label` of `wros-backup`.
fn backup_label(folder: &str) -> String {
    let label: String = folder
        .chars()
        .filter(|c| !c.is_control() && (*c == ' ' || !c.is_whitespace()))
        .take(80)
        .collect();
    if label.is_empty() {
        "Book".into()
    } else {
        label
    }
}

/// When an automatic backup of the open book is due. Times are passed in, so the rules are
/// testable without a clock: after saved changes not yet in a verified backup, once the
/// writer has paused for `AUTO_PAUSE`, at most once per `AUTO_EVERY`, never with unsaved
/// words; failures retry after 15 minutes, an hour, then every four hours.
#[derive(Default)]
pub struct AutoBackup {
    /// Saves seen in this session, and how many of them a verified backup covers.
    saves: u64,
    backed_up: u64,
    /// The save count a running backup started from; saves after it still need a backup.
    started_at: Option<u64>,
    saw_dirty: bool,
    last_activity: Option<std::time::Instant>,
    last_run: Option<std::time::Instant>,
    failures: u32,
    pub retry_at: Option<std::time::Instant>,
    failing_since: Option<std::time::SystemTime>,
    pub failure_noticed: bool,
}
pub const AUTO_PAUSE: std::time::Duration = std::time::Duration::from_secs(10 * 60);
/// How long the manuscript rests before Commonplace may tidy its saved edits.
const CHECKPOINT_PAUSE: std::time::Duration = std::time::Duration::from_secs(60);
/// How long after a checkpoint fails before the next try, which reads the library again.
const CHECKPOINT_RETRY: std::time::Duration = std::time::Duration::from_secs(60 * 60);
pub const AUTO_EVERY: std::time::Duration = std::time::Duration::from_secs(60 * 60);
const AUTO_RETRY: [std::time::Duration; 3] = [
    std::time::Duration::from_secs(15 * 60),
    std::time::Duration::from_secs(60 * 60),
    std::time::Duration::from_secs(4 * 60 * 60),
];
const AUTO_FAILING_NOTICE: std::time::Duration = std::time::Duration::from_secs(24 * 60 * 60);

impl AutoBackup {
    /// Called every tick: typing is activity, and the end of unsaved words is a save.
    pub fn observe(&mut self, now: std::time::Instant, dirty: bool) {
        if dirty {
            self.last_activity = Some(now);
        } else if self.saw_dirty {
            self.saves += 1;
            self.last_activity = Some(now);
        }
        self.saw_dirty = dirty;
    }
    pub fn due(&self, now: std::time::Instant) -> bool {
        self.saves > self.backed_up
            && self.started_at.is_none()
            && !self.saw_dirty
            && self.last_activity.is_some_and(|t| now >= t + AUTO_PAUSE)
            && self.last_run.is_none_or(|t| now >= t + AUTO_EVERY)
            && self.retry_at.is_none_or(|t| now >= t)
    }
    pub fn start(&mut self, now: std::time::Instant) {
        self.started_at = Some(self.saves);
        self.last_run = Some(now);
    }
    pub fn finish(&mut self, ok: bool, now: std::time::Instant, wall: std::time::SystemTime) {
        let started = self.started_at.take().unwrap_or(self.backed_up);
        if ok {
            self.backed_up = started;
            self.failures = 0;
            self.retry_at = None;
            self.failing_since = None;
            self.failure_noticed = false;
        } else {
            self.failures += 1;
            let step = (self.failures as usize - 1).min(AUTO_RETRY.len() - 1);
            self.retry_at = Some(now + AUTO_RETRY[step]);
            self.last_run = None; // a retry is not held back by the hourly limit
            self.failing_since.get_or_insert(wall);
        }
    }
    pub fn failing_for_a_day(&self, wall: std::time::SystemTime) -> bool {
        self.failing_since
            .and_then(|since| wall.duration_since(since).ok())
            .is_some_and(|age| age >= AUTO_FAILING_NOTICE)
    }
    pub fn failing(&self) -> bool {
        self.failures > 0
    }
}

type SyncResult = Result<SyncReply, String>;

/// Readable Google Drive sync of one project.
#[derive(Default)]
pub struct SyncState {
    pub job: Option<service::Job<SyncReply>>,
    /// The operation the running job performs, so its reply is handled right.
    pub running: Option<Sync>,
    pub last: Option<SyncResult>,
    /// Replies collected while shelved are handled in order when the project reopens.
    done: VecDeque<(Option<Sync>, SyncResult)>,
    /// Leaving saved files that the running worker may already have scanned.
    follow_up: bool,
    deferred: VecDeque<Sync>,
    /// The book file's work that the next run waits for.
    book: Option<Turn>,
    /// The shelved run's outcome was said, if it needed saying.
    told: bool,
    /// When the next periodic sync is due; `None` until the book is first seen.
    pub next: Option<std::time::Instant>,
    /// A save or edit restarts this pause, independently of the periodic run.
    after_activity: Option<std::time::Instant>,
    /// Whether the book had unsaved words at the last tick (a save ends that).
    pub saw_dirty: bool,
    /// A final run was requested by the existing close or power save gate.
    leaving: bool,
    /// Keep an offline reply in mind until the next successful sync.
    offline: bool,
    /// Files a sync parked Drive's version beside, until they are settled.
    pub pending: Vec<crate::sync_service::Pending>,
    /// Parked copies already announced as needing a merge.
    pub announced: Vec<String>,
    /// Test seam: a stand-in helper and its environment.
    pub script: Option<PathBuf>,
    pub env: Vec<(&'static str, PathBuf)>,
}
/// Every few minutes while sync is on, and once the writer has paused.
pub const SYNC_EVERY: std::time::Duration = std::time::Duration::from_secs(5 * 60);
pub const SYNC_AFTER_SAVE: std::time::Duration = std::time::Duration::from_secs(90);

impl SyncState {
    pub(super) fn saved(&mut self, now: std::time::Instant) {
        self.after_activity = Some(now + SYNC_AFTER_SAVE);
        self.leaving = false;
    }
    fn observe(&mut self, now: std::time::Instant, dirty: bool) {
        if dirty || self.saw_dirty {
            self.saved(now);
        }
        self.saw_dirty = dirty;
        self.next.get_or_insert(now);
    }
    fn due(&self, now: std::time::Instant) -> bool {
        !self.saw_dirty
            && self.job.is_none()
            && (self.next.is_some_and(|next| now >= next)
                || self.after_activity.is_some_and(|next| now >= next))
    }
    fn start(&mut self, now: std::time::Instant) {
        self.next = Some(now + SYNC_EVERY);
        self.after_activity = None;
    }
    /// Retire the worker once its reply arrives. Only then may the next pass start.
    fn collect(&mut self) {
        let Some(job) = &self.job else {
            return;
        };
        let result = match job.result.try_recv() {
            Ok(result) => result,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                Err("the sync worker stopped".into())
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
        };
        self.job = None;
        self.done.push_back((self.running.take(), result));
    }

    fn request(&mut self, request: Sync, timeline: Option<&timeline::Timeline>) {
        if self.job.is_some() {
            return;
        }
        let book = self.book.take();
        let after_book = move |stop: &AtomicBool| {
            if let Some(book) = book {
                book.wait_unless(stop);
            }
        };
        let job = self
            .script
            .clone()
            .or_else(sync_service::script)
            .ok_or_else(|| "the WrOS Google Drive sync helper is not installed".to_owned())
            .and_then(|script| {
                let env = self.env.clone();
                match (&request, timeline) {
                    (
                        Sync::Sync {
                            project,
                            allow_deletes,
                        },
                        Some(timeline),
                    ) => {
                        // The worker waits for Git so the input thread can keep going.
                        let checkpoint_ns = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .ok()
                            .and_then(|d| u64::try_from(d.as_nanos()).ok());
                        let checkpoint =
                            timeline.queue_checkpoint(Entry::Save, timeline::CHECKPOINT_WAIT);
                        let (project, allow_deletes) = (project.clone(), *allow_deletes);
                        sync_service::spawn_after(
                            move |stop| {
                                let recorded = checkpoint.wait();
                                after_book(stop);
                                Sync::SyncWithTimeline {
                                    project,
                                    allow_deletes,
                                    timeline: recorded && checkpoint_ns.is_some(),
                                    checkpoint_ns,
                                }
                            },
                            script,
                            env,
                        )
                    }
                    _ => {
                        let request = request.clone();
                        sync_service::spawn_after(
                            move |stop| {
                                after_book(stop);
                                request
                            },
                            script,
                            env,
                        )
                    }
                }
            });
        match job {
            Ok(job) => {
                self.job = Some(job);
                self.running = Some(request);
            }
            Err(error) => self.done.push_back((None, Err(error))),
        }
    }

    fn request_run(
        &mut self,
        root: &Path,
        allow_deletes: bool,
        timeline: Option<&timeline::Timeline>,
    ) {
        if self.job.is_none() {
            self.start(Instant::now());
            self.request(
                Sync::Sync {
                    project: root.to_string_lossy().into_owned(),
                    allow_deletes,
                },
                timeline,
            );
        }
    }

    /// The last run for this project waits until its book file has the folder.
    fn queue_final(
        &mut self,
        root: &Path,
        timeline: Option<&timeline::Timeline>,
        book: Option<Turn>,
    ) {
        self.book = book;
        self.follow_up = self.job.is_some();
        if !self.follow_up {
            self.request_run(root, false, timeline);
        }
    }

    fn run_follow_up(&mut self, root: &Path, timeline: Option<&timeline::Timeline>) {
        if self.job.is_none() && std::mem::take(&mut self.follow_up) && sync_enabled(root) {
            self.request_run(root, false, timeline);
        }
    }

    fn poll_shelved(&mut self, root: &Path) -> bool {
        self.collect();
        // A shelved project has no active timeline. The helper keeps its usual dated
        // copies if it needs to replace files without a timeline checkpoint.
        self.run_follow_up(root, None);
        self.job.is_some()
    }

    pub(crate) fn has_work(&self) -> bool {
        self.job.is_some() || self.follow_up || !self.deferred.is_empty()
    }
    /// One line on where sync stands, for the Backups screen.
    pub fn line(&self) -> String {
        if let Some(job) = &self.job {
            return job.status_line().replacen("Working:", "Syncing:", 1);
        }
        Self::result_line(
            self.done
                .back()
                .map(|(_, result)| result)
                .or(self.last.as_ref()),
        )
    }
    fn result_line(last: Option<&SyncResult>) -> String {
        match last {
            None => "Not synced yet".into(),
            Some(Err(error)) => format!("Sync did not finish: {error}"),
            Some(Ok(reply)) => match reply.status.as_str() {
                "synced" => {
                    let when = reply
                        .synced_at
                        .as_deref()
                        .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
                        .map(|t| t.with_timezone(&chrono::Local).format("%H:%M").to_string())
                        .unwrap_or_else(|| "just now".into());
                    let mut line = format!(
                        "Synced {when} · {} up, {} down, {} deleted",
                        reply.uploaded, reply.downloaded, reply.deleted
                    );
                    match reply.pending.len() {
                        0 => {}
                        1 => line.push_str(" · 1 file needs merging"),
                        n => line.push_str(&format!(" · {n} files need merging")),
                    }
                    line
                }
                "confirm" => format!("Stopped: this sync would delete {} files", reply.deletes),
                "offline" => "Waiting: Google Drive could not be reached".into(),
                _ => reply.message.clone(),
            },
        }
    }
    /// Deletions the last run stopped for, if it did.
    pub fn confirm_deletes(&self) -> Option<u32> {
        match &self.last {
            Some(Ok(reply)) if reply.status == "confirm" => Some(reply.deletes),
            _ => None,
        }
    }
}

/// How recent a project snapshot must be to count as a backup taken for an update.
pub const FRESH_BACKUP_HOURS: i64 = 24;
impl Backups {
    /// Time of the newest snapshot of exactly this project folder that is at
    /// most `FRESH_BACKUP_HOURS` old, judged against `now`.
    pub fn fresh_snapshot(
        &self,
        project: &Path,
        now: chrono::DateTime<chrono::Utc>,
    ) -> Option<String> {
        self.status
            .snapshots
            .iter()
            .filter(|snapshot| Path::new(&snapshot._path) == project)
            .filter_map(|snapshot| {
                let taken = chrono::DateTime::parse_from_rfc3339(&snapshot.time).ok()?;
                let age = now.signed_duration_since(taken);
                (age >= chrono::Duration::hours(-1)
                    && age <= chrono::Duration::hours(FRESH_BACKUP_HOURS))
                .then(|| snapshot.time.clone())
            })
            .max()
    }
    /// A project switched away from whose last sync still runs, if any: restart, shut
    /// down and Quit wait for it as for the open project's (#168).
    pub(crate) fn shelved_sync_running(&mut self) -> Option<PathBuf> {
        self.shelved_sync
            .iter_mut()
            .find_map(|(root, sync)| sync.poll_shelved(root).then(|| root.clone()))
    }
    /// The syncs kept for the project in the folder `real`, by the name it was
    /// opened under. An error when one of them still runs.
    pub(crate) fn shelved_at(&mut self, real: &Path) -> Result<Vec<PathBuf>, ()> {
        let mut there = Vec::new();
        for (root, sync) in &mut self.shelved_sync {
            if std::fs::canonicalize(root).is_ok_and(|r| r == real) {
                if sync.poll_shelved(root) {
                    return Err(());
                }
                there.push(root.clone());
            }
        }
        Ok(there)
    }
    /// What a deleted project's syncs said isn't about the next one in its place.
    pub(crate) fn forget_shelved(&mut self, roots: &[PathBuf]) {
        self.shelved_sync.retain(|root, _| !roots.contains(root));
    }
    /// One line for each project switched away from whose last sync ended without
    /// syncing, said once; its reply is still handled when that project reopens.
    fn shelved_sync_news(&mut self) -> Vec<String> {
        let mut news = Vec::new();
        for (root, sync) in &mut self.shelved_sync {
            if sync.poll_shelved(root) || sync.told {
                continue;
            }
            let Some((request, result)) = sync.done.back() else {
                continue;
            };
            sync.told = true;
            let switching = matches!(request, Some(Sync::Enable { .. } | Sync::Disable { .. }));
            if switching || matches!(result, Ok(reply) if reply.status == "synced") {
                continue;
            }
            let line = SyncState::result_line(Some(result));
            news.push(format!(
                "{}: {line}. It syncs again when you open it.",
                crate::books::pretty(root)
            ));
        }
        news
    }
    pub fn new(root: &Path, background: bool) -> Self {
        let state = if background {
            grimoire_core::paths::data_dir().join("wros/backup")
        } else {
            root.join(".grimoire/backup-test-state")
        };
        Self {
            copies: crate::copies::Copier::new(&state),
            back: crate::bring_back::BringBack::new(&state),
            state,
            ..Self::default()
        }
    }
    pub fn request(&mut self, request: Request) {
        self.tick();
        if self.job.is_some() {
            self.notice = "A backup operation is already running.".into();
            return;
        }
        let kind = match &request {
            Request::Restore { .. } => Some(Finished::Restore),
            Request::LinkPhone => Some(Finished::LinkPhone),
            Request::DriveList { .. } => Some(Finished::DriveList),
            _ => None,
        };
        let activity = request.activity();
        match service::spawn(request, self.state.clone()) {
            Ok(job) => {
                self.job = Some(job);
                self.running = kind;
                self.activity = Some(activity);
                self.notice = format!("{activity}… Escape returns to writing.");
            }
            Err(error) => self.notice = error,
        }
    }
    fn sync_local_metadata(&mut self) {
        let account_path = self.state.join("google-account.json");
        if !account_path.is_symlink()
            && let Ok(text) = fs::read_to_string(&account_path)
            && let Ok(meta) = serde_json::from_str::<serde_json::Value>(&text)
        {
            if let Some(state) = meta.get("state").and_then(|v| v.as_str()) {
                self.status.google_state = state.to_string();
            }
            if let Some(verified) = meta.get("verified_at").and_then(|v| v.as_str()) {
                self.status.google_verified_at = verified.to_string();
            }
            if let Some(expiry) = meta.get("token_expiry").and_then(|v| v.as_str()) {
                self.status.google_expiry = expiry.to_string();
            }
        }
        let queue_path = self.state.join("queue.json");
        if !queue_path.is_symlink()
            && let Ok(text) = fs::read_to_string(&queue_path)
            && let Ok(qdata) = serde_json::from_str::<serde_json::Value>(&text)
            && let Some(items) = qdata.get("items")
            && let Ok(parsed) = serde_json::from_value::<Vec<QueuedBackup>>(items.clone())
        {
            self.status.queued_backups = parsed;
        }
    }
    fn finish_auto(&mut self, ok: bool) {
        if std::mem::take(&mut self.auto_running) {
            self.auto
                .finish(ok, std::time::Instant::now(), std::time::SystemTime::now());
        }
    }
    /// Backups are set up for this book once a repository exists and holds a verified
    /// snapshot of exactly this folder (read from the helper's own records, offline).
    pub fn set_up_for(&self, project: &Path) -> bool {
        let Ok(root) = project.canonicalize() else {
            return false;
        };
        self.state.join("repository.json").is_file()
            && fs::read_to_string(self.state.join("latest.json"))
                .ok()
                .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
                .is_some_and(|latest| latest.get(root.to_string_lossy().as_ref()).is_some())
    }
    /// One line on this book's backups, for the Backups screen.
    pub fn auto_line(&self, project: &Path) -> String {
        if self.auto_running
            && let Some(job) = &self.job
        {
            return job.status_line().replacen("Working:", "Backing up:", 1);
        }
        if self.auto.failing() {
            let retry = self
                .auto
                .retry_at
                .map(|at| at.saturating_duration_since(std::time::Instant::now()))
                .map(|wait| {
                    (chrono::Local::now() + chrono::Duration::from_std(wait).unwrap_or_default())
                        .format("%H:%M")
                        .to_string()
                })
                .unwrap_or_else(|| "soon".into());
            return format!("Automatic backup did not finish · trying again at {retry}");
        }
        let root = project
            .canonicalize()
            .unwrap_or_else(|_| project.to_path_buf());
        let newest = self
            .status
            .snapshots
            .iter()
            .filter(|s| Path::new(&s._path) == root && !s.restore_checked_at.is_empty())
            .map(|s| s.time.clone())
            .max()
            .and_then(|t| chrono::DateTime::parse_from_rfc3339(&t).ok());
        match newest {
            Some(time) => {
                let time = time.with_timezone(&chrono::Local);
                let when = if time.date_naive() == chrono::Local::now().date_naive() {
                    time.format("%H:%M").to_string()
                } else {
                    time.format("%-d %b %H:%M").to_string()
                };
                format!("Backed up {when} · verified · backs up again after you save and pause")
            }
            None if self.set_up_for(project) => {
                "Backs up automatically after you save and pause for 10 minutes".into()
            }
            None => "Automatic backups start once this project has a verified backup".into(),
        }
    }
    pub fn tick(&mut self) {
        let result = self.job.as_ref().map(|job| job.result.try_recv());
        match result {
            Some(Ok(Ok(status))) => {
                self.finished = self.running.take().filter(|kind| match kind {
                    Finished::Restore => true,
                    Finished::LinkPhone => status.google_connected,
                    Finished::DriveList => {
                        status.google_connected && !status.drive_folder.is_empty()
                    }
                });
                self.notice = status.notice.clone();
                self.status = status;
                self.status_ok = true;
                self.job = None;
                self.finish_auto(true);
            }
            Some(Ok(Err(error))) => {
                self.running = None;
                self.sync_local_metadata();
                self.notice = if self.auto_running {
                    format!("Automatic backup did not finish: {error}")
                } else {
                    error
                };
                self.job = None;
                self.finish_auto(false);
            }
            Some(Err(std::sync::mpsc::TryRecvError::Disconnected)) => {
                self.running = None;
                self.notice = "Backup worker stopped; refresh before retrying.".into();
                self.job = None;
                self.finish_auto(false);
            }
            _ => {}
        }
    }
}

impl App {
    /// A project file was saved outside the scene editor.
    pub(super) fn record_project_file_save(&mut self) {
        self.deck.shell.backup.sync.saved(Instant::now());
        if let Some(timeline) = &self.timeline {
            timeline.record(Entry::Save);
        }
    }

    pub fn open_backup_form(&mut self, kind: FormKind, snapshot: String) {
        if self.deck.shell.backup.job.is_some() {
            return;
        }
        let first = match kind {
            FormKind::RestoreCommonplace => self
                .commonplace
                .commonplace_path()
                .with_file_name(format!(
                    "Commonplace-restored-{}",
                    snapshot.get(..8).unwrap_or("copy")
                ))
                .to_string_lossy()
                .into_owned(),
            FormKind::NewDrive => "drive:WrOS-Backups".into(),
            FormKind::Restore | FormKind::RestoreWithSettings
                if self.deck.shell.backup.status.snapshots.iter().any(|s| {
                    // A shared name isn't enough when the backup is known to be of another
                    // project that is still here.
                    let from = Path::new(&s._path);
                    s.id == snapshot
                        && (from == self.project.root
                            || (!from.join("manuscript").is_dir()
                                && self.project.root.file_name().is_some_and(|name| {
                                    backup_label(&name.to_string_lossy()) == s.project
                                })))
                }) =>
            {
                self.project.root.to_string_lossy().into_owned()
            }
            FormKind::Restore | FormKind::RestoreWithSettings => self
                .project
                .root
                .parent()
                .unwrap_or(Path::new("/tmp"))
                .join(format!(
                    "{}-restored-{}",
                    self.project
                        .root
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy(),
                    &snapshot[..snapshot.len().min(8)]
                ))
                .to_string_lossy()
                .into_owned(),
            FormKind::Connect => self.deck.shell.backup.status.repository.clone(),
            FormKind::DriveBrowse => {
                if self.deck.shell.backup.status.drive_folder.is_empty() {
                    "drive:".into()
                } else {
                    self.deck.shell.backup.status.drive_folder.clone()
                }
            }
            FormKind::DriveMaterialize => {
                if snapshot.is_empty() {
                    "drive:".into()
                } else {
                    snapshot.clone()
                }
            }
            _ => String::new(),
        };
        let second = if kind == FormKind::DriveMaterialize && !snapshot.is_empty() {
            // Beside the open book, under the item's own name, numbered if that is taken.
            let inside = snapshot.strip_prefix("drive:").unwrap_or(&snapshot);
            let item_name = inside.trim_matches('/').rsplit('/').next().unwrap_or("");
            let item_name = if item_name.is_empty() {
                "Drive"
            } else {
                item_name
            };
            let dir = self.project.root.parent().unwrap_or(Path::new("/tmp"));
            let mut path = dir.join(format!("From Drive - {item_name}"));
            let mut n = 2;
            while path.exists() || path.is_symlink() {
                path = dir.join(format!("From Drive - {item_name} {n}"));
                n += 1;
            }
            path.to_string_lossy().into_owned()
        } else {
            String::new()
        };
        self.deck.shell.backup.form = Some(Form {
            kind,
            fields: [Zeroizing::new(first), Zeroizing::new(second)],
            selected: 0,
            snapshot,
        });
        self.deck.shell.nav.open(super::shell::Route::BackupForm);
        if kind == FormKind::GoogleFile {
            // The update helper's read-only WROS-UPDATE mount; its reply fills in the path.
            self.deck.request(wros_sys::Request::FindUpdateMedia);
        }
    }
    /// The update helper's reply while the file form is open. Returns false when the form is
    /// not open, so the update flow handles the reply instead.
    pub(crate) fn on_google_file_media(&mut self, media: Result<Option<String>, &str>) -> bool {
        let open = self.deck.shell.nav.current() == super::shell::Route::BackupForm;
        let Some(form) = self
            .deck
            .shell
            .backup
            .form
            .as_mut()
            .filter(|f| open && f.kind == FormKind::GoogleFile)
        else {
            return false;
        };
        self.deck.shell.backup.notice = match media {
            Ok(Some(path)) => {
                if form.fields[0].is_empty() {
                    form.fields[0].push_str(&format!("{path}/{GOOGLE_TOKEN_FILE}"));
                }
                format!("Stick mounted read-only at {path}. Check the path, then confirm.")
            }
            Ok(None) => "No stick labelled WROS-UPDATE was found. Type the file's path.".into(),
            Err(error) => {
                format!("Could not look for a WROS-UPDATE stick: {error}. Type the file's path.")
            }
        };
        true
    }
    /// Sync is on for the open book once `wros-sync enable` recorded its identity.
    pub(crate) fn sync_enabled(&self) -> bool {
        sync_enabled(&self.project.root)
    }
    pub(super) fn changing_project_files(&self) -> bool {
        self.moving.is_some() || self.forgetting.is_some()
    }

    pub(crate) fn request_sync_run(&mut self, allow_deletes: bool) {
        if self.changing_project_files() {
            self.deck.shell.backup.sync.deferred.push_back(Sync::Sync {
                project: self.project.root.to_string_lossy().into_owned(),
                allow_deletes,
            });
            return;
        }
        self.deck.shell.backup.sync.request_run(
            &self.project.root,
            allow_deletes,
            self.timeline.as_ref(),
        );
    }
    pub(crate) fn request_sync_switch(&mut self, on: bool) {
        if on && grimoire_book::convert::has_moved(&self.project.root) {
            self.msg =
                "this old project moved to the new format · turn sync on in the new one".into();
            return;
        }
        let project = self.project.root.to_string_lossy().into_owned();
        let request = if on {
            Sync::Enable { project }
        } else {
            Sync::Disable { project }
        };
        if self.changing_project_files() {
            self.deck.shell.backup.sync.deferred.push_back(request);
        } else {
            self.deck.shell.backup.sync.request(request, None);
        }
    }
    /// Start one last sync without waiting for it (before sleep: a lock never waits).
    pub(crate) fn start_final_sync(&mut self) {
        if self.sync_enabled() && self.deck.shell.backup.sync.job.is_none() {
            if self.changing_project_files() {
                self.deck.shell.backup.sync.follow_up = true;
                return;
            }
            self.deck.shell.backup.sync.book = take_in_first(&mut self.book_file);
            self.request_sync_run(false);
        }
    }

    pub(super) fn carry_sync_when_switching(
        &mut self,
        next: &mut Self,
        previous: PathBuf,
        book: Option<Turn>,
    ) {
        let enabled = self.sync_enabled();
        let backups = &mut self.deck.shell.backup;
        let mut sync = std::mem::take(&mut backups.sync);
        if enabled || matches!(sync.running, Some(Sync::Enable { .. })) {
            sync.queue_final(&previous, self.timeline.as_ref(), book);
        }
        sync.leaving = false;
        // The same project, opened anew.
        let same = previous == next.project.root;
        let next_backups = &mut next.deck.shell.backup;
        // One that is running goes on. What was written last is copied next.
        next_backups.copies = std::mem::take(&mut backups.copies);
        next_backups.copies.now();
        next_backups.back = std::mem::take(&mut backups.back);
        next_backups.shelved_sync = std::mem::take(&mut backups.shelved_sync);
        if same {
            next_backups.sync = sync;
            return;
        }
        next_backups.sync = next_backups
            .shelved_sync
            .remove(&next.project.root)
            .unwrap_or_default();
        next_backups.sync.script.clone_from(&sync.script);
        next_backups.sync.env.clone_from(&sync.env);
        if sync.job.is_some() || !sync.done.is_empty() || sync.last.is_some() {
            sync.told = false;
            next_backups.shelved_sync.insert(previous, sync);
        }
    }

    /// True once a final sync has run since the last save (or sync is off). Otherwise starts
    /// or queues one and returns false; ask again when it finishes.
    pub(crate) fn final_sync_done(&mut self) -> bool {
        if self.changing_project_files() {
            self.start_final_sync();
            return false;
        }
        let enabled = self.sync_enabled();
        let sync = &mut self.deck.shell.backup.sync;
        if !enabled && !matches!(sync.running, Some(Sync::Enable { .. })) {
            return true;
        }
        sync.observe(std::time::Instant::now(), false);
        if !sync.leaving {
            sync.leaving = true;
            let book = take_in_first(&mut self.book_file);
            sync.queue_final(&self.project.root, self.timeline.as_ref(), book);
        }
        if sync.has_work() {
            return false;
        }
        sync.leaving = false;
        true
    }
    /// Reuse the close/power save gate: request one final run, then let the
    /// existing tick collect it before the writer retries the action.
    pub(crate) fn sync_before_leave(&mut self) -> bool {
        if self.final_sync_done() {
            if let Some(root) = self.deck.shell.backup.shelved_sync_running() {
                // This project's final sync is done: keep it counted, so the next try
                // doesn't start another one.
                self.deck.shell.backup.sync.leaving = true;
                self.msg = format!(
                    "Still syncing {}; try again when it finishes.",
                    crate::books::pretty(&root)
                );
                self.deck.note = self.msg.clone();
                self.deck.shell.notices.push(&self.msg);
                return false;
            }
            return true;
        }
        let doing = match (self.sync_enabled(), &self.moving, &self.forgetting) {
            (false, Some(_), _) => "WrOS is still moving this project to the new format",
            (false, _, Some(_)) => "WrOS is still clearing this project's history",
            _ => "Syncing before leaving this project",
        };
        self.msg = format!("{doing}; try again when it finishes.");
        self.deck.note = self.msg.clone();
        self.deck.shell.notices.push(&self.msg);
        false
    }
    /// Save and queue the final pass before tearing down a closed display.
    pub(crate) fn prepare_sync_after_close(&mut self) -> bool {
        self.put_away_notes(false);
        if !self.save_for_exit() {
            self.rescue_all();
            return false;
        }
        self.final_sync_done();
        true
    }

    /// With no display left, let the queued passes finish without starting periodic work.
    pub(crate) fn finish_sync_after_close(&mut self, deadline: Instant) {
        while !crate::shutdown::told_to_stop() && Instant::now() < deadline {
            // The sync waits for these, and no desk collects them any more.
            if self.moving.is_some() {
                self.tick_book_file(Instant::now());
            }
            if self.forgetting.is_some() {
                self.tick_forget();
            }
            self.poll_sync(self.sync_enabled());
            let sync = &self.deck.shell.backup.sync;
            if !sync.has_work()
                && sync.done.is_empty()
                && self.deck.shell.backup.shelved_sync_running().is_none()
                && self.final_copy_done()
            {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }

    /// Collect replies and start any queued final pass. True if a reply was handled.
    pub(crate) fn poll_sync(&mut self, enabled: bool) -> bool {
        if self.changing_project_files() {
            return true;
        }
        let dirty = enabled && self.project.dirty_count() > 0;
        if enabled {
            self.deck
                .shell
                .backup
                .sync
                .observe(std::time::Instant::now(), dirty);
        }
        for line in self.deck.shell.backup.shelved_sync_news() {
            self.deck.shell.notices.push(&line);
        }
        let sync = &mut self.deck.shell.backup.sync;
        sync.collect();
        let finished = sync.done.pop_front();
        let had_reply = finished.is_some();
        if let Some((request, result)) = finished {
            match (request, result) {
                (Some(Sync::Enable { .. }), Ok(_)) => {
                    if sync.done.is_empty() && !sync.follow_up {
                        self.request_sync_run(false);
                    }
                }
                (Some(Sync::Disable { .. }), result) => {
                    sync.next = None;
                    sync.offline = false;
                    sync.last = Some(result);
                }
                (_, result) => {
                    sync.next = Some(std::time::Instant::now() + SYNC_EVERY);
                    if let Ok(reply) = &result {
                        sync.pending = reply.pending.clone();
                        // One that stopped early can have kept a copy that isn't ready to merge.
                        if reply.downloaded + reply.deleted > 0
                            || !reply.changed.is_empty()
                            || !reply.pending.is_empty()
                            || reply.status == "refused"
                        {
                            self.tree_stale = true;
                        }
                        if let Some(timeline) = &self.timeline {
                            sync.offline |= reply.status == "offline";
                            if !reply.changed.is_empty() {
                                timeline.record(Entry::ChangedOnDrive(reply.changed.clone()));
                            }
                            let reconnected =
                                reply.status == "synced" && std::mem::take(&mut sync.offline);
                            if reconnected && enabled {
                                timeline.upload();
                            }
                        }
                    }
                    if result.is_err() {
                        // One that was stopped can have changed scenes before that, and can't say.
                        self.tree_stale = true;
                    }
                    let synced = matches!(&result, Ok(reply) if reply.status == "synced");
                    let sync = &mut self.deck.shell.backup.sync;
                    sync.last = Some(result);
                    if synced {
                        self.observe_deck(grimoire_core::tutorial::Event::SyncCompleted);
                    }
                }
            }
        }
        // What it brought down goes into the book file too.
        if had_reply
            && self.tree_stale
            && let Some(book) = &mut self.book_file
        {
            book.synced(Instant::now());
        }
        let sync = &mut self.deck.shell.backup.sync;
        if !dirty && sync.done.is_empty() {
            if sync.job.is_none()
                && let Some(request) = sync.deferred.pop_front()
            {
                sync.request(request, self.timeline.as_ref());
                return true;
            }
            if sync.follow_up && sync.job.is_none() && self.book_file.is_some() {
                // The run before this one may have changed the folder again.
                sync.book = take_in_first(&mut self.book_file);
            }
            sync.run_follow_up(&self.project.root, self.timeline.as_ref());
        }
        had_reply
    }

    /// Collect a finished run, and start one when due: on opening a book that
    /// syncs, after a pause, and every few minutes. Never with unsaved words.
    pub(crate) fn tick_sync(&mut self) {
        let enabled = self.sync_enabled();
        // Nothing may change in a project that's being moved to the new format.
        if self.poll_sync(enabled) {
            return;
        }
        self.merge_pending();
        if !enabled {
            return;
        }
        let now = std::time::Instant::now();
        if self.project.dirty_count() == 0 && self.deck.shell.backup.sync.due(now) {
            self.request_sync_run(false);
        }
    }
    /// Merge each parked Drive copy whose changes do not clash, once the book is
    /// re-read and saved; announce the ones that clash. Copies settled
    /// elsewhere drop out.
    fn merge_pending(&mut self) {
        if self.deck.shell.backup.sync.pending.is_empty()
            || self.tree_stale
            || self.project.dirty_count() > 0
        {
            return;
        }
        let root = self.project.root.clone();
        self.deck
            .shell
            .backup
            .sync
            .pending
            .retain(|p| root.join(&p.parked).exists());
        for pending in self.deck.shell.backup.sync.pending.clone() {
            let copy = root.join(&pending.parked);
            if pending.path == grimoire_core::sources::FILENAME {
                if self
                    .deck
                    .shell
                    .backup
                    .sync
                    .announced
                    .contains(&pending.parked)
                {
                    continue;
                }
                let result = pending.merge_base.as_ref().map_or_else(
                    || Err(anyhow::anyhow!("The common version is unavailable.")),
                    |base| grimoire_core::sources::merge_drive(&root, &copy, Path::new(base)),
                );
                match result {
                    Ok(()) => {
                        self.record_project_file_save();
                        self.msg = "Merged independent changes to project sources.".into();
                    }
                    Err(e)
                        if !self
                            .deck
                            .shell
                            .backup
                            .sync
                            .announced
                            .contains(&pending.parked) =>
                    {
                        self.msg = format!("Project sources need review: {e}");
                        self.deck.shell.backup.sync.announced.push(pending.parked);
                    }
                    _ => (),
                }
                continue;
            }
            let Some(ci) = self.project.nodes.iter().position(|n| n.path == copy) else {
                continue; // not in the tree yet
            };
            let Some(base) = pending
                .merge_base
                .as_ref()
                .and_then(|b| fs::read_to_string(b).ok())
            else {
                continue; // no shared version: settled by hand in Conflicts
            };
            let (Ok(mine), Ok(theirs)) = (
                fs::read_to_string(root.join(&pending.path)),
                fs::read_to_string(&copy),
            ) else {
                continue;
            };
            let pieces = grimoire_core::merge::three_way(&base, &mine, &theirs);
            if grimoire_core::merge::clashes(&pieces) == 0 {
                let text = grimoire_core::merge::assemble(&pieces, &[]);
                self.finish_merge(copy, text, true);
            } else if !self
                .deck
                .shell
                .backup
                .sync
                .announced
                .contains(&pending.parked)
            {
                let title = self.original_of(ci).map_or_else(
                    || self.project.nodes[ci].title.clone(),
                    |o| self.project.nodes[o].title.clone(),
                );
                self.msg = format!(
                    "{title} needs merging: WrOS and Drive changed the same paragraph · settle it in Conflicts"
                );
                self.deck.shell.backup.sync.announced.push(pending.parked);
            }
        }
    }
    /// Start an automatic backup of the open book when one is due (see `AutoBackup`).
    pub(crate) fn tick_auto_backup(&mut self) {
        if self.changing_project_files() {
            return;
        }
        let now = std::time::Instant::now();
        let dirty = self.project.dirty_count() > 0;
        let auto = &mut self.deck.shell.backup.auto;
        auto.observe(now, dirty);
        if auto.failing_for_a_day(std::time::SystemTime::now()) && !auto.failure_noticed {
            auto.failure_noticed = true;
            self.msg =
                "Automatic backups have not finished for a day · see Settings › Backups".into();
        }
        let backup = &self.deck.shell.backup;
        if dirty || backup.job.is_some() || !backup.auto.due(now) || self.tree_stale {
            return;
        }
        if !self.conflicts().is_empty() || !self.deck.shell.backup.set_up_for(&self.project.root) {
            return;
        }
        let project = self.project.root.to_string_lossy().into_owned();
        let backup = &mut self.deck.shell.backup;
        backup.auto.start(now);
        backup.auto_running = true;
        backup.request(Request::AutoBackup { project });
        if backup.job.is_none() {
            backup.finish_auto(false);
        }
    }

    /// Someone is at the keyboard, whether or not it changes the manuscript.
    pub(crate) fn note_input(&mut self) {
        self.commonplace.last_input = Some(std::time::Instant::now());
    }

    /// Nothing is being typed anywhere, and no recent try has failed.
    fn may_checkpoint(&self, now: std::time::Instant) -> bool {
        let rested = |last: Option<std::time::Instant>, pause| {
            last.is_none_or(|last| now.duration_since(last) >= pause)
        };
        !self.commonplace.is_exporting()
            && rested(self.last_edit, CHECKPOINT_PAUSE)
            && rested(self.commonplace.last_input, CHECKPOINT_PAUSE)
            && rested(self.commonplace.checkpoint_failed, CHECKPOINT_RETRY)
    }

    pub(crate) fn tick_commonplace_backup(&mut self) {
        if let Some(error) = self.commonplace.next_copy_error() {
            self.msg = format!("Could not refresh readable Commonplace copies · {error}");
        }
        let now = std::time::Instant::now();
        // A checkpoint failed and the library didn't open again after it. Without this, backups
        // would stop until someone opened Commonplace.
        if self.commonplace.backed_up_version().is_none()
            && self
                .commonplace
                .checkpoint_failed
                .is_some_and(|failed| now.duration_since(failed) >= CHECKPOINT_RETRY)
            // Opening it waits for a backup that is reading it.
            && self.deck.shell.backup.job.is_none()
            // Reading it again can take a moment.
            && self
                .commonplace
                .last_input
                .is_none_or(|input| now.duration_since(input) >= CHECKPOINT_PAUSE)
        {
            self.commonplace.checkpoint_failed = Some(now);
            if let Err(error) = self.commonplace.reopen_store() {
                self.msg = format!("Could not open Commonplace · {error}");
            }
        }
        let Some(revision) = self.commonplace.backed_up_version() else {
            return;
        };
        let library = self.commonplace_backup_path();
        let observed = self
            .commonplace
            .backup_observed
            .get_or_insert_with(|| (revision.clone(), now));
        if observed.0 != revision {
            *observed = (revision.clone(), now);
        }
        let unchanged_for = now.duration_since(observed.1);
        if unchanged_for >= AUTO_PAUSE
            && self.may_checkpoint(now)
            && self.deck.shell.backup.job.is_none()
        {
            // Before the backup, so the copy it takes is the tidied one.
            match self
                .commonplace
                .idle_checkpoint(grimoire_brain::bounded_store::IDLE_CHECKPOINT_EDITS)
            {
                Ok(_) => self.commonplace.checkpoint_failed = None,
                Err(error) => {
                    self.msg = format!("Could not tidy Commonplace's saved edits · {error}");
                    self.commonplace.checkpoint_failed = Some(now);
                    // The backup matters more than the tidying, as long as the same library opened
                    // again.
                    if self.commonplace.backed_up_version().as_ref() != Some(&revision) {
                        return;
                    }
                }
            }
        }
        let backup = &mut self.deck.shell.backup;
        if !backup.status.configured
            || backup.job.is_some()
            || backup.status.brain_revisions.get(&library) == Some(&revision)
            || unchanged_for < AUTO_PAUSE
            || self
                .commonplace
                .backup_attempted
                .is_some_and(|last| now.duration_since(last) < AUTO_PAUSE)
        {
            return;
        }
        self.commonplace.backup_attempted = Some(now);
        backup.request(Request::BrainBackup {
            library,
            automatic: true,
            revision,
        });
    }

    pub(crate) fn request_commonplace_backup(&mut self) {
        if self.deck.shell.backup.job.is_some() || !self.save_outline_panes() {
            return;
        }
        if let Err(error) = outline::migrate_commonplace(&self.commonplace.commonplace_path()) {
            self.deck.shell.backup.notice = format!("Could not open Commonplace · {error}");
            return;
        }
        let library = self.commonplace_backup_path();
        let revision = self.commonplace.backed_up_version().unwrap_or_default();
        self.deck.shell.backup.request(Request::BrainBackup {
            library,
            automatic: false,
            revision,
        });
    }

    fn commonplace_backup_path(&self) -> String {
        let path = self.commonplace.commonplace_path();
        path.canonicalize()
            .unwrap_or(path)
            .to_string_lossy()
            .into_owned()
    }
    pub fn request_project_backup(&mut self) {
        if self.deck.shell.backup.job.is_some() {
            return;
        }
        if !self.commit_saves()
            || self.project.dirty_count() != 0
            || self.tree_stale
            || !self.conflicts().is_empty()
        {
            self.deck.shell.backup.notice =
                "Backup not started: save buffers and resolve source conflicts first.".into();
            return;
        }
        self.save_deck();
        self.deck.shell.backup.request(Request::Backup {
            project: self.project.root.to_string_lossy().into_owned(),
        });
    }
    pub fn request_project_backup_queue(&mut self) {
        if self.deck.shell.backup.job.is_some() {
            return;
        }
        if !self.commit_saves()
            || self.project.dirty_count() != 0
            || self.tree_stale
            || !self.conflicts().is_empty()
        {
            self.deck.shell.backup.notice =
                "Backup queue not started: save buffers and resolve source conflicts first.".into();
            return;
        }
        self.save_deck();
        self.deck.shell.backup.request(Request::Queue {
            project: self.project.root.to_string_lossy().into_owned(),
        });
    }
    pub fn request_run_backup_queue(&mut self) {
        if self.deck.shell.backup.job.is_some() {
            return;
        }
        // The queue can contain this open book. Apply the ordinary backup save
        // and conflict gate before allowing its saved files to be transmitted.
        if !self.commit_saves()
            || self.project.dirty_count() != 0
            || self.tree_stale
            || !self.conflicts().is_empty()
        {
            self.deck.shell.backup.notice =
                "Backup queue not started: save buffers and resolve source conflicts first.".into();
            return;
        }
        self.save_deck();
        self.deck.shell.backup.request(Request::RunQueue);
    }
    pub fn paste_backup_form(&mut self, text: &str) {
        let Some(form) = &mut self.deck.shell.backup.form else {
            return;
        };
        if form.selected >= form.field_count() {
            return;
        }
        let field = &mut form.fields[form.selected];
        let limit = if form.kind == FormKind::Google {
            32768
        } else {
            4096
        };
        if field.len() + text.len() <= limit && !text.contains('\0') {
            if form.kind == FormKind::Google {
                field.push_str(text.trim());
            } else if !text.chars().any(char::is_control) {
                field.push_str(text);
            }
        }
    }
    pub fn on_backup_form_key(&mut self, key: Key) {
        let Some(form) = &mut self.deck.shell.backup.form else {
            return;
        };
        let count = form.field_count();
        match key {
            Key::Esc => {
                self.deck.shell.backup.form = None;
                self.deck.shell.nav.back();
            }
            Key::Tab | Key::Down => form.selected = (form.selected + 1) % (count + 1),
            Key::Up => {
                form.selected = if form.selected == 0 {
                    count
                } else {
                    form.selected - 1
                }
            }
            Key::Backspace if form.selected < count => {
                form.fields[form.selected].pop();
            }
            Key::Delete if form.selected < count => {
                form.fields[form.selected].clear();
            }
            Key::Char(c) if !c.is_control() && form.selected < count => {
                self.paste_backup_form(&c.to_string())
            }
            Key::Enter if form.selected < count => form.selected += 1,
            Key::Enter => {
                let Some(form) = self.deck.shell.backup.form.take() else {
                    return;
                };
                let request = form.request(&self.project.root);
                self.deck.shell.nav.back();
                self.deck.shell.backup.request(request);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod sync_timing_tests {
    use super::{SYNC_AFTER_SAVE, SYNC_EVERY, SyncState};
    use std::time::{Duration, Instant};

    const SECOND: Duration = Duration::from_secs(1);

    #[test]
    fn r4_box_author_save_schedules_sync() {
        if !crate::ui_tests::shelf_home_exact(
            "app::backup::sync_timing_tests::r4_box_author_save_schedules_sync",
        ) {
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        grimoire_core::project::scaffold(temp.path()).unwrap();
        let project = grimoire_core::project::Project::load(temp.path()).unwrap();
        let setup = crate::app::Setup {
            music: crate::music::Config::default(),
            theme: crate::theme::default_theme(),
            settings: grimoire_core::settings::Settings::default(),
            background: false,
        };
        let mut app = crate::app::App::with(project, setup).unwrap();
        grimoire_core::timeline::enable(temp.path()).unwrap();
        app.timeline = Some(crate::app::timeline::Timeline::start(
            temp.path().to_owned(),
        ));
        let file = grimoire_core::project_files::path(
            temp.path(),
            grimoire_core::project_files::FileKind::Settings,
        );
        let mut settings = app.project.meta.clone();
        settings.author = "River Writing Group".into();
        assert!(app.save_meta(settings));
        let versions = app
            .timeline
            .as_ref()
            .unwrap()
            .scene_versions(file)
            .recv()
            .unwrap()
            .unwrap();
        assert!(versions[0].text.contains("River Writing Group"));
        assert!(app.deck.shell.backup.sync.after_activity.is_some());
    }

    #[test]
    fn sync_runs_on_open_and_every_five_minutes_without_changes() {
        let now = Instant::now();
        let mut sync = SyncState::default();
        sync.observe(now, false);
        assert!(sync.due(now));
        sync.start(now);
        assert!(!sync.due(now + SYNC_EVERY - SECOND));
        assert!(sync.due(now + SYNC_EVERY));
    }

    #[test]
    fn sync_runs_once_ninety_seconds_after_a_burst_of_saves() {
        let now = Instant::now();
        let mut sync = SyncState::default();
        sync.start(now);
        for seconds in [10, 40, 80, 120] {
            let at = now + SECOND * seconds;
            sync.observe(at, true);
            sync.observe(at, false);
            assert!(!sync.due(at + SECOND * 89));
        }
        let due = now + SECOND * 210;
        assert_eq!(SYNC_AFTER_SAVE, SECOND * 90);
        assert!(sync.due(due));
        sync.start(due);
        assert!(!sync.due(due + SYNC_AFTER_SAVE));
        assert!(sync.due(due + SYNC_EVERY));
    }

    #[test]
    fn sync_waits_for_unsaved_edits_and_restarts_the_pause() {
        let now = Instant::now();
        let mut sync = SyncState::default();
        sync.start(now);
        sync.saved(now);
        sync.observe(now + SECOND * 80, true);
        assert!(!sync.due(now + SECOND * 100));
        sync.observe(now + SECOND * 100, false);
        assert!(!sync.due(now + SECOND * 189));
        assert!(sync.due(now + SECOND * 190));
        sync.observe(now + SYNC_EVERY, true);
        assert!(!sync.due(now + SYNC_EVERY));
    }

    #[test]
    fn sync_keeps_periodic_runs_and_saves_made_during_a_run() {
        let now = Instant::now();
        let mut sync = SyncState::default();
        sync.start(now);
        sync.saved(now + SECOND * 280);
        assert!(
            sync.due(now + SYNC_EVERY),
            "periodic runs are not postponed"
        );
        sync.start(now + SYNC_EVERY);
        sync.job = Some(crate::backup_service::Job::running_for_test(None));
        sync.saved(now + SECOND * 310);
        assert!(!sync.due(now + SECOND * 400), "one run at a time");
        sync.job = None;
        assert!(
            sync.due(now + SECOND * 400),
            "later saves still need syncing"
        );
    }
}

#[cfg(test)]
mod auto_backup_tests {
    use super::{AUTO_EVERY, AUTO_PAUSE, AutoBackup, backup_label};
    use std::time::{Duration, Instant, SystemTime};

    const MIN: Duration = Duration::from_secs(60);

    /// The writer types, saves at `t0`, then pauses.
    fn saved(t0: Instant) -> AutoBackup {
        let mut auto = AutoBackup::default();
        auto.observe(t0, true);
        auto.observe(t0, false);
        auto
    }

    #[test]
    fn a_backup_label_is_the_one_the_helper_writes() {
        // `test_project_labels` in test_backup.py has the same ones.
        assert_eq!(backup_label("My Novel"), "My Novel");
        assert_eq!(backup_label("My\u{a0}No\tvel"), "MyNovel");
        assert_eq!(backup_label(&"é".repeat(90)), "é".repeat(80));
        assert_eq!(backup_label("\u{7}"), "Book");
    }

    #[test]
    fn a_backup_waits_for_a_ten_minute_pause_after_a_save() {
        let t0 = Instant::now();
        let mut auto = AutoBackup::default();
        auto.observe(t0, false);
        assert!(
            !auto.due(t0 + AUTO_PAUSE * 6),
            "nothing saved, nothing to back up"
        );
        let auto = saved(t0);
        assert!(!auto.due(t0 + 9 * MIN));
        assert!(auto.due(t0 + AUTO_PAUSE));
    }

    #[test]
    fn typing_again_restarts_the_pause_and_unsaved_words_never_back_up() {
        let t0 = Instant::now();
        let mut auto = saved(t0);
        auto.observe(t0 + 8 * MIN, true);
        assert!(
            !auto.due(t0 + 12 * MIN),
            "the writer is typing: words are unsaved"
        );
        auto.observe(t0 + 13 * MIN, false);
        assert!(!auto.due(t0 + 20 * MIN));
        assert!(auto.due(t0 + 23 * MIN));
    }

    #[test]
    fn at_most_once_an_hour_and_saves_made_during_a_run_are_not_lost() {
        let t0 = Instant::now();
        let mut auto = saved(t0);
        let start = t0 + AUTO_PAUSE;
        auto.start(start);
        assert!(!auto.due(start), "one run at a time");
        auto.observe(start + MIN, true);
        auto.observe(start + MIN, false);
        auto.finish(true, start + 2 * MIN, SystemTime::now());
        assert!(!auto.due(start + 30 * MIN), "at most once an hour");
        assert!(
            auto.due(start + AUTO_EVERY),
            "the save made during the run still needs a backup"
        );
        auto.start(start + AUTO_EVERY);
        auto.finish(true, start + AUTO_EVERY, SystemTime::now());
        assert!(
            !auto.due(start + AUTO_EVERY * 5),
            "everything saved is backed up"
        );
    }

    #[test]
    fn failures_back_off_fifteen_minutes_an_hour_then_four_hours() {
        let t0 = Instant::now();
        let wall = SystemTime::now();
        let mut auto = saved(t0);
        let mut at = t0 + AUTO_PAUSE;
        for wait in [15 * MIN, 60 * MIN, 240 * MIN, 240 * MIN] {
            assert!(auto.due(at));
            auto.start(at);
            auto.finish(false, at, wall);
            assert!(!auto.due(at + wait - MIN));
            at += wait;
        }
        assert!(!auto.failing_for_a_day(wall + Duration::from_secs(23 * 3600)));
        assert!(auto.failing_for_a_day(wall + Duration::from_secs(25 * 3600)));
        auto.start(at);
        auto.finish(true, at, wall);
        assert!(!auto.failing_for_a_day(wall + Duration::from_secs(48 * 3600)));
    }
}

#[cfg(test)]
mod closing_tests {
    use super::SyncState;
    use crate::book_file::{self, BookFile};
    use grimoire_book::store::Store;
    use grimoire_core::project::Template;
    use std::time::{Duration, Instant};

    #[test]
    fn a_sync_that_waits_for_the_book_file_stops_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("The Lamp");
        Template::Blank.scaffold(&root, None).unwrap();
        book_file::give(&root).unwrap();
        // Its thread tries for seconds to get at the book file.
        let _held = Store::open(&root).unwrap();
        let mut book = BookFile::start(&root).unwrap();
        let turn = book.take_in_now(book_file::WAIT);
        let mut sync = SyncState {
            script: Some(dir.path().join("no-such-helper")),
            ..SyncState::default()
        };
        sync.queue_final(&root, None, Some(turn));
        assert!(sync.job.is_some());
        let from = Instant::now();
        drop(sync);
        assert!(from.elapsed() < Duration::from_secs(2));
    }
}
