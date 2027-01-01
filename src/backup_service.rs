//! Private, cancellable JSON adapter to the unprivileged Restic integration.
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::rc::Rc;
use std::{
    io::{Read, Write},
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver},
    },
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

pub struct Secret(pub Zeroizing<String>);
impl Serialize for Secret {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.as_str().serialize(serializer)
    }
}

#[derive(Serialize)]
#[serde(tag = "operation", rename_all = "kebab-case")]
pub enum Request {
    Status,
    List,
    SnapshotPage {
        page: usize,
    },
    Unlock,
    Init {
        repository: String,
    },
    Connect {
        repository: String,
        key: String,
    },
    Backup {
        project: String,
    },
    /// The same verified backup, tagged automatic and followed by retention.
    AutoBackup {
        project: String,
    },
    BrainBackup {
        library: String,
        automatic: bool,
        revision: String,
    },
    Queue {
        project: String,
    },
    RunQueue,
    ClearQueue,
    /// Drop a deleted book's queued backups.
    Forget {
        project: String,
    },
    /// Link Google Drive from the phone: a QR code, then whichever way the approval comes back.
    LinkPhone,
    Restore {
        snapshot: String,
        destination: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        project: Option<String>,
        /// Also put back the settings saved with the backup (the current ones are kept first).
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        settings: bool,
    },
    ExportKey {
        destination: String,
    },
    ConnectGoogle {
        authorization: Secret,
    },
    /// The same authorization JSON, read by the helper from a file (a console has no clipboard).
    ConnectGoogleFile {
        path: String,
    },
    CheckGoogle,
    DisconnectGoogle,
    DriveList {
        folder: String,
    },
    DriveBooks {
        folder: String,
    },
    #[cfg(target_os = "linux")]
    DriveEpubs {
        folder: String,
    },
    #[cfg(target_os = "linux")]
    DriveEpubDownload {
        remote: String,
        destination: String,
    },
    #[cfg(target_os = "linux")]
    DriveLibraryDrop {
        offset: usize,
        limit: usize,
    },
    #[cfg(target_os = "linux")]
    DriveLibraryDownload {
        remote: String,
        destination: String,
        #[serde(skip_serializing_if = "String::is_empty")]
        expected_id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        expected_size: Option<u64>,
        #[serde(skip_serializing_if = "String::is_empty")]
        expected_modified: String,
        #[serde(skip_serializing_if = "String::is_empty")]
        expected_md5: String,
    },
    DriveMaterialize {
        remote: String,
        destination: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        project: Option<String>,
    },
}

impl Request {
    /// What the writer is told while this runs (#167). No catch-all arm: a new request
    /// can't be added without its own line.
    pub fn activity(&self) -> &'static str {
        match self {
            Request::Status => "Reading the backup status",
            Request::List | Request::SnapshotPage { .. } => "Reading the backup list",
            Request::Unlock => "Unlocking the backups",
            Request::Init { .. } => "Setting up backups",
            Request::Connect { .. } => "Connecting to the backups",
            Request::Backup { .. } => "Backing up this project",
            Request::AutoBackup { .. } => "Backing up this project automatically",
            Request::BrainBackup { .. } => "Backing up Commonplace notes and media",
            Request::Queue { .. } => "Queuing a backup for later",
            Request::RunQueue => "Running the queued backups",
            Request::ClearQueue => "Clearing the backup queue",
            Request::Forget { .. } => "Removing old backups",
            Request::LinkPhone => "Linking your phone",
            Request::Restore { .. } => "Restoring the backup",
            Request::ExportKey { .. } => "Saving the recovery key",
            Request::ConnectGoogle { .. } | Request::ConnectGoogleFile { .. } => {
                "Connecting the Google account"
            }
            Request::CheckGoogle => "Checking the Google account",
            Request::DisconnectGoogle => "Disconnecting the Google account",
            Request::DriveList { .. } => "Listing your Google Drive folders",
            Request::DriveBooks { .. } => "Looking for projects in Google Drive",
            #[cfg(target_os = "linux")]
            Request::DriveEpubs { .. } => "Looking for EPUBs in Google Drive",
            #[cfg(target_os = "linux")]
            Request::DriveEpubDownload { .. } => "Copying the EPUB from Google Drive",
            #[cfg(target_os = "linux")]
            Request::DriveLibraryDrop { .. } => "Checking Google Drive Library Drop",
            #[cfg(target_os = "linux")]
            Request::DriveLibraryDownload { .. } => "Copying the file from Google Drive",
            Request::DriveMaterialize { .. } => "Copying the project from Google Drive",
        }
    }
}

#[cfg(target_os = "linux")]
#[derive(Debug, Deserialize)]
pub(crate) struct DriveEpubs {
    pub entries: Vec<DriveEpub>,
}

#[cfg(target_os = "linux")]
#[derive(Debug, Deserialize)]
pub(crate) struct DriveEpub {
    pub path: String,
    pub name: String,
    pub is_dir: bool,
}

#[cfg(target_os = "linux")]
#[derive(Deserialize)]
pub(crate) struct DriveEpubDownload {
    pub size: u64,
}

#[cfg(target_os = "linux")]
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DriveDropListing {
    pub folder: String,
    pub missing_folder: bool,
    pub entries: Vec<DriveDropEntry>,
    pub total: usize,
    pub offset: usize,
    pub has_more: bool,
}

#[cfg(target_os = "linux")]
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DriveDropEntry {
    pub name: String,
    pub path: String,
    pub id: String,
    pub size: u64,
    pub modified: String,
    pub md5: String,
    pub kind: String,
    pub status: String,
    pub reason: String,
}

#[cfg(target_os = "linux")]
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DriveMediaDownload {
    pub size: u64,
    pub sha256: String,
    pub md5: String,
    pub id: String,
    pub modified: String,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Status {
    pub configured: bool,
    pub repository: String,
    pub recovery_key: String,
    pub google_connected: bool,
    /// This build carries WrOS's Google client, so Drive can be linked from the phone.
    #[serde(default)]
    pub phone_linking: bool,
    /// The Drive connection uses rclone's built-in Google client, which Google throttles.
    #[serde(default)]
    pub google_shared_client: bool,
    #[serde(default)]
    pub google_state: String,
    #[serde(default)]
    pub google_verified_at: String,
    #[serde(default)]
    pub google_expiry: String,
    #[serde(default)]
    pub queued_backups: Vec<QueuedBackup>,
    #[serde(default)]
    pub drive_folder: String,
    #[serde(default)]
    pub drive_entries: Vec<DriveEntry>,
    pub snapshots: Vec<Snapshot>,
    #[serde(default)]
    pub brain_snapshots: Vec<Snapshot>,
    #[serde(default)]
    pub snapshot_page: usize,
    #[serde(default)]
    pub more_snapshots: bool,
    #[serde(default)]
    pub newest_snapshot: String,
    #[serde(default)]
    pub brain_revisions: std::collections::BTreeMap<String, String>,
    pub notice: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DriveEntry {
    pub path: String,
    pub name: String,
    pub size: u64,
    pub modified: String,
    pub is_dir: bool,
    pub cached: bool,
    /// Where the copy on this laptop is, while it is still there.
    #[serde(default)]
    pub local: String,
    /// A Google Doc, Sheet or Slides, which copies as an exported file.
    #[serde(default)]
    pub google_doc: bool,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DriveBookEntry {
    pub name: String,
    pub path: String,
    pub book: bool,
    pub synced: bool,
    pub project_id: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DriveBooks {
    pub entries: Vec<DriveBookEntry>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct QueuedBackup {
    pub id: String,
    pub project: String,
    pub label: String,
    pub queued_at: String,
    pub attempts: u32,
    pub last_error: String,
    pub inventory_sha256: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    pub id: String,
    pub time: String,
    #[serde(rename = "path")]
    pub _path: String,
    pub project: String,
    pub restore_checked_at: String,
    /// The backup carries the writer's settings beside the book.
    #[serde(default)]
    pub has_profile: bool,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Response<T> {
    ok: bool,
    data: Option<T>,
    error: Option<String>,
}

/// The step a running operation reported last, and how far restic got.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Progress {
    pub phase: String,
    #[serde(default)]
    pub percent: Option<f64>,
    /// Phone linking: what to show while the phone signs in.
    #[serde(default)]
    pub offer: Option<LinkOffer>,
}

/// The QR code to scan (rows of 0 light and 1 dark modules), its link, and the code to type
/// on Google's device page if the phone cannot reach the laptop.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LinkOffer {
    pub link: String,
    pub code: String,
    pub qr: Vec<String>,
}

impl LinkOffer {
    fn fair(&self) -> bool {
        let width = self.qr.first().map_or(0, String::len);
        (1..=61).contains(&self.qr.len())
            && (1..=61).contains(&width)
            && self
                .qr
                .iter()
                .all(|row| row.len() == width && row.bytes().all(|b| b == b'0' || b == b'1'))
            && (6..=20).contains(&self.code.len())
            && self
                .code
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'-')
            && self.link.starts_with("https://")
            && self.link.len() <= 300
            && !self.link.chars().any(char::is_control)
    }
}

/// A helper stderr line, if it is a well-formed progress report. Anything
/// else (a traceback, tool noise) is never shown.
fn parse_progress(line: &str) -> Option<Progress> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Line {
        progress: Progress,
    }
    let Line { progress } = serde_json::from_str(line).ok()?;
    let fair = !progress.phase.is_empty()
        && progress.phase.chars().count() <= 80
        && !progress.phase.chars().any(char::is_control)
        && progress
            .percent
            .is_none_or(|p| p.is_finite() && (0.0..=1.0).contains(&p))
        && progress.offer.as_ref().is_none_or(LinkOffer::fair);
    fair.then_some(progress)
}

fn describe(progress: Option<&Progress>, elapsed: Duration) -> String {
    let seconds = elapsed.as_secs();
    let time = if seconds < 60 {
        format!("{seconds} s")
    } else {
        format!("{} min {:02} s", seconds / 60, seconds % 60)
    };
    match progress {
        Some(Progress {
            phase,
            percent: Some(p),
            ..
        }) => format!("Working: {phase} · {:.0}% · {time}", p * 100.0),
        Some(Progress { phase, .. }) => format!("Working: {phase} · {time}"),
        None => format!("Working: starting · {time}"),
    }
}

pub(crate) type Shared = Arc<std::sync::Mutex<Option<Progress>>>;

#[derive(Debug)]
pub struct Job<T = Status> {
    pub result: Rc<Receiver<Result<T, String>>>,
    cancelled: Arc<AtomicBool>,
    thread: Rc<RefCell<Option<std::thread::JoinHandle<()>>>>,
    progress: Shared,
    started: Instant,
}
// An overlay snapshot shares the one worker and its result. Only the last
// handle cancels and joins it, so cloning a screen cannot interrupt a copy.
impl<T> Clone for Job<T> {
    fn clone(&self) -> Self {
        Self {
            result: self.result.clone(),
            cancelled: self.cancelled.clone(),
            thread: self.thread.clone(),
            progress: self.progress.clone(),
            started: self.started,
        }
    }
}
impl<T> PartialEq for Job<T> {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.cancelled, &other.cancelled)
    }
}
impl<T> Job<T> {
    pub(crate) fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    /// The phone-linking offer the running operation reported, if any.
    pub fn offer(&self) -> Option<LinkOffer> {
        self.progress
            .lock()
            .ok()
            .and_then(|p| p.as_ref().and_then(|p| p.offer.clone()))
    }
    /// What the operation is doing now, for the Backups screen.
    pub fn status_line(&self) -> String {
        let progress = self.progress.lock().ok().and_then(|p| p.clone());
        describe(progress.as_ref(), self.started.elapsed())
    }

    pub(crate) fn phase_is(&self, phase: &str) -> bool {
        self.progress
            .lock()
            .is_ok_and(|progress| progress.as_ref().is_some_and(|p| p.phase == phase))
    }
    #[cfg(test)]
    pub(crate) fn returned_for_test(value: Result<T, String>) -> Self {
        let (sender, result) = mpsc::sync_channel(1);
        assert!(sender.send(value).is_ok());
        Self {
            result: Rc::new(result),
            cancelled: Arc::default(),
            thread: Rc::new(RefCell::new(None)),
            progress: Shared::default(),
            started: Instant::now(),
        }
    }

    #[cfg(test)]
    pub fn running_for_test(progress: Option<Progress>) -> Self {
        let (sender, result) = mpsc::sync_channel(1);
        std::mem::forget(sender);
        Self {
            result: Rc::new(result),
            cancelled: Arc::default(),
            thread: Rc::new(RefCell::new(None)),
            progress: Arc::new(std::sync::Mutex::new(progress)),
            started: Instant::now(),
        }
    }
}
impl<T> Drop for Job<T> {
    fn drop(&mut self) {
        if Rc::strong_count(&self.thread) != 1 {
            return;
        }
        self.cancelled.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.borrow_mut().take() {
            let _ = thread.join();
        }
    }
}
pub fn spawn(request: Request, state: std::path::PathBuf) -> Result<Job, String> {
    spawn_work("wros-backup", move |cancelled, progress| {
        execute_in(&request, cancelled, Some(state), Some(progress), None)
    })
}

/// Run `work` on a worker thread of its own, with cancellation and progress.
pub(crate) fn spawn_work<T: Send + 'static>(
    name: &str,
    work: impl FnOnce(&AtomicBool, Shared) -> Result<T, String> + Send + 'static,
) -> Result<Job<T>, String> {
    spawn_with_stop(name, move |stop, progress| work(&stop, progress))
}

pub(crate) fn spawn_with_stop<T: Send + 'static>(
    name: &str,
    work: impl FnOnce(Arc<AtomicBool>, Shared) -> Result<T, String> + Send + 'static,
) -> Result<Job<T>, String> {
    let cancelled = Arc::new(AtomicBool::new(false));
    let worker_cancelled = cancelled.clone();
    let (sender, result) = mpsc::sync_channel(1);
    let progress = Shared::default();
    let worker_progress = progress.clone();
    let thread = std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            let _ = sender.send(work(worker_cancelled, worker_progress));
        })
        .map_err(|_| format!("{name} worker unavailable"))?;
    Ok(Job {
        result: Rc::new(result),
        cancelled,
        thread: Rc::new(RefCell::new(Some(thread))),
        progress,
        started: Instant::now(),
    })
}

#[cfg(unix)]
fn terminate(child: &mut std::process::Child) {
    // Only the fresh session's process group created below, never a caller-supplied PID.
    unsafe {
        libc::kill(-(child.id() as i32), libc::SIGTERM);
    }
    for _ in 0..20 {
        if child.try_wait().ok().flatten().is_some() {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    unsafe {
        libc::kill(-(child.id() as i32), libc::SIGKILL);
    }
    let _ = child.wait();
}
#[cfg(not(unix))]
fn terminate(child: &mut std::process::Child) {
    let _ = child.kill();
    let _ = child.wait();
}

pub fn execute(request: &Request, cancelled: &AtomicBool) -> Result<Status, String> {
    execute_in(request, cancelled, None, None, None)
}
pub(crate) fn execute_in<T: serde::de::DeserializeOwned>(
    request: &Request,
    cancelled: &AtomicBool,
    state: Option<std::path::PathBuf>,
    progress: Option<Shared>,
    script: Option<std::path::PathBuf>,
) -> Result<T, String> {
    let unavailable =
        || "Backup service unavailable; install the WrOS Restic/rclone integration.".to_owned();
    let installed = std::path::Path::new(wros_sys::paths::WROS_BACKUP);
    let script = if let Some(script) = script {
        script
    } else if installed.is_file() {
        installed.to_path_buf()
    } else if cfg!(debug_assertions) {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("os/scripts/wros-backup")
    } else {
        return Err(unavailable());
    };
    let input = Zeroizing::new(serde_json::to_vec(request).map_err(|_| unavailable())?);
    let env: Vec<(&str, std::path::PathBuf)> = state
        .map(|state| ("WROS_BACKUP_STATE_DIR", state))
        .into_iter()
        .collect();
    let bytes = run_helper(
        &script,
        &input,
        &env,
        cancelled,
        progress,
        &Terms::usual(
            &unavailable(),
            "Backup cancelled; no completed restore or verification claimed. Refresh snapshots before retrying.",
        ),
    )?;
    let response: Response<T> = serde_json::from_slice(&bytes).map_err(|_| unavailable())?;
    if response.ok {
        response.data.ok_or_else(unavailable)
    } else {
        Err(response.error.unwrap_or_else(unavailable))
    }
}

/// What a helper is given, and what is said when it doesn't answer.
pub(crate) struct Terms<'a> {
    pub unavailable: &'a str,
    /// Also when its time is up.
    pub cancelled: &'a str,
    pub time: Duration,
    /// The longest answer, in bytes.
    pub answer: u64,
    /// The laptop doesn't shut down while it works.
    pub holds: bool,
    /// Only complete copies require continuing consent from all windows.
    pub consent: Option<&'a std::path::Path>,
}

impl<'a> Terms<'a> {
    pub(crate) fn usual(unavailable: &'a str, cancelled: &'a str) -> Self {
        Self {
            unavailable,
            cancelled,
            time: Duration::from_secs(1900),
            answer: 2 * 1024 * 1024,
            holds: true,
            consent: None,
        }
    }
}

/// Run a WrOS JSON helper with `input` on stdin: in a session of its own with no
/// terminal, progress lines read from stderr, cancellable. Returns its stdout.
pub(crate) fn run_helper(
    script: &std::path::Path,
    input: &[u8],
    env: &[(&str, std::path::PathBuf)],
    cancelled: &AtomicBool,
    progress: Option<Shared>,
    terms: &Terms,
) -> Result<Vec<u8>, String> {
    let stopped =
        || cancelled.load(Ordering::Relaxed) || terms.consent.is_some_and(|file| !file.is_file());
    if terms.consent.is_some() && stopped() {
        return Err(terms.cancelled.into());
    }
    let unavailable = || terms.unavailable.to_owned();
    let installed_session = crate::installed_session()
        && script.parent() == Some(std::path::Path::new(wros_sys::paths::LIBEXEC_DIR));
    let mut command = helper_command(installed_session && terms.holds);
    for (key, value) in env {
        command.env(key, value);
    }
    command
        .args(["-I"])
        .arg(script)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // A session of its own with no controlling terminal. Restic gives the
        // terminal's foreground to the rclone it starts for Drive; on the
        // writing console the editor's input reader then failed on the next
        // key and the login session ended. As session leader its PID is also
        // the process group `terminate` signals.
        unsafe {
            command.pre_exec(|| {
                if libc::setsid() == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }
    let mut child = command.spawn().map_err(|_| unavailable())?;
    if child
        .stdin
        .take()
        .ok_or_else(unavailable)?
        .write_all(input)
        .is_err()
    {
        terminate(&mut child);
        return Err(unavailable());
    }
    // Progress lines only; the stream is drained so the helper never blocks.
    if let Some(stderr) = child.stderr.take() {
        std::thread::spawn(move || {
            use std::io::BufRead;
            for line in std::io::BufReader::new(stderr.take(16 * 1024 * 1024))
                .split(b'\n')
                .map_while(Result::ok)
            {
                if let (Some(shared), Some(step)) = (
                    &progress,
                    std::str::from_utf8(&line).ok().and_then(parse_progress),
                ) && let Ok(mut current) = shared.lock()
                {
                    *current = Some(step);
                }
            }
        });
    }
    let stdout = child.stdout.take().ok_or_else(unavailable)?;
    let most = terms.answer;
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        stdout.take(most + 1).read_to_end(&mut bytes).map(|_| bytes)
    });
    let start = Instant::now();
    let status = loop {
        if stopped() || start.elapsed() >= terms.time {
            terminate(&mut child);
            // A descendant may still own stdout. Do not let joining its
            // reader turn cancellation into another unbounded wait.
            return Err(terms.cancelled.into());
        }
        match child.try_wait() {
            Ok(Some(status)) if reader.is_finished() => break status,
            Ok(_) => std::thread::sleep(Duration::from_millis(50)),
            Err(_) => {
                terminate(&mut child);
                return Err(unavailable());
            }
        }
    };
    let bytes = reader
        .join()
        .map_err(|_| unavailable())?
        .map_err(|_| unavailable())?;
    if bytes.len() as u64 > most {
        return Err(unavailable());
    }
    // Expected helper failures carry an explanatory error response. Keep it
    // for the caller, but an unsuccessful process cannot report success.
    if !status.success()
        && serde_json::from_slice::<serde_json::Value>(&bytes)
            .ok()
            .and_then(|reply| reply.get("ok").and_then(serde_json::Value::as_bool))
            != Some(false)
    {
        return Err(unavailable());
    }
    Ok(bytes)
}

fn helper_command(holds: bool) -> Command {
    if holds && cfg!(target_os = "linux") {
        let mut command = Command::new(wros_sys::paths::SYSTEMD_INHIBIT);
        command.args([
            "--what=shutdown",
            "--mode=block",
            "--who=WrOS",
            "--why=A backup or sync is running",
            "--",
            wros_sys::paths::PYTHON3,
        ]);
        command
    } else {
        Command::new(wros_sys::paths::PYTHON3)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn drive_library_drop_and_download_requests_round_trip() {
        assert_eq!(
            serde_json::to_string(&Request::DriveLibraryDrop {
                offset: 0,
                limit: 50,
            })
            .unwrap(),
            r#"{"operation":"drive-library-drop","offset":0,"limit":50}"#
        );
        assert_eq!(
            serde_json::to_string(&Request::DriveLibraryDownload {
                remote: "drive:WrOS/Library Drop/Paper.pdf".into(),
                destination: "/tmp/Paper.pdf".into(),
                expected_id: "id-1".into(),
                expected_size: Some(42),
                expected_modified: "2026-12-11T10:00:00Z".into(),
                expected_md5: "0123456789abcdef0123456789abcdef".into(),
            })
            .unwrap(),
            r#"{"operation":"drive-library-download","remote":"drive:WrOS/Library Drop/Paper.pdf","destination":"/tmp/Paper.pdf","expected_id":"id-1","expected_size":42,"expected_modified":"2026-12-11T10:00:00Z","expected_md5":"0123456789abcdef0123456789abcdef"}"#
        );
        let response: Response<DriveDropListing> = serde_json::from_value(serde_json::json!({
            "ok": true,
            "data": {
                "folder": "drive:WrOS/Library Drop",
                "missing_folder": false,
                "entries": [{
                    "name": "Paper.pdf",
                    "path": "drive:WrOS/Library Drop/Paper.pdf",
                    "id": "id-1",
                    "size": 42,
                    "modified": "2026-12-11T10:00:00Z",
                    "md5": "0123456789abcdef0123456789abcdef",
                    "kind": "pdf",
                    "status": "ready",
                    "reason": ""
                }],
                "total": 1,
                "offset": 0,
                "has_more": false
            }
        }))
        .unwrap();
        assert!(response.ok);
        let listing = response.data.unwrap();
        assert_eq!(listing.entries.len(), 1);
        assert_eq!(listing.entries[0].kind, "pdf");
        assert_eq!(listing.entries[0].status, "ready");
    }

    #[test]
    fn drive_books_requests_and_replies_keep_the_marker_identity() {
        assert_eq!(
            serde_json::to_string(&Request::DriveBooks {
                folder: "drive:WrOS".into(),
            })
            .unwrap(),
            r#"{"operation":"drive-books","folder":"drive:WrOS"}"#
        );
        let response: Response<DriveBooks> = serde_json::from_value(serde_json::json!({
            "ok": true, "data": {"entries": [{
                "name": "Clip says Hello World.", "path": "drive:WrOS/Clip says Hello World.",
                "book": true, "synced": true,
                "project_id": "12345678-1234-4234-8234-123456789abc"
            }]}
        }))
        .unwrap();
        let entry = response.data.unwrap().entries.remove(0);
        assert!(response.ok && entry.book && entry.synced);
        assert_eq!(
            entry.project_id.as_deref(),
            Some("12345678-1234-4234-8234-123456789abc")
        );
    }

    #[test]
    fn cloning_a_job_preserves_its_worker_and_explicit_cancellation() {
        for cancel in [false, true] {
            let (send, receive) = mpsc::sync_channel(1);
            let job = spawn_work("shared-job", move |cancelled, _| {
                receive.recv().map_err(|e| e.to_string())?;
                Ok(cancelled.load(Ordering::Relaxed))
            })
            .unwrap();
            let snapshot = job.clone();
            assert_eq!(job, snapshot);
            drop(snapshot);
            if cancel {
                job.cancel();
            }
            send.send(()).unwrap();
            assert_eq!(
                job.result
                    .recv_timeout(Duration::from_secs(60))
                    .unwrap()
                    .unwrap(),
                cancel
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn helper_failure_cannot_be_reported_as_a_successful_response() {
        let temp = tempfile::tempdir().unwrap();
        let script = temp.path().join("reply.py");
        std::fs::write(&script, "print('{\"ok\":true}')\nraise SystemExit(1)\n").unwrap();
        assert!(
            run_helper(
                &script,
                b"",
                &[],
                &AtomicBool::new(false),
                None,
                &Terms::usual("unavailable", "cancelled")
            )
            .is_err()
        );
        let reply = "{\"ok\":false,\"error\":\"Destination already exists\"}";
        std::fs::write(&script, format!("print('{reply}')\nraise SystemExit(1)\n")).unwrap();
        assert_eq!(
            run_helper(
                &script,
                b"",
                &[],
                &AtomicBool::new(false),
                None,
                &Terms::usual("unavailable", "cancelled")
            )
            .unwrap(),
            format!("{reply}\n").as_bytes()
        );
    }

    #[cfg(unix)]
    #[test]
    fn cancellation_still_works_after_a_helper_leaves_inherited_pipes_open() {
        let temp = tempfile::tempdir().unwrap();
        let script = temp.path().join("reply.py");
        std::fs::write(
            &script,
            // A child that keeps the inherited pipes open: Python itself, as a Nix build
            // sandbox has no /bin/sleep.
            "import subprocess, sys\n\
             subprocess.Popen([sys.executable, '-c', 'import time; time.sleep(60)'])\n",
        )
        .unwrap();
        let cancelled = Arc::new(AtomicBool::new(false));
        let flag = cancelled.clone();
        let cancel = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            flag.store(true, Ordering::Relaxed);
        });
        let start = Instant::now();
        let result = run_helper(
            &script,
            b"",
            &[],
            &cancelled,
            None,
            &Terms::usual("unavailable", "cancelled"),
        );
        cancel.join().unwrap();
        assert_eq!(result, Err("cancelled".into()));
        assert!(start.elapsed() < Duration::from_secs(30));
    }

    #[test]
    fn only_well_formed_progress_lines_are_shown() {
        assert_eq!(
            parse_progress(
                r#"{"progress": {"phase": "Encrypting and saving the snapshot", "percent": 0.4213}}"#
            ),
            Some(Progress {
                phase: "Encrypting and saving the snapshot".into(),
                percent: Some(0.4213),
                offer: None,
            })
        );
        assert_eq!(
            parse_progress(r#"{"progress": {"phase": "Comparing every restored file"}}"#)
                .unwrap()
                .percent,
            None
        );
        let long = format!(r#"{{"progress": {{"phase": "{}"}}}}"#, "a".repeat(200));
        for line in [
            "Traceback (most recent call last):",
            r#"{"ok": true}"#,
            r#"{"progress": {"phase": ""}}"#,
            r#"{"progress": {"phase": "x\u001b[2J"}}"#,
            r#"{"progress": {"phase": "x", "percent": 1.5}}"#,
            r#"{"progress": {"phase": "x", "file": "chapter.md"}}"#,
            &long,
        ] {
            assert_eq!(parse_progress(line), None, "{line}");
        }
    }

    #[test]
    fn a_phone_linking_offer_rides_on_a_progress_line_only_when_well_formed() {
        let line = |qr: &str, code: &str| {
            format!(
                r#"{{"progress": {{"phase": "Waiting for your phone", "offer": {{"link": "https://j5cfk7qm49-web.github.io/WrOS/l/#abc", "code": "{code}", "qr": {qr}}}}}}}"#
            )
        };
        let good = parse_progress(&line(r#"["0101", "1010"]"#, "KXP-QKN-VLWD")).unwrap();
        let offer = good.offer.unwrap();
        assert_eq!(offer.code, "KXP-QKN-VLWD");
        assert_eq!(offer.qr, vec!["0101", "1010"]);
        let tall = serde_json::to_string(&vec!["0"; 80]).unwrap();
        for bad in [
            line(r#"["01x1"]"#, "KXP-QKN-VLWD"),
            line(r#"["0101", "10"]"#, "KXP-QKN-VLWD"),
            line(&tall, "KXP-QKN-VLWD"),
            line(r#"["0101"]"#, "kxp-lower-case"),
        ] {
            assert_eq!(parse_progress(&bad), None, "{bad}");
        }
        assert_eq!(
            serde_json::to_string(&Request::LinkPhone).unwrap(),
            r#"{"operation":"link-phone"}"#
        );
    }

    #[test]
    fn progress_reads_as_a_step_a_percentage_and_the_time_taken() {
        let step = Progress {
            phase: "Encrypting and saving the snapshot".into(),
            percent: Some(0.42),
            offer: None,
        };
        assert_eq!(
            describe(Some(&step), Duration::from_secs(65)),
            "Working: Encrypting and saving the snapshot · 42% · 1 min 05 s"
        );
        assert_eq!(
            describe(None, Duration::from_secs(7)),
            "Working: starting · 7 s"
        );
    }
}
